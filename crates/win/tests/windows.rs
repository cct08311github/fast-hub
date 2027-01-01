//! The regular Windows test command uses the real clipboard and screen. Only run in an empty disposable desktop.
//! Hosted CI is recognized automatically. For a dedicated local session only, set FASTHUB_DISPOSABLE=1 for
//! the test process. Never set it for a user desktop or as a persistent environment variable.
#![cfg(windows)]
#[path = "windows/integrity.rs"]
mod integrity;

use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{mpsc, Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use fasthub_core::{
    capture::{cut, Rect},
    clipboard::{Content, CopyResult, History, Privacy, Skipped},
    image::Image,
    pins::Pins,
};
use fasthub_win::{
    clipboard::{put, put_recognized, sequence, Event, Watcher},
    now,
    pins::{set_aside, PinFile},
    screen,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, SetLastError, ERROR_SUCCESS, HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, GetOpenClipboardWindow, IsClipboardFormatAvailable,
            OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
    },
    UI::{
        HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE},
    },
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn disposable_desktop() {
    let hosted = std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted");
    assert!(
        hosted || std::env::var("FASTHUB_DISPOSABLE").as_deref() == Ok("1"),
        "requires a disposable Windows desktop"
    );
}

struct Clipboard;

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: this thread opened the clipboard. Close it even when a test assertion fails.
        if unsafe { CloseClipboard() } == 0 && !std::thread::panicking() {
            panic!("CloseClipboard: {}", io::Error::last_os_error());
        }
    }
}

fn open_clipboard(window: HWND) -> Clipboard {
    let start = Instant::now();
    // SAFETY: this thread created the window. The caller closes the clipboard.
    while unsafe { OpenClipboard(window) } == 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "clipboard busy");
        std::thread::sleep(Duration::from_millis(5));
    }
    Clipboard
}

fn unlock(handle: HGLOBAL) -> io::Result<()> {
    // SAFETY: the caller holds a lock on this block. A zero return also means the last lock was released.
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if GlobalUnlock(handle) == 0 && GetLastError() != ERROR_SUCCESS {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Copies the way any program would.
fn copy(window: HWND, formats: &[(u32, &[u8])]) {
    let _clipboard = open_clipboard(window);
    // SAFETY: copy into the checked, locked allocation. Ownership transfers only on successful SetClipboardData.
    unsafe {
        assert_ne!(EmptyClipboard(), 0, "EmptyClipboard: {}", io::Error::last_os_error());
        for (format, bytes) in formats {
            let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len());
            assert!(!handle.is_null(), "GlobalAlloc: {}", io::Error::last_os_error());
            let memory = GlobalLock(handle);
            let (operation, error) = if memory.is_null() {
                ("GlobalLock", io::Error::last_os_error())
            } else {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.cast(), bytes.len());
                if let Err(error) = unlock(handle) {
                    ("GlobalUnlock", error)
                } else if SetClipboardData(*format, handle).is_null() {
                    ("SetClipboardData", io::Error::last_os_error())
                } else {
                    continue;
                }
            };
            assert!(GlobalFree(handle).is_null(), "{operation}: {error}, GlobalFree: {}", io::Error::last_os_error());
            panic!("{operation}: {error}");
        }
    }
}

/// What another program would find.
fn read(window: HWND, format: u32) -> Option<Vec<u8>> {
    let _clipboard = open_clipboard(window);
    // SAFETY: only read the size Windows reports, while the block is locked and the clipboard open.
    unsafe {
        if IsClipboardFormatAvailable(format) == 0 {
            return None;
        }
        let handle = GetClipboardData(format);
        assert!(!handle.is_null(), "GetClipboardData: {}", io::Error::last_os_error());
        let size = GlobalSize(handle);
        assert!((1..=isize::MAX as usize).contains(&size), "invalid GlobalSize {size}: {}", io::Error::last_os_error());
        let memory = GlobalLock(handle);
        assert!(!memory.is_null(), "GlobalLock: {}", io::Error::last_os_error());
        let bytes = std::slice::from_raw_parts(memory.cast::<u8>(), size).to_vec();
        unlock(handle).expect("GlobalUnlock");
        Some(bytes)
    }
}

#[test]
fn clipboard() {
    disposable_desktop();
    let window = unsafe {
        let class = wide("STATIC");
        CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), null())
    };
    assert!(!window.is_null(), "CreateWindowExW: {}", io::Error::last_os_error());
    let (tell, told) = mpsc::channel();
    let also_not = Arc::new(Mutex::new(Vec::new()));
    let watcher = Watcher::start(also_not.clone(), move |event| tell.send(event).unwrap()).unwrap();
    let next = || told.recv_timeout(Duration::from_secs(10)).expect("nothing was heard");
    let nothing = || assert_eq!(told.recv_timeout(Duration::from_millis(700)).ok(), None);
    let named = |name: &str| {
        let format = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        assert_ne!(format, 0, "RegisterClipboardFormatW: {}", io::Error::last_os_error());
        format
    };

    let text = Content::Text("月結 report".to_owned().into());
    let files = Content::Files(vec![r"C:\Work\月報.docx".into(), r"C:\Work\b".into()].into());
    let image = Content::Image(Image::from_screen(3, 2, &[7; 24]).unwrap());
    let own_name = std::env::current_exe().unwrap().file_name().unwrap().to_str().unwrap().to_owned();
    for (format, content) in [(13, &text), (15, &files), (8, &image)] {
        copy(window, &[(format, &content.to_memory())]);
        let Event::Copied { content: heard, program, state, local_only: false } = next() else { panic!() };
        assert_ne!(state, 0);
        assert_eq!(&heard, content);
        assert_eq!(program.as_ref(), Some(&own_name));
    }
    // Text and picture together, as a spreadsheet does it: only the text.
    copy(window, &[(8, &image.to_memory()), (13, &text.to_memory())]);
    assert!(matches!(next(), Event::Copied { content: Content::Text(_), .. }));

    let marked = |name: &str, mark: &[u8]| copy(window, &[(named(name), mark), (13, &text.to_memory())]);
    marked("ExcludeClipboardContentFromMonitorProcessing", &[0]);
    assert_eq!(next(), Event::Skipped(Skipped::Marked));
    marked("Clipboard Viewer Ignore", &[0]);
    assert_eq!(next(), Event::Skipped(Skipped::Marked));
    marked("CanIncludeInClipboardHistory", &0u32.to_le_bytes());
    assert_eq!(next(), Event::Skipped(Skipped::Marked));
    for mark in [&[1, 0, 0, 0][..], &[1, 0, 0, 0, 7, 8, 9, 10]] {
        marked("CanIncludeInClipboardHistory", mark);
        assert!(matches!(next(), Event::Copied { local_only: false, .. }));
    }
    for value in [0u32, 1, 2] {
        marked("CanUploadToCloudClipboard", &value.to_le_bytes());
        assert!(matches!(next(), Event::Copied { local_only, .. } if local_only == (value != 1)));
    }
    marked("CanUploadToCloudClipboard", &[1, 0, 0, 0, 7, 8, 9, 10]);
    assert!(matches!(next(), Event::Copied { local_only: false, .. }));
    let mut excessive = [0; 65];
    excessive[0] = 1;
    marked("CanUploadToCloudClipboard", &excessive);
    assert!(matches!(next(), Event::Copied { local_only: true, .. }));

    also_not.lock().unwrap().push(own_name);
    // Also after a thread ended while it held the list.
    let held = also_not.clone();
    assert!(std::thread::spawn(move || {
        let _names = held.lock().unwrap();
        panic!("on purpose");
    })
    .join()
    .is_err());
    copy(window, &[(13, &text.to_memory())]);
    assert_eq!(next(), Event::Skipped(Skipped::Program));
    also_not.lock().unwrap_or_else(PoisonError::into_inner).clear();
    copy(window, &[(13, &vec![b'x'; 9 << 20])]);
    assert_eq!(next(), Event::Skipped(Skipped::TooLarge));

    // What FastHub puts there itself is not recorded, and a password is marked for others.
    let before = sequence();
    let with_it = put(fasthub_win::Window(window as isize), &text, Privacy::Standard).unwrap();
    assert!(with_it > before && sequence() >= with_it);
    nothing();
    let private = [
        named("ExcludeClipboardContentFromMonitorProcessing"),
        named("CanIncludeInClipboardHistory"),
        named("CanUploadToCloudClipboard"),
    ];
    let marks = || private.map(|format| read(window, format));
    assert_eq!(marks(), [None, None, None]);
    let owner = fasthub_win::Window(window as isize);
    put(owner, &text, Privacy::LocalOnly).unwrap();
    nothing();
    let [excluded, history, cloud] = marks();
    assert!(excluded.is_none() && history.is_none());
    assert_eq!(&cloud.unwrap()[..4], &[0; 4]);
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), text);
    // Ordinary copies share the same allocation and transfer path as recognized text.
    put(owner, &files, Privacy::Standard).unwrap();
    nothing();
    assert_eq!(Content::from_drop(&read(window, 15).unwrap()).unwrap(), files);
    put(owner, &image, Privacy::Standard).unwrap();
    nothing();
    assert_eq!(Content::Image(Image::from_dib(&read(window, 8).unwrap()).unwrap()), image);
    let newer = Content::Text("後來複製的內容".to_owned().into());
    let old = sequence();
    put(owner, &newer, Privacy::Standard).unwrap();
    nothing();
    let state = sequence();
    let unexpected = || -> bool { panic!("invalid request reached the write checks") };
    assert_eq!(put_recognized(owner, &text, 0, unexpected), CopyResult::Changed);
    assert_eq!(put_recognized(owner, &text, old, unexpected), CopyResult::Changed);
    assert_eq!(put_recognized(owner, &image, state, unexpected), CopyResult::Failed(None));
    assert_eq!(put_recognized(owner, &files, state, unexpected), CopyResult::Failed(None));
    assert_eq!(sequence(), state);
    assert_eq!(marks(), [None, None, None]);
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), newer);
    // Cancellation before clearing must run under the lock and leave the later copy untouched.
    let mut checked = false;
    let result = put_recognized(owner, &text, state, || {
        assert_eq!(unsafe { GetOpenClipboardWindow() }, window);
        checked = true;
        false
    });
    assert!(checked);
    assert_eq!(result, CopyResult::Changed);
    assert_eq!(sequence(), state);
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), newer);
    // Cancel after the clear, just before writing the data. Even the privacy markers must be gone.
    let mut checks = 0;
    let result = put_recognized(owner, &text, sequence(), || {
        assert_eq!(unsafe { GetOpenClipboardWindow() }, window);
        checks += 1;
        assert_eq!(unsafe { IsClipboardFormatAvailable(13) } != 0, checks == 1);
        for format in private {
            assert_eq!(unsafe { IsClipboardFormatAvailable(format) } != 0, checks == 2);
        }
        checks == 1
    });
    assert_eq!(checks, 2);
    assert_eq!(result, CopyResult::Cleared(None));
    nothing();
    assert!(read(window, 13).is_none());
    assert_eq!(marks(), [None, None, None]);
    put(owner, &newer, Privacy::Standard).unwrap();
    nothing();
    assert_eq!(marks(), [None, None, None]);
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), newer);
    let replaced = sequence();
    assert_eq!(put_recognized(owner, &text, replaced, || true), CopyResult::Copied);
    assert_ne!(sequence(), replaced);
    // The real Watcher must not add even a recognized copy with normal-looking text to FastHub's list.
    nothing();
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), text);
    assert!(marks().iter().all(|mark| mark.as_ref().is_some_and(|mark| mark.len() >= 4 && mark[..4] == [0; 4])));
    // Start the independent password test with different, unmarked data.
    put(owner, &newer, Privacy::Standard).unwrap();
    nothing();
    assert_eq!(marks(), [None, None, None]);
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), newer);
    put(owner, &text, Privacy::Secret).unwrap();
    nothing();
    assert_eq!(Content::from_text(&read(window, 13).unwrap()), text);
    // Some systems hand out more memory than was asked for.
    assert!(marks().iter().all(|mark| mark.as_ref().is_some_and(|mark| mark.len() >= 4 && mark[..4] == [0; 4])));
    copy(window, &[(13, &text.to_memory())]);
    assert!(matches!(next(), Event::Copied { .. }));
    drop(watcher);
    copy(window, &[(13, &text.to_memory())]);
    nothing();
    assert_ne!(unsafe { DestroyWindow(window) }, 0, "DestroyWindow: {}", io::Error::last_os_error());
    // The clipboard remains reserved for this test until both trials have finished.
    if integrity::acceptance_job() {
        integrity::verify_paste();
    }
}

#[test]
fn screens() {
    disposable_desktop();
    // Keep the DPI change local to this test, independent of windows created by other test threads.
    let before = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!before.is_null(), "SetThreadDpiAwarenessContext: {}", io::Error::last_os_error());
    let screens = screen::screens();
    let windows = screen::windows().len();
    let restored = unsafe { SetThreadDpiAwarenessContext(before) };
    assert!(!restored.is_null(), "restoring DPI awareness: {}", io::Error::last_os_error());
    let screens = screens.unwrap();
    let areas: Vec<Rect> = screens.iter().map(|screen| screen.area).collect();
    let desktop = Rect::around(&areas).unwrap();
    let image = cut(&screens, &desktop).unwrap();
    assert_eq!((image.width(), image.height()), (desktop.width(), desktop.height()));
    println!("{} screens, {image:?}, {windows} windows", screens.len());
    assert!(image.pixels().iter().any(|value| *value != 0), "the picture is black");
}

/// A previous process with this ID may have left its own directory. Never reuse or clean it.
fn fresh_folder() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    fs::create_dir_all(&root).unwrap();
    for number in 0u32.. {
        let folder = root.join(format!("pins-{}-{number}", std::process::id()));
        match fs::create_dir(&folder) {
            Ok(()) => return folder,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("creating test folder: {error}"),
        }
    }
    unreachable!()
}

#[test]
fn pinned_texts() {
    let previous = fresh_folder();
    let folder = fresh_folder();
    assert_ne!(folder, previous);
    fs::remove_dir(previous).unwrap();
    let path = folder.join("pins.bin");
    let (file, pins) = PinFile::open(&path).unwrap();
    assert_eq!(pins, Pins::default());

    let mut history = History::default();
    let text = "附件請查收";
    let id = history.add(Content::Text(text.to_owned().into()), None, now()).unwrap();
    let mut kept = Pins::default();
    kept.add(history.get(id).unwrap()).unwrap();
    file.save(&kept).unwrap();
    let stored = fs::read(&path).unwrap();
    let utf16: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for clear in ["附件".as_bytes(), text.as_bytes(), &utf16] {
        assert!(!stored.windows(clear.len()).any(|part| part == clear), "stored in the open");
    }
    assert_eq!(PinFile::open(&path).unwrap().1, kept);

    // An unwritable staging path leaves the previously saved pin on disk.
    let blocked = path.with_extension("new");
    fs::create_dir(&blocked).unwrap();
    assert!(file.save(&Pins::default()).is_err());
    assert_eq!(fs::read(&path).unwrap(), stored);
    assert_eq!(PinFile::open(&path).unwrap().1, kept);
    fs::remove_dir(&blocked).unwrap();

    // A file left by an interrupted save is neither overwritten nor a permanent obstacle.
    fs::write(&blocked, b"previous save").unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert!(file.save(&Pins::default()).is_err());
    drop(held);
    assert_eq!(fs::read(&path).unwrap(), stored);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2, "failed save left a new staging file");
    file.save(&Pins::default()).unwrap();
    assert_eq!(PinFile::open(&path).unwrap().1, Pins::default());
    assert_eq!(fs::read(&blocked).unwrap(), b"previous save");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);

    fs::write(&path, &stored[..stored.len() - 1]).unwrap();
    assert!(PinFile::open(&path).is_err() && path.exists());
    set_aside(&path).unwrap();
    fs::write(&path, "again").unwrap();
    set_aside(&path).unwrap();
    assert_eq!(fs::read(folder.join("pins.damaged-1")).unwrap(), stored[..stored.len() - 1]);
    assert_eq!(fs::read(folder.join("pins.damaged-2")).unwrap(), b"again");
    assert_eq!(set_aside(&path).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(PinFile::open(&path).unwrap().1, Pins::default());
    fs::remove_dir_all(folder).unwrap();
}
