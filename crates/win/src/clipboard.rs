//! Listens to the clipboard on a thread of its own. Many programs make their data only when somebody reads it, and
//! one that hangs would otherwise hold up the window of FastHub.
use std::{
    io,
    ptr::{null, null_mut},
    sync::{mpsc, Arc, Mutex, PoisonError},
    thread::{self, JoinHandle},
    time::Duration,
};

use fasthub_core::{
    clipboard::{Content, CopyResult, Offer, Privacy, Skipped, MOST_IMAGE_BYTES, MOST_TEXT_BYTES},
    image::Image,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, ERROR_ACCESS_DENIED, ERROR_BUSY, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM},
    System::{
        DataExchange::{
            AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
            GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
            RemoveClipboardFormatListener, SetClipboardData,
        },
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW, RegisterClassW,
        HWND_MESSAGE, MSG, WM_APP, WM_CLIPBOARDUPDATE, WNDCLASSW,
    },
};
use zeroize::Zeroize;

use crate::{system::program_of, wide, Window};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

const EXCLUDE: &str = "ExcludeClipboardContentFromMonitorProcessing";
const EXCLUDE_BEFORE: &str = "Clipboard Viewer Ignore";
const HISTORY: &str = "CanIncludeInClipboardHistory";
const CLOUD: &str = "CanUploadToCloudClipboard";
/// On everything that FastHub puts there itself, so that it does not record its own pasting. The number Windows
/// gives each state of the clipboard does not tell, because it still changes while the clipboard is closed.
const OWN: &str = "FastHubOwnCopy";

const WM_READ: u32 = WM_APP;
const WM_STOP: u32 = WM_APP + 1;

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// `state` is the number Windows gave the clipboard with this on it.
    Copied {
        content: Content,
        program: Option<String>,
        local_only: bool,
        state: u32,
    },
    Skipped(Skipped),
}

/// Listens until it is dropped.
pub struct Watcher {
    window: usize,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// `also_not` are programs the user does not want recorded. `tell` runs on the listening thread.
    pub fn start(also_not: Arc<Mutex<Vec<String>>>, tell: impl Fn(Event) + Send + 'static) -> io::Result<Self> {
        let (ready, is_ready) = mpsc::channel();
        let thread = thread::Builder::new().name("clipboard".into()).spawn(move || {
            let window = match listen() {
                Ok(window) => window,
                Err(error) => return drop(ready.send(Err(error))),
            };
            let _ = ready.send(Ok(window as usize));
            run(window, &also_not, &tell);
        })?;
        let window = is_ready.recv().map_err(io::Error::other)??;
        Ok(Self { window, thread: Some(thread) })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: the window lives until its thread gets this message. A thread that waits for another program is
        // not waited for; it ends with FastHub.
        unsafe { PostMessageW(self.window as HWND, WM_STOP, 0, 0) };
        drop(self.thread.take());
    }
}

/// Makes the window that is told about changes. It is never shown.
fn listen() -> io::Result<HWND> {
    let name = wide("FastHubClipboard");
    // SAFETY: the texts live through the calls, and the window belongs to this thread.
    unsafe {
        let module = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        // Fails when the class is there already, and then making the window works all the same.
        RegisterClassW(&class);
        let window = CreateWindowExW(0, name.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), module, null());
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        if AddClipboardFormatListener(window) == 0 {
            let error = io::Error::last_os_error();
            DestroyWindow(window);
            return Err(error);
        }
        Ok(window)
    }
}

/// Reading happens in the loop below and not in here, because a read may itself cause messages.
unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_CLIPBOARDUPDATE {
        // SAFETY: a window of this thread.
        unsafe { PostMessageW(window, WM_READ, 0, 0) };
        return 0;
    }
    // SAFETY: passes on what Windows handed in.
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn run(window: HWND, also_not: &Mutex<Vec<String>>, tell: &impl Fn(Event)) {
    let mut last = 0;
    // SAFETY: the message lives through the calls, and the window belongs to this thread.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            match message.message {
                WM_READ => {
                    // A list of names is whole also after a panic elsewhere.
                    let also_not = also_not.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    if let Some(event) = read(window, &also_not, &mut last) {
                        tell(event);
                    }
                }
                WM_STOP => break,
                _ => {
                    DispatchMessageW(&message);
                }
            }
        }
        RemoveClipboardFormatListener(window);
        DestroyWindow(window);
    }
}

/// None when there is nothing new, or when another program does not let go of the clipboard.
fn read(window: HWND, also_not: &[String], last: &mut u32) -> Option<Event> {
    // Open from the first look at the marks to the last byte, so both belong to the same copy.
    let open = Open::new(window)?;
    let state = sequence();
    // Without a number, a copy cannot be told to be from before or after a lock, so it is left.
    if state == 0 || state == *last {
        return None;
    }
    *last = state;
    let [own, exclude, previous] = [OWN, EXCLUDE, EXCLUDE_BEFORE].map(|name| open.named(name));
    if own == 0 || exclude == 0 || previous == 0 || open.has(own) {
        return None;
    }
    let offer = Offer {
        is_excluded: open.has(exclude) || open.has(previous),
        history_mark: open.mark(HISTORY),
        program: owner_program(),
    };
    if let Err(skipped) = offer.check(also_not) {
        return Some(Event::Skipped(skipped));
    }
    let local_only = open.mark(CLOUD).is_some_and(|mark| mark != 1u32.to_le_bytes());
    let content = if open.has(CF_HDROP) {
        // Names need two bytes for each unit, and less text than bytes comes out.
        open.bytes(CF_HDROP, 2 * MOST_TEXT_BYTES, Content::from_drop)
    } else if open.has(CF_UNICODETEXT) {
        open.bytes(CF_UNICODETEXT, 2 * MOST_TEXT_BYTES, |memory| Some(Content::from_text(memory)))
    } else if open.has(CF_DIB) {
        // 32 bits for each pixel become 24.
        open.bytes(CF_DIB, MOST_IMAGE_BYTES / 3 * 4 + 200, |memory| Image::from_dib(memory).map(Content::Image))
    } else {
        return None;
    };
    match content {
        Ok(content) => Some(Event::Copied { content: content.flatten()?, program: offer.program, state, local_only }),
        Err(skipped) => Some(Event::Skipped(skipped)),
    }
}

/// The number Windows gives the present state of the clipboard. It goes up with every change. 0 when Windows does not
/// tell.
pub fn sequence() -> u32 {
    // SAFETY: no conditions.
    unsafe { GetClipboardSequenceNumber() }
}

/// Puts something on the clipboard, for pasting an entry. `owner` is a window of the calling thread. What is secret
/// is marked, so that neither Windows nor other programs record it. Gives the number of the clipboard with it.
pub fn put(owner: Window, content: &Content, privacy: Privacy) -> Result<u32, WriteError> {
    put_if_current(owner, content, privacy, || true)
}

/// Check the selection after acquiring the clipboard and again immediately before writing the pixels.
pub fn put_if_current(
    owner: Window,
    content: &Content,
    privacy: Privacy,
    mut wanted: impl FnMut() -> bool,
) -> Result<u32, WriteError> {
    let mut open = Open::new(owner.raw()).ok_or_else(|| WriteError::Before(io::Error::last_os_error()))?;
    if !replace(&mut open, content, privacy, |_| wanted())? {
        return Err(WriteError::Before(io::ErrorKind::Interrupted.into()));
    }
    // Closing can add synthesized formats and advance the sequence. Only return the closed state
    // while the owner is still this window. Zero prevents an unverified automatic paste.
    drop(open);
    let written = sequence();
    // SAFETY: no conditions.
    Ok(if unsafe { GetClipboardOwner() } == owner.raw() { written } else { 0 })
}

/// A user may have copied something else while a screenshot was being read. Compare **after** taking the lock.
/// Always ask clipboard history and cloud sync to leave this text out.
/// Before clearing, a false `wanted` also returns `Changed`. The caller gives its own cancellation reason priority.
pub fn put_recognized(owner: Window, content: &Content, expected: u32, mut wanted: impl FnMut() -> bool) -> CopyResult {
    if !matches!(content, Content::Text(_)) {
        return CopyResult::Failed(None);
    }
    if expected == 0 {
        return CopyResult::Changed;
    }
    // Never sleep here while Escape or a session lock could be waiting in the window's message queue.
    let Some(mut open) = Open::once(owner.raw()) else {
        // SAFETY: no other Windows calls since the failed OpenClipboard on this thread.
        return open_failure(unsafe { GetLastError() });
    };
    if sequence() != expected {
        return CopyResult::Changed;
    }
    // Our own clear changes the sequence. Check focus and cancellation at both points.
    match replace(&mut open, content, Privacy::Secret, |stage| {
        (stage == Stage::BeforeData || sequence() == expected) && wanted()
    }) {
        Ok(true) => CopyResult::Copied,
        Ok(false) => CopyResult::Changed,
        Err(error) => error.copy_result(),
    }
}

fn open_failure(code: u32) -> CopyResult {
    match code {
        ERROR_ACCESS_DENIED | ERROR_BUSY => CopyResult::Busy,
        0 => CopyResult::Failed(None),
        other => CopyResult::Failed(Some(other as i32)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    BeforeClear,
    BeforeData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Mark(&'static str),
    Data(u32),
}

/// The same sequence can be tested at each point of failure without touching the user's clipboard.
trait Destination {
    type Part;
    fn prepare(&mut self, format: Format, bytes: &[u8]) -> io::Result<Self::Part>;
    fn clear(&mut self) -> io::Result<()>;
    fn set(&mut self, part: Self::Part) -> io::Result<()>;
}

/// Failures before and after Windows accepts EmptyClipboard have different consequences.
#[derive(Debug)]
pub enum WriteError {
    Before(io::Error),
    After(io::Error),
}

impl WriteError {
    fn copy_result(self) -> CopyResult {
        match self {
            Self::Before(error) => CopyResult::Failed(error.raw_os_error()),
            Self::After(error) => CopyResult::Cleared(error.raw_os_error()),
        }
    }
}

fn replace(
    open: &mut impl Destination,
    content: &Content,
    privacy: Privacy,
    mut wanted: impl FnMut(Stage) -> bool,
) -> Result<bool, WriteError> {
    // Prepare every format before touching the previous content. Only the final block holds user data.
    let mut parts = Vec::with_capacity(5);
    parts.push(open.prepare(Format::Mark(OWN), &[0; 4]).map_err(WriteError::Before)?);
    let marks: &[&str] = match privacy {
        Privacy::Standard => &[],
        Privacy::LocalOnly => &[CLOUD],
        Privacy::Secret => &[EXCLUDE, HISTORY, CLOUD],
    };
    for &name in marks {
        parts.push(open.prepare(Format::Mark(name), &[0; 4]).map_err(WriteError::Before)?);
    }
    let format = match content {
        Content::Text(_) => CF_UNICODETEXT,
        Content::Files(_) => CF_HDROP,
        Content::Image(_) => CF_DIB,
    };
    parts.push(open.prepare(Format::Data(format), &content.to_memory()).map_err(WriteError::Before)?);
    if !wanted(Stage::BeforeClear) {
        return Ok(false);
    }
    open.clear().map_err(WriteError::Before)?;
    let data = parts.len() - 1;
    for (index, part) in parts.into_iter().enumerate() {
        // EmptyClipboard may have called the old owner, allowing a session lock or deactivation in the meantime.
        if index == data && !wanted(Stage::BeforeData) {
            let _ = open.clear();
            return Err(WriteError::After(io::ErrorKind::Interrupted.into()));
        }
        if let Err(error) = open.set(part) {
            // At most markers are present. Never send the text if any of its privacy markers failed.
            let _ = open.clear();
            return Err(WriteError::After(error));
        }
    }
    Ok(true)
}

/// The open clipboard. It is closed when this is dropped.
struct Open;

impl Open {
    fn once(window: HWND) -> Option<Self> {
        // SAFETY: a window of this thread. Construct the guard only on success.
        if unsafe { OpenClipboard(window) } != 0 {
            Some(Self)
        } else {
            None
        }
    }

    /// Another program may have it open for a moment. After a fifth of a second it is given up.
    fn new(window: HWND) -> Option<Self> {
        for attempt in 0..10 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(20));
            }
            if let Some(open) = Self::once(window) {
                return Some(open);
            }
        }
        None
    }

    fn named(&self, name: &str) -> u32 {
        // SAFETY: the text ends with zero and lives through the call.
        unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) }
    }

    /// Windows stores a DWORD in a global block that can be larger than four bytes.
    /// A present but unreadable mark never gives permission.
    fn mark(&self, name: &str) -> Option<Vec<u8>> {
        let format = self.named(name);
        if format == 0 {
            return Some(Vec::new());
        }
        self.has(format).then(|| self.bytes(format, 64, mark_bytes).ok().flatten().unwrap_or_default())
    }

    fn has(&self, format: u32) -> bool {
        // SAFETY: no conditions.
        unsafe { IsClipboardFormatAvailable(format) != 0 }
    }

    /// Reads the memory of a format. None when the program that copied does not hand it out.
    fn bytes<T>(&self, format: u32, most: usize, read: impl FnOnce(&[u8]) -> T) -> Result<Option<T>, Skipped> {
        // SAFETY: the clipboard is open. The memory belongs to it, is `GlobalSize` long, and stays locked while it
        // is read.
        unsafe {
            let handle: HGLOBAL = GetClipboardData(format);
            if handle.is_null() {
                return Ok(None);
            }
            let size = GlobalSize(handle);
            if size > most {
                return Err(Skipped::TooLarge);
            }
            let memory = GlobalLock(handle);
            if memory.is_null() {
                return Ok(None);
            }
            let result = read(std::slice::from_raw_parts(memory.cast(), size));
            GlobalUnlock(handle);
            Ok(Some(result))
        }
    }
}

/// Until SetClipboardData succeeds, we own this allocation and must erase it on cancellation or failure.
struct Block {
    format: u32,
    handle: HGLOBAL,
    len: usize,
}

impl Block {
    fn new(format: u32, bytes: &[u8]) -> io::Result<Self> {
        // SAFETY: the allocation holds the whole slice and is locked while being filled.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let memory = GlobalLock(handle);
            if memory.is_null() {
                let error = io::Error::last_os_error();
                GlobalFree(handle);
                return Err(error);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.cast(), bytes.len());
            GlobalUnlock(handle);
            Ok(Self { format, handle, len: bytes.len() })
        }
    }

    fn transfer(&mut self) -> io::Result<()> {
        // SAFETY: an unlocked moveable block belongs to Windows only on success.
        if unsafe { SetClipboardData(self.format, self.handle) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.handle = null_mut();
        Ok(())
    }

    fn erase(&mut self) {
        // SAFETY: this handle has not been given away. Only the initialized part needs to be overwritten.
        unsafe {
            let memory = GlobalLock(self.handle);
            if !memory.is_null() {
                std::slice::from_raw_parts_mut(memory.cast::<u8>(), self.len).zeroize();
                GlobalUnlock(self.handle);
            }
        }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            self.erase();
            // SAFETY: the allocation is still ours and no longer locked.
            unsafe { GlobalFree(self.handle) };
        }
    }
}

impl Destination for Open {
    type Part = Block;

    fn prepare(&mut self, format: Format, bytes: &[u8]) -> io::Result<Block> {
        let format = match format {
            Format::Mark(name) => self.named(name),
            Format::Data(number) => number,
        };
        if format == 0 {
            return Err(io::Error::last_os_error());
        }
        Block::new(format, bytes)
    }

    fn clear(&mut self) -> io::Result<()> {
        // SAFETY: the clipboard is open on this thread.
        if unsafe { EmptyClipboard() } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn set(&mut self, mut part: Block) -> io::Result<()> {
        part.transfer()
    }
}

fn mark_bytes(block: &[u8]) -> Vec<u8> {
    block.get(..4).unwrap_or_default().to_vec()
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this thread.
        unsafe { CloseClipboard() };
    }
}

/// The file name of the program whose window owns the clipboard.
fn owner_program() -> Option<String> {
    // SAFETY: no conditions.
    program_of(Window(unsafe { GetClipboardOwner() } as isize))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: Format = Format::Data(CF_DIB);
    const TEXT: Format = Format::Data(CF_UNICODETEXT);

    #[test]
    fn a_short_mark_does_not_grant_permission() {
        for length in 0..4 {
            assert!(mark_bytes(&[1, 0, 0, 0][..length]).is_empty());
        }
        assert_eq!(mark_bytes(&[1, 0, 0, 0, 7, 8]), [1, 0, 0, 0]);
    }

    #[test]
    fn a_failed_transfer_keeps_the_block_for_erasure() {
        let matches = |block: &Block, expected: &[u8]| {
            // SAFETY: inspect only the initialized bytes, while locked and before the block is freed.
            unsafe {
                let memory = GlobalLock(block.handle);
                assert!(!memory.is_null());
                let same = std::slice::from_raw_parts(memory.cast::<u8>(), block.len) == expected;
                GlobalUnlock(block.handle);
                same
            }
        };
        let bytes = [b'x', 0, b'y', 0, 0, 0];
        let mut block = Block::new(CF_UNICODETEXT, &bytes).unwrap();
        let handle = block.handle;
        // This thread has not opened the clipboard, so Windows must refuse the transfer.
        assert!(block.transfer().is_err());
        assert_eq!(block.handle, handle);
        assert!(matches(&block, &bytes));
        block.erase();
        assert!(matches(&block, &[0; 6]));
    }

    #[test]
    fn only_contention_errors_are_busy() {
        use windows_sys::Win32::Foundation::ERROR_INVALID_WINDOW_HANDLE;
        assert_eq!(open_failure(ERROR_ACCESS_DENIED), CopyResult::Busy);
        assert_eq!(open_failure(ERROR_BUSY), CopyResult::Busy);
        assert_eq!(open_failure(0), CopyResult::Failed(None));
        let invalid = ERROR_INVALID_WINDOW_HANDLE;
        assert_eq!(open_failure(invalid), CopyResult::Failed(Some(invalid as i32)));
    }

    struct TestClipboard {
        fail: [usize; 2],
        step: usize,
        contents: Vec<Format>,
        written: Vec<Format>,
    }

    impl TestClipboard {
        fn new(fail: usize) -> Self {
            Self { fail: [fail, 0], step: 0, contents: vec![OLD], written: Vec::new() }
        }

        fn advance(&mut self) -> io::Result<()> {
            self.step += 1;
            if self.fail.contains(&self.step) {
                return Err(io::Error::from_raw_os_error(self.step as i32));
            }
            Ok(())
        }
    }

    impl Destination for TestClipboard {
        type Part = Format;

        fn prepare(&mut self, format: Format, bytes: &[u8]) -> io::Result<Format> {
            assert_eq!(self.contents, [OLD]);
            self.advance()?;
            if matches!(format, Format::Mark(_)) {
                assert_eq!(bytes, &[0; 4]);
            }
            Ok(format)
        }

        fn clear(&mut self) -> io::Result<()> {
            self.advance()?;
            self.contents.clear();
            Ok(())
        }

        fn set(&mut self, part: Format) -> io::Result<()> {
            self.advance()?;
            self.written.push(part);
            self.contents.push(part);
            Ok(())
        }
    }

    #[test]
    fn a_failed_cleanup_preserves_the_first_error_and_leaves_only_markers() {
        let text = Content::Text("test".to_owned().into());
        let marks = [OWN, EXCLUDE, HISTORY, CLOUD].map(Format::Mark);
        // Five preparations and a clear, then four markers and the data. Fail each write and its cleanup.
        for step in 7..=11 {
            let mut target = TestClipboard::new(step);
            target.fail[1] = step + 1;
            let result = replace(&mut target, &text, Privacy::Secret, |_| true);
            assert_eq!(result.unwrap_err().copy_result(), CopyResult::Cleared(Some(step as i32)));
            assert_eq!(target.step, step + 1);
            assert_eq!(target.contents, marks[..step - 7]);
            assert!(!target.written.contains(&TEXT));
        }
        // Cancellation before the data write makes step 11 the attempted cleanup.
        let mut target = TestClipboard::new(11);
        let result = replace(&mut target, &text, Privacy::Secret, |stage| stage == Stage::BeforeClear);
        assert_eq!(result.unwrap_err().copy_result(), CopyResult::Cleared(None));
        assert_eq!(target.step, 11);
        assert_eq!(target.contents, marks);
        assert!(!target.written.contains(&TEXT));
    }

    #[test]
    fn no_clear_before_preparation_and_no_text_before_all_marks() {
        let text = Content::Text("test".to_owned().into());
        let mut target = TestClipboard::new(0);
        assert!(!replace(&mut target, &text, Privacy::Secret, |_| false).unwrap());
        assert_eq!(target.step, 5);
        assert_eq!(target.contents, [OLD]);
        // A reentrant close after the clear must prevent the actual text from reaching the clipboard.
        let mut target = TestClipboard::new(0);
        let result = replace(&mut target, &text, Privacy::Secret, |stage| stage == Stage::BeforeClear);
        assert_eq!(result.unwrap_err().copy_result(), CopyResult::Cleared(None));
        assert!(!target.written.contains(&TEXT));
        assert!(target.contents.is_empty());
        // Five preparations, one clear and five writes. Fail each one in turn.
        for fail in 1..=11 {
            let mut target = TestClipboard::new(fail);
            let error = replace(&mut target, &text, Privacy::Secret, |_| true).unwrap_err();
            if fail <= 6 {
                assert_eq!(error.copy_result(), CopyResult::Failed(Some(fail as i32)));
                assert_eq!(target.contents, [OLD]);
            } else {
                assert_eq!(error.copy_result(), CopyResult::Cleared(Some(fail as i32)));
                assert!(target.contents.is_empty());
            }
            assert!(!target.written.contains(&TEXT));
        }
        let mut target = TestClipboard::new(0);
        assert!(replace(&mut target, &text, Privacy::Secret, |_| true).unwrap());
        let marks = [OWN, EXCLUDE, HISTORY, CLOUD].map(Format::Mark);
        assert_eq!(target.contents[..4], marks);
        assert_eq!(target.contents[4..], [TEXT]);
        let mut ordinary = TestClipboard::new(0);
        assert!(replace(&mut ordinary, &text, Privacy::Standard, |_| true).unwrap());
        assert_eq!(ordinary.contents, [Format::Mark(OWN), TEXT]);
        let mut local = TestClipboard::new(0);
        assert!(replace(&mut local, &text, Privacy::LocalOnly, |_| true).unwrap());
        assert_eq!(local.contents, [Format::Mark(OWN), Format::Mark(CLOUD), TEXT]);
        for fail in 1..=7 {
            let mut target = TestClipboard::new(fail);
            assert!(replace(&mut target, &text, Privacy::LocalOnly, |_| true).is_err());
            assert!(!target.written.contains(&TEXT));
        }
    }
}
