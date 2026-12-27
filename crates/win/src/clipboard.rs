//! Listens to the clipboard on a thread of its own. Many programs make their data only when somebody reads it, and
//! one that hangs would otherwise hold up the window of FastHub.
use std::{
    io,
    ptr::{null, null_mut},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use fasthub_core::{
    clipboard::{Content, Offer, Skipped, MOST_IMAGE_BYTES, MOST_TEXT_BYTES},
    image::Image,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GlobalFree, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM},
    System::{
        DataExchange::{
            AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
            GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
            RemoveClipboardFormatListener, SetClipboardData,
        },
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowThreadProcessId,
        PostMessageW, RegisterClassW, HWND_MESSAGE, MSG, WM_APP, WM_CLIPBOARDUPDATE, WNDCLASSW,
    },
};

use crate::wide;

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
    Copied { content: Content, program: Option<String> },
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
                    let also_not = also_not.lock().map(|list| list.clone()).unwrap_or_default();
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
    let state = open.state();
    if state == *last {
        return None;
    }
    *last = state;
    if open.has(open.named(OWN)) {
        return None;
    }
    let offer = Offer {
        is_excluded: open.has(open.named(EXCLUDE)) || open.has(open.named(EXCLUDE_BEFORE)),
        history_mark: open
            .has(open.named(HISTORY))
            .then(|| open.bytes(open.named(HISTORY), 64, <[u8]>::to_vec).ok().flatten().unwrap_or_default()),
        program: owner_program(),
    };
    if let Err(skipped) = offer.check(also_not) {
        return Some(Event::Skipped(skipped));
    }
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
        Ok(content) => Some(Event::Copied { content: content.flatten()?, program: offer.program }),
        Err(skipped) => Some(Event::Skipped(skipped)),
    }
}

/// Puts something on the clipboard, for pasting an entry. `owner` is a window of the calling thread. What is secret
/// is marked, so that neither Windows nor other programs record it.
pub fn put(owner: HWND, content: &Content, is_secret: bool) -> io::Result<()> {
    let open = Open::new(owner).ok_or_else(io::Error::last_os_error)?;
    // SAFETY: the clipboard is open.
    if unsafe { EmptyClipboard() } == 0 {
        return Err(io::Error::last_os_error());
    }
    // The marks come first: whoever looks early sees them before the content.
    open.set(open.named(OWN), &[0; 4])?;
    if is_secret {
        for name in [EXCLUDE, HISTORY, CLOUD] {
            open.set(open.named(name), &[0; 4])?;
        }
    }
    let format = match content {
        Content::Text(_) => CF_UNICODETEXT,
        Content::Files(_) => CF_HDROP,
        Content::Image(_) => CF_DIB,
    };
    open.set(format, &content.to_memory())
}

/// The open clipboard. It is closed when this is dropped.
struct Open;

impl Open {
    /// Another program may have it open for a moment. After a fifth of a second it is given up.
    fn new(window: HWND) -> Option<Self> {
        for attempt in 0..10 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(20));
            }
            // SAFETY: a window of this thread.
            if unsafe { OpenClipboard(window) } != 0 {
                return Some(Self);
            }
        }
        None
    }

    fn state(&self) -> u32 {
        // SAFETY: no conditions.
        unsafe { GetClipboardSequenceNumber() }
    }

    fn named(&self, name: &str) -> u32 {
        // SAFETY: the text ends with zero and lives through the call.
        unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) }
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

    fn set(&self, format: u32, bytes: &[u8]) -> io::Result<()> {
        // SAFETY: the clipboard is open and emptied. The memory is as long as what is copied into it, and it belongs
        // to Windows once it was taken.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            let memory = GlobalLock(handle);
            if memory.is_null() {
                return Err(io::Error::last_os_error());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.cast(), bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                let error = io::Error::last_os_error();
                GlobalFree(handle);
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this thread.
        unsafe { CloseClipboard() };
    }
}

/// The file name of the program whose window owns the clipboard.
fn owner_program() -> Option<String> {
    // SAFETY: the buffer is as long as is said, and the handle is closed.
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(GetClipboardOwner(), &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let mut path = vec![0u16; 1 << 15];
        let mut length = path.len() as u32;
        let is_known = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) != 0;
        CloseHandle(process);
        let path = String::from_utf16_lossy(&path[..length as usize]);
        is_known.then(|| path.rsplit('\\').next().unwrap_or_default().to_owned())
    }
}
