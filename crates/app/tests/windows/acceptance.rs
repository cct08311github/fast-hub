//! More checks on the same unpacked program and disposable desktop as the rest of like_a_user.
use std::os::windows::fs::OpenOptionsExt;

use fasthub_win::{clipboard::sequence, pins::PinFile};
use windows::Win32::{
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    Storage::FileSystem::FILE_SHARE_READ,
    UI::{
        Controls::EM_SETSEL,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::KEYEVENTF_UNICODE,
        WindowsAndMessaging::{WM_COPY, WM_WTSSESSION_CHANGE, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK},
    },
};

use super::*;

fn owned_window(hub: &Running) -> HWND {
    let window = window(HUB).unwrap();
    assert!(belongs_to(window, hub));
    window
}

fn input(hub: &Running) -> HWND {
    let window = owned_window(hub);
    assert!(is_in_front(HUB));
    // SAFETY: the class name is static and the parent belongs to the test.
    let edit = unsafe { FindWindowExW(Some(window), None, w!("Edit"), None) }.unwrap();
    assert!(belongs_to(edit, hub));
    edit
}

fn has_text(expected: &str) -> bool {
    let bytes = Content::Text(expected.to_owned().into()).to_memory();
    copied_as(13, |raw| Some(raw.starts_with(&bytes))) == Some(true)
}

pub(super) fn held_enter(hub: &Running, notepad: &Running, edit: HWND) {
    struct ReleaseEnter;
    impl Drop for ReleaseEnter {
        fn drop(&mut self) {
            let up = key(VK_RETURN, KEYEVENTF_KEYUP);
            // SAFETY: release the test key even during unwinding. Do not panic twice on failure.
            let sent = unsafe { SendInput(&[up], size_of::<INPUT>() as i32) };
            if !std::thread::panicking() {
                assert_eq!(sent, 1);
            }
        }
    }

    assert!(belongs_to(edit, notepad) && is_in_front(w!("Notepad")));
    // SAFETY: the original test control and a static string. Pasting must visibly change the target.
    unsafe { SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(w!("unchanged").0 as isize))) };
    assert_eq!(text_of(edit), "unchanged");
    press(&OPEN);
    soon("the window for the held key", || is_in_front(HUB));
    press(&[VK_F1]);
    assert!(text_of(input(hub)).is_empty());
    let before = sequence();
    let started = Instant::now();
    let release = ReleaseEnter;
    send(&[key(VK_RETURN, KEYBD_EVENT_FLAGS(0))]);
    soon("a held Enter copies, waits, then closes the list", || is_gone(HUB) && sequence() != before);
    let elapsed = started.elapsed();
    drop(release);
    // The four waits together take about one second. A normal paste hides the window immediately.
    assert!(elapsed >= Duration::from_millis(800), "closed after {elapsed:?}");
    soon("only a copy on held Enter", || has_text("first line"));
    sleep(Duration::from_millis(350));
    assert!(belongs_to(edit, notepad));
    assert_eq!(text_of(edit), "unchanged");
    println!("held Enter copied without pasting after {} ms", elapsed.as_millis());
}

/// Use the window's own monitor, work area and scale, including when the screen is narrower than the hosted default.
pub(super) fn room_for_notes(hub: &Running) -> bool {
    let owner = owned_window(hub);
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut place = RECT::default();
    // SAFETY: both rectangles live through the calls, and owner belongs to the test program.
    let scale = unsafe {
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
        GetWindowRect(owner, &mut place).unwrap();
        GetDpiForWindow(owner).max(96) as f32 / 96.0
    };
    let work = info.rcWork;
    let available = work.right - place.right - (8.0 * scale).round() as i32;
    println!(
        "desktop work area {} x {}, scale {scale}, room {available}px",
        work.right - work.left,
        work.bottom - work.top
    );
    available >= (180.0 * scale).round() as i32
}

/// Deliver committed Unicode text, not an assertion about any particular IME's composition or candidate selection.
fn type_text(text: &str) {
    for unit in text.encode_utf16() {
        let event = |flags| {
            let ki = KEYBDINPUT { wScan: unit, dwFlags: KEYEVENTF_UNICODE | flags, ..Default::default() };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        };
        send(&[event(KEYBD_EVENT_FLAGS(0)), event(KEYEVENTF_KEYUP)]);
    }
}

pub(super) fn committed_text_and_session_messages(folder: &Folder, hub: &Running, has_room: bool) {
    let edit = input(hub);
    let notes_before = folder.asked("FastNotes").len();
    type_text("中文測試");
    soon("committed Chinese text", || text_of(edit) == "中文測試");
    soon("the exact committed query", || folder.asked("FastFiles").contains(r#"text: "中文測試""#));
    if has_room {
        soon("the new query reaches the panel", || {
            folder.asked("FastNotes")[notes_before..]
                .lines()
                .any(|line| line.contains("ShowResults") && line.contains("中文測試"))
        });
    }

    // Only exercise the program's message handlers. Do not change the Windows session.
    let notify = |event: u32| {
        let owner = owned_window(hub);
        // SAFETY: a numeric notification to the test process, without pointers.
        unsafe { SendMessageW(owner, WM_WTSSESSION_CHANGE, Some(WPARAM(event as usize)), None) };
    };
    let next = folder.asked("FastNotes").len();
    notify(WTS_SESSION_LOCK);
    soon("the lock notification clears the query", || is_gone(HUB) && text_of(edit).is_empty());
    if has_room {
        soon("the lock notification dismisses the panel", || folder.asked("FastNotes")[next..].contains("HideResults"));
    }

    press(&OPEN);
    soon("the window after the lock message", || is_in_front(HUB));
    press(&[VK_F2]);
    soon("a pending capture", || is_in_front(CAPTURE));
    assert!(belongs_to(window(CAPTURE).unwrap(), hub));
    drag((100, 100), (200, 150));
    let before = sequence();
    notify(WTS_REMOTE_DISCONNECT);
    soon("the disconnect notification discards the capture", || is_gone(CAPTURE) && is_gone(HUB));
    assert_eq!(sequence(), before);
    println!("committed Chinese input and synthetic lock/disconnect messages passed");
}

pub(super) fn delete_and_recover_pin(folder: &Folder, hub: Running, notepad: &Running, edit: HWND, pins: &Path) {
    // These copies must come from another program so that the real clipboard watcher admits them.
    for text in ["z older", "z newer"] {
        assert!(belongs_to(edit, notepad));
        let value = windows::core::HSTRING::from(text);
        // SAFETY: the text lives through the call and all messages go to the test's original Notepad control.
        unsafe {
            SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(value.as_ptr() as isize)));
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            SendMessageW(edit, WM_COPY, None, None);
        }
        soon("the test copy", || has_text(text));
        sleep(Duration::from_millis(700));
    }
    press(&OPEN);
    soon("two test rows", || is_in_front(HUB));
    press(&[VK_F1]);
    let filter = input(&hub);
    press(&[letter(b'z')]);
    soon("the common filter", || text_of(filter) == "z");
    press(&[VK_CONTROL, VK_DELETE, VK_DELETE]);
    assert_eq!(text_of(filter), "z");
    press(&[VK_CONTROL, letter(b'p')]);
    let saved =
        || PinFile::open(pins).is_ok_and(|(_, saved)| matches!(saved.texts(), [only] if only.as_str() == "z older"));
    soon("a repeated Ctrl+Delete leaves exactly the older row to pin", saved);
    let original = fs::read(pins).unwrap();

    // Refuse replacement of this synthetic file only. An unpin must affect memory but leave the old file intact.
    let held = File::options().read(true).share_mode(FILE_SHARE_READ.0).open(pins).unwrap();
    press(&[VK_DOWN]);
    press(&[VK_CONTROL, letter(b'p')]);
    press(&[VK_CONTROL, VK_DELETE]);
    let before = sequence();
    press(&[VK_CONTROL, VK_RETURN]);
    assert!(is_in_front(HUB) && sequence() == before, "the unpinned entry should be gone from memory");
    press(&[VK_ESCAPE]);
    soon("the window closes before restart", || is_gone(HUB));
    drop(held);
    assert_eq!(fs::read(pins).unwrap(), original);
    soon("no recovered pin is already on the clipboard", || has_text("z newer"));
    drop(hub);

    let again = folder.start("FastHub");
    soon("restart with the saved pin", || is_in_front(HUB));
    assert!(saved());
    press(&[VK_F1]);
    let filter = input(&again);
    type_text("older");
    soon("the recovered pin's filter", || text_of(filter) == "older");
    let before = sequence();
    press(&[VK_CONTROL, VK_RETURN]);
    soon("the original pin is usable after restart", || is_gone(HUB) && sequence() != before && has_text("z older"));
    println!("repeated Ctrl+Delete, blocked unpin save and pin recovery after restart passed");
}
