//! Runs the real program like a user does, with pretended tools beside it. It takes over the keyboard, the mouse and
//! the clipboard. Run only in an empty, disposable desktop (hosted CI, or set FASTHUB_DISPOSABLE=1 there):
//! `cargo build -p fasthub --example pretend` and then `cargo test -p fasthub --test windows -- --ignored`
#![cfg(windows)]
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use fasthub_core::{
    clipboard::{Content, Privacy},
    image::Image,
};
use windows::{
    core::{w, GUID, PCWSTR},
    Win32::{
        Foundation::{HGLOBAL, HWND, LPARAM, RECT, WPARAM},
        System::{
            Com::CoTaskMemFree,
            DataExchange::{CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::{
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
                MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_DOWN,
                VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_HOME, VK_MENU, VK_NEXT, VK_RETURN, VK_SPACE, VK_UP,
            },
            Shell::{FOLDERID_LocalAppData, FOLDERID_Programs, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
            WindowsAndMessaging::{
                FindWindowExW, FindWindowW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
                IsWindowVisible, SendMessageW, SetCursorPos, SetForegroundWindow, WM_GETTEXT, WM_KEYDOWN, WM_SETTEXT,
            },
        },
    },
};

#[path = "windows/acceptance.rs"]
mod acceptance;
#[path = "windows/rollback.rs"]
mod rollback;

/// Ends the program when the test ends, however it does.
struct Running(Child);

impl Running {
    /// Waits for it to end by itself, but not forever.
    #[track_caller]
    fn ended(&mut self, what: &str) -> ExitStatus {
        let mut status = None;
        soon(what, || {
            status = self.0.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        _ = self.0.kill();
        // A test that has failed already must not fail here once more.
        for _ in 0..1000 {
            if !matches!(self.0.try_wait(), Ok(None)) {
                break;
            }
            sleep(Duration::from_millis(10));
        }
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        // Only our newly created, per-process test directory.
        _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn file(&self, tool: &str) -> PathBuf {
        self.0.join(tool).join(format!("{tool}.exe"))
    }

    fn start(&self, tool: &str) -> Running {
        let log = File::create(self.0.join(format!("{tool}.txt"))).unwrap();
        // Without a console window, which would be in the way.
        let mut command = Command::new(self.file(tool));
        Running(command.stdin(Stdio::null()).stdout(log).creation_flags(0x0800_0000).spawn().unwrap())
    }

    /// What was asked of a pretended tool until now.
    fn asked(&self, tool: &str) -> String {
        fs::read_to_string(self.0.join(format!("{tool}.txt"))).unwrap()
    }
}

/// Waits until it is so, and says how long that took.
#[track_caller]
fn soon(what: &str, mut is_so: impl FnMut() -> bool) -> Duration {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited in vain: {what}");
        sleep(Duration::from_millis(2));
    }
    start.elapsed()
}

fn send(inputs: &[INPUT]) {
    // SAFETY: the size is that of the entries.
    assert_eq!(unsafe { SendInput(inputs, size_of::<INPUT>() as i32) }, inputs.len() as u32);
}

fn key(code: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: code, dwFlags: flags, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

/// Presses the last key while the others are held.
fn press(keys: &[VIRTUAL_KEY]) {
    let down = keys.iter().map(|code| key(*code, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|code| key(*code, KEYEVENTF_KEYUP));
    send(&down.chain(up).collect::<Vec<_>>());
    // Nobody types faster, and the next key may be for another window.
    sleep(Duration::from_millis(60));
}

fn letter(letter: u8) -> VIRTUAL_KEY {
    VIRTUAL_KEY(letter.to_ascii_uppercase().into())
}

fn drag(from: (i32, i32), to: (i32, i32)) {
    let button = |flags| {
        let mi = MOUSEINPUT { dwFlags: flags, ..Default::default() };
        send(&[INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }]);
        sleep(Duration::from_millis(60));
    };
    let go = |(x, y)| {
        // SAFETY: no conditions.
        unsafe { SetCursorPos(x, y) }.unwrap();
        sleep(Duration::from_millis(60));
    };
    go(from);
    button(MOUSEEVENTF_LEFTDOWN);
    go(to);
    button(MOUSEEVENTF_LEFTUP);
}

fn window(class: PCWSTR) -> Option<HWND> {
    // SAFETY: the name is static.
    unsafe { FindWindowW(class, None) }.ok()
}

fn is_in_front(class: PCWSTR) -> bool {
    // SAFETY: no conditions.
    unsafe { window(class).is_some_and(|window| IsWindowVisible(window).as_bool() && GetForegroundWindow() == window) }
}

fn is_gone(class: PCWSTR) -> bool {
    // SAFETY: no conditions.
    !window(class).is_some_and(|window| unsafe { IsWindowVisible(window) }.as_bool())
}

fn text_of(edit: HWND) -> String {
    let mut text = [0u16; 1000];
    // SAFETY: the length goes with the buffer.
    let length =
        unsafe { SendMessageW(edit, WM_GETTEXT, Some(WPARAM(text.len())), Some(LPARAM(text.as_mut_ptr() as isize))) };
    String::from_utf16(&text[..length.0 as usize]).unwrap()
}

/// Only a disposable session may receive simulated keystrokes. Stop before writing anything if it is not empty.
fn isolated_session() {
    let hosted = std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted");
    assert!(
        hosted || std::env::var("FASTHUB_DISPOSABLE").as_deref() == Ok("1"),
        "requires a disposable Windows desktop"
    );
    for name in [
        "FastHub",
        "FastSetup",
        "FastOcr",
        "FastFiles",
        "FastEdit",
        "FastPdf",
        "FastRemote",
        "FastNotes",
        "FastVault",
        "notepad",
    ] {
        assert_eq!(fasthub_win::system::is_running(&format!("{name}.exe")), Some(false), "close {name} first");
    }
    assert!(window(HUB).is_none() && window(w!("Notepad")).is_none());
}

fn belongs_to(window: HWND, process: &Running) -> bool {
    let mut pid = 0;
    // SAFETY: the output lives through the call.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) != 0 && pid == process.0.id() }
}

fn lay_out() -> Folder {
    let built = Path::new(env!("CARGO_BIN_EXE_FastHub"));
    // To try the very program that is handed out, out of its archive.
    let given = std::env::var_os("FASTHUB_TRY").map(PathBuf::from);
    if let Some(given) = &given {
        assert!(given.is_file(), "FASTHUB_TRY names no file: {}", given.display());
    }
    let root = built.with_file_name(format!("try-hub-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let folder = Folder(root);
    let hub_dir = folder.0.join("FastHub");
    fs::create_dir(&hub_dir).unwrap();
    if let Some(program) = given {
        // Exercise the entire unpacked distribution, failing on extra files even outside hosted CI.
        assert_eq!(program.file_name().unwrap(), "FastHub.exe");
        let mut names = Vec::new();
        for entry in fs::read_dir(program.parent().unwrap()).unwrap() {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            names.push(entry.file_name().into_string().unwrap());
        }
        names.sort();
        assert_eq!(names, ["FastHub.exe", "LICENSE.txt", "THIRD-PARTY-LICENSES.txt", "使用說明.txt"]);
        for name in names {
            fs::copy(program.with_file_name(&name), hub_dir.join(&name)).unwrap();
        }
    } else {
        fs::copy(built, folder.file("FastHub")).unwrap();
    }
    let pretend = built.with_file_name("examples").join("pretend.exe");
    for (tool, program) in [
        ("FastFiles", &pretend),
        ("FastRemote", &pretend),
        ("FastNotes", &pretend),
        ("FastVault", &pretend),
        ("FastSetup", &pretend),
        ("FastOcr", &pretend),
    ] {
        fs::create_dir_all(folder.0.join(tool)).unwrap();
        fs::copy(program, folder.file(tool)).unwrap();
    }
    folder
}

fn known_folder(id: &GUID) -> PathBuf {
    // SAFETY: the text ends with zero and is freed once it was copied.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).unwrap();
        let text = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        PathBuf::from(text.unwrap())
    }
}

/// These files were absent before the test. Do not touch any other user data.
struct Cleared {
    link: PathBuf,
    settings: PathBuf,
}

impl Drop for Cleared {
    fn drop(&mut self) {
        _ = fs::remove_file(&self.link);
        _ = fs::remove_file(&self.settings);
        _ = fs::remove_file(self.settings.with_extension("used"));
        _ = fs::remove_file(self.settings.with_file_name("profile.lock"));
        _ = fs::remove_file(self.settings.with_file_name("pins.dat"));
    }
}

/// The clipboard as another program gets it.
fn copied_as<T>(format: u32, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    // SAFETY: the clipboard is closed again, and the memory is locked while it is read and as long as is said.
    unsafe {
        OpenClipboard(None).ok()?;
        let memory = GetClipboardData(format).ok().map(|handle| HGLOBAL(handle.0));
        let result = memory.and_then(|memory| {
            let bytes = GlobalLock(memory);
            if bytes.is_null() {
                return None;
            }
            let content = read(std::slice::from_raw_parts(bytes.cast(), GlobalSize(memory)));
            _ = GlobalUnlock(memory);
            content
        });
        _ = CloseClipboard();
        result
    }
}

/// Use a known non-black patch as the source of the mask in both output tests.
struct WhitePatch(HWND);

impl WhitePatch {
    fn show() -> Self {
        use fasthub_core::capture::{cut, Rect};
        use windows::Win32::{
            Graphics::{Dwm::DwmFlush, Gdi::UpdateWindow},
            UI::WindowsAndMessaging::{
                CreateWindowExW, WINDOW_STYLE, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
            },
        };
        // SAFETY: a built-in STATIC control with SS_WHITERECT. No pointers beyond the calls.
        let patch = unsafe {
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                w!("STATIC"),
                None,
                WS_POPUP | WS_VISIBLE | WINDOW_STYLE(6),
                80,
                80,
                260,
                160,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            _ = UpdateWindow(window);
            _ = DwmFlush();
            Self(window)
        };
        let screens = fasthub_win::screen::screens().unwrap();
        let region = cut(&screens, &Rect::new(110, 110, 181, 141).unwrap()).unwrap();
        assert!(region.pixels().chunks_exact(3).all(|pixel| pixel != [0; 3]));
        patch
    }
}

impl Drop for WhitePatch {
    fn drop(&mut self) {
        // SAFETY: only the control created on this test thread.
        _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0) };
    }
}

const HUB: PCWSTR = w!("FastHub");
const CAPTURE: PCWSTR = w!("FastHubCapture");
const OPEN: [VIRTUAL_KEY; 3] = [VK_CONTROL, VK_MENU, VK_SPACE];

#[test]
#[ignore = "takes over the keyboard, the mouse and the clipboard"]
fn like_a_user() {
    isolated_session();
    let link = known_folder(&FOLDERID_Programs).join("FastHub.lnk");
    let home = known_folder(&FOLDERID_LocalAppData).join("FastHub");
    // Only a profile created entirely by this test can be moved during the update rehearsal.
    let packaged = std::env::var_os("FASTHUB_TRY").is_some();
    if packaged {
        assert_eq!(home.symlink_metadata().unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }
    let settings = home.join("settings.json");
    for path in [&link, &settings, &home.join("settings.new"), &home.join("pins.dat"), &home.join("profile.lock")] {
        assert_eq!(path.symlink_metadata().unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }
    if home.try_exists().unwrap() {
        assert!(home.symlink_metadata().unwrap().is_dir());
        assert!(!fs::read_dir(&home).unwrap().any(|item| {
            let name = item.unwrap().file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("settings.") || name.starts_with("pins.")
        }));
    }
    let folder = lay_out();
    let cleanup = Cleared { link: link.clone(), settings: settings.clone() };
    // Check requests with the first-use default, before the switch is toggled.
    requests(&folder);
    assert!(!link.try_exists().unwrap(), "a request must not add an entry to the start menu");
    assert!(!settings.try_exists().unwrap());
    portable(&folder, &link);
    if packaged {
        rollback::update_and_restore(&folder, &home);
    }
    assert!(!link.try_exists().unwrap());
    drop(cleanup);
    assert!(!settings.try_exists().unwrap());
    // Only this test process gets a simulated reader, after the distributed program has exited.
    synthetic_text();
}

fn requests(folder: &Folder) {
    let start = || {
        let mut command = Command::new(folder.file("FastHub"));
        command.arg("--request").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        Running(command.spawn().unwrap())
    };
    // The sender wrote a complete object but did not close its end. No action may be taken before EOF.
    let mut stalled = start();
    let mut input = stalled.0.stdin.take().unwrap();
    input.write_all(br#"{"version":1,"request_id":"unfinished","action":"show"}"#).unwrap();
    assert_eq!(stalled.ended("a request without EOF times out").code(), Some(2));
    drop(input);
    assert_eq!(stalled.0.stdout.take().unwrap().read(&mut [0]).unwrap(), 0);
    assert!(is_gone(HUB));

    let ask = |id: &str, action: &str, code: u32| {
        let mut hub = start();
        let request = serde_json::json!({ "version": 1, "request_id": id, "action": action });
        hub.0.stdin.take().unwrap().write_all(request.to_string().as_bytes()).unwrap();

        // Even when the window stays open, the whole answer must be available. Its length in front says where it ends,
        // as the pipe is not closed.
        let mut output = hub.0.stdout.take().unwrap();
        let reading = std::thread::spawn(move || {
            let mut length = [0; 4];
            output.read_exact(&mut length).unwrap();
            let length = u32::from_le_bytes(length);
            assert!(length > 0 && length < 4096, "the answer has a length of {length}");
            let mut bytes = vec![0; length as usize];
            output.read_exact(&mut bytes).unwrap();
            bytes
        });
        soon("the answer", || reading.is_finished());
        let bytes = reading.join().unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(answer["version"], 1);
        assert_eq!(answer["request_id"], id);
        assert_eq!(answer["code"], code);
        hub
    };
    assert!(ask("unsupported", "lock", 4).ended("an unsupported request").success());
    assert!(is_gone(HUB));
    let mut first = ask("start", "show", 0);
    soon("show on startup", || is_in_front(HUB));
    assert!(belongs_to(window(HUB).unwrap(), &first));
    press(&[VK_ESCAPE]);
    soon("the window closes", || is_gone(HUB));
    assert!(ask("refused", "lock", 4).ended("a request refused while running").success());
    assert!(is_gone(HUB));
    assert!(ask("again", "show", 0).ended("forwarding to the running program").success());
    soon("the forwarded show", || is_in_front(HUB));
    assert!(belongs_to(window(HUB).unwrap(), &first));
    assert!(first.0.try_wait().unwrap().is_none());
}

fn portable(folder: &Folder, link: &Path) {
    let version = fasthub_win::system::version_of(&folder.file("FastHub")).expect("a file version");
    let [major, minor, patch] = version;
    assert!(env!("FAST_VERSION").starts_with(&format!("{major}.{minor}.{patch}.")));
    assert_eq!(fasthub_win::system::version_of(&folder.file("FastVault")), Some(version));
    let mut asked = Command::new(folder.file("FastHub"));
    let mut asked = Running(asked.arg("--capabilities").stdout(Stdio::piped()).spawn().unwrap());
    assert!(asked.ended("the capabilities").success());
    let mut told = String::new();
    asked.0.stdout.take().unwrap().read_to_string(&mut told).unwrap();
    let capabilities: serde_json::Value = serde_json::from_str(&told).unwrap();
    assert_eq!(capabilities["version"], 1);
    assert_eq!(capabilities["program"], "FastHub");
    assert_eq!(capabilities["program_version"], env!("FAST_VERSION"));
    assert_eq!(capabilities["actions"], serde_json::json!(["show"]));

    let mut tools = ["FastFiles", "FastRemote", "FastNotes"].map(|tool| (tool, folder.start(tool)));
    soon("the test tools own their listeners", || {
        tools.iter_mut().all(|(name, child)| {
            assert!(child.0.try_wait().unwrap().is_none(), "mock {name} ended");
            folder.0.join(*name).join("ready").is_file()
        })
    });
    let mut notepad = Running(Command::new("notepad.exe").spawn().unwrap());
    soon("Notepad", || {
        window(w!("Notepad")).is_some_and(|window| {
            if !belongs_to(window, &notepad) {
                return false;
            }
            // SAFETY: static texts.
            unsafe { FindWindowExW(Some(window), None, w!("Edit"), None) }.is_ok()
        })
    });
    let editor = window(w!("Notepad")).unwrap();
    // SAFETY: static texts.
    let edit = unsafe { FindWindowExW(Some(editor), None, w!("Edit"), None) }.unwrap();
    assert!(belongs_to(editor, &notepad) && belongs_to(edit, &notepad));

    let start = Instant::now();
    let mut hub = folder.start("FastHub");
    soon("the window after the start", || is_in_front(HUB));
    assert!(belongs_to(window(HUB).unwrap(), &hub));
    println!("portable start after request checks: {} ms", start.elapsed().as_millis());
    press(&[VK_ESCAPE]);
    soon("Escape closes it", || is_gone(HUB));

    // Copying in one program and pasting out of the list.
    assert!(belongs_to(edit, &notepad));
    // SAFETY: static text; windows that are there.
    unsafe {
        SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(w!("first line").0 as isize)));
        _ = SetForegroundWindow(editor);
    }
    soon("Notepad in front", || is_in_front(w!("Notepad")) && window(w!("Notepad")) == Some(editor));
    sleep(Duration::from_millis(300));
    press(&[VK_CONTROL, letter(b'a')]);
    press(&[VK_CONTROL, letter(b'c')]);
    sleep(Duration::from_millis(700));
    assert!(belongs_to(edit, &notepad) && notepad.0.try_wait().unwrap().is_none());
    // SAFETY: as above.
    unsafe { SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(w!("").0 as isize))) };
    let start = Instant::now();
    press(&OPEN);
    soon("the hotkey", || is_in_front(HUB));
    println!("hotkey to window: at most {} ms", start.elapsed().as_millis());
    press(&[VK_F1]);
    // The first Delete clears the one-letter filter. A repeat must not delete the history entry we pin below.
    press(&[letter(b'f')]);
    // SAFETY: the class name is static and the parent is the test program's window.
    let filter = unsafe { FindWindowExW(Some(window(HUB).unwrap()), None, w!("Edit"), None) }.unwrap();
    soon("clipboard filter", || text_of(filter).eq_ignore_ascii_case("f"));
    press(&[VK_HOME]);
    press(&[VK_DELETE, VK_DELETE]);
    soon("Delete clears the filter", || text_of(filter).is_empty());
    // Pinning is the first persistent change, before visiting settings. A clean restart must still record.
    let home = known_folder(&FOLDERID_LocalAppData).join("FastHub");
    let pins = home.join("pins.dat");
    press(&[VK_CONTROL, letter(b'p')]);
    soon("the first pin is on disk", || pins.is_file());
    let settings = fs::read_to_string(home.join("settings.json")).unwrap();
    assert!(fasthub_core::settings::Settings::from_text(&settings).unwrap().records);
    let saved_count = || fasthub_win::pins::PinFile::open(&pins).unwrap().1.texts().len();
    assert_eq!(saved_count(), 1);
    press(&[VK_DOWN]);
    press(&[VK_CONTROL, letter(b'p')]);
    soon("unpinning leaves no saved text", || saved_count() == 0);
    press(&[VK_RETURN]);
    soon("the text is pasted", || text_of(edit) == "first line");
    assert!(is_gone(HUB));
    acceptance::held_enter(&hub, &notepad, edit);

    // Searching, and opening what was found.
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    b"plan".iter().for_each(|key| press(&[letter(*key)]));
    soon("the question", || folder.asked("FastFiles").contains(r#"text: "plan""#));
    soon("the hosts are asked too", || folder.asked("FastRemote").contains(r#"text: "plan""#));
    let has_room = acceptance::room_for_notes(&hub);
    println!("room for the panel of FastNotes: {has_room}");
    if has_room {
        soon("the panel of FastNotes", || {
            folder
                .asked("FastNotes")
                .lines()
                .any(|line| line.contains("ShowResults") && line.contains(r#"text: "plan""#))
        });
    }
    sleep(Duration::from_millis(300));
    press(&[VK_RETURN]);
    let opened = || folder.asked("FastFiles") + &folder.asked("FastRemote");
    soon("one is opened", || opened().contains("OpenItem"));
    soon("the window closes", || is_gone(HUB));
    soon("the panel closes", || !has_room || folder.asked("FastNotes").contains("HideResults"));

    // A screenshot sent to FastNotes. Force a refusal first and explicitly retry without redrawing the mask.
    let patch = WhitePatch::show();
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    press(&[VK_F2]);
    soon("the picture of the screen, which takes the keys", || is_in_front(CAPTURE));
    let mut place = RECT::default();
    // SAFETY: `place` outlives the call.
    unsafe { GetWindowRect(window(CAPTURE).unwrap(), &mut place) }.unwrap();
    assert!(place.right - place.left >= 640);
    drag((100, 100), (300, 200));
    drag((120, 120), (180, 140));
    press(&[VK_CONTROL, letter(b'n')]);
    soon("the refusal keeps the capture", || {
        window(CAPTURE).is_some_and(|window| text_of(window).contains("未接受圖片"))
    });
    assert!(is_in_front(CAPTURE));
    assert!(folder.asked("FastNotes").contains("Capture covered=true first=true"));
    press(&[VK_CONTROL, letter(b'n')]);
    soon("it is gone", || is_gone(CAPTURE));
    let notes = folder.asked("FastNotes");
    assert!(notes.contains("Capture covered=true first=false"));
    assert_eq!(notes.matches("Capture covered=").count(), 2);

    // And one that is copied: what is covered is gone from what other programs get.
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    press(&[VK_F2]);
    soon("the picture of the screen", || is_in_front(CAPTURE));
    drag((100, 100), (300, 200));
    drag((120, 120), (180, 140));
    // The portable package has no approved reader. Trying text preserves both the clipboard and the selection.
    // SAFETY: no conditions.
    let before = unsafe { GetClipboardSequenceNumber() };
    press(&[VK_CONTROL, letter(b't')]);
    // Wait for the other process to handle Ctrl+T, not just for the key events to enter its queue.
    soon("the unavailable notice", || {
        window(CAPTURE).is_some_and(|window| text_of(window).contains("文字辨識尚未啟用"))
    });
    assert!(is_in_front(CAPTURE));
    // SAFETY: no conditions.
    assert_eq!(unsafe { GetClipboardSequenceNumber() }, before);
    while_busy(|| {
        press(&[VK_CONTROL, letter(b'c')]);
        soon("a busy clipboard keeps the capture", || {
            window(CAPTURE).is_some_and(|window| text_of(window).contains("無法寫入剪貼簿"))
        });
        assert!(is_in_front(CAPTURE));
        // SAFETY: no conditions.
        assert_eq!(unsafe { GetClipboardSequenceNumber() }, before);
    });
    press(&[VK_CONTROL, letter(b'c')]);
    soon("it is gone", || is_gone(CAPTURE));
    let mut copied = None;
    soon("the picture is on the clipboard", || {
        copied = copied_as(8, Image::from_dib);
        copied.is_some()
    });
    let copied = copied.unwrap();
    assert_eq!((copied.width(), copied.height()), (201, 101));
    let unmarked = (10 * copied.width() + 10) * 3;
    assert_ne!(copied.pixels()[unmarked..unmarked + 3], [0; 3]);
    drop(patch);
    for y in 20..=40 {
        let row = &copied.pixels()[(y * copied.width() + 20) * 3..][..61 * 3];
        assert!(row.iter().all(|byte| *byte == 0), "row {y} is not covered");
    }

    // A held Enter must not copy an unfinished selection. Send the repeat synchronously, then press again.
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    press(&[VK_F2]);
    soon("the selection", || is_in_front(CAPTURE));
    drag((100, 100), (200, 150));
    let capture = window(CAPTURE).unwrap();
    assert!(belongs_to(capture, &hub));
    // SAFETY: a key message without pointers to our test process's window, with the previous-state bit set.
    let before = unsafe {
        let seq = GetClipboardSequenceNumber();
        SendMessageW(capture, WM_KEYDOWN, Some(WPARAM(usize::from(VK_RETURN.0))), Some(LPARAM((1 << 30) | 1)));
        seq
    };
    assert!(is_in_front(CAPTURE));
    // SAFETY: no conditions.
    assert_eq!(unsafe { GetClipboardSequenceNumber() }, before);
    press(&[VK_RETURN]);
    soon("a new Enter copies the selection", || {
        is_gone(CAPTURE)
            && copied_as(8, Image::from_dib).is_some_and(|image| (image.width(), image.height()) == (101, 51))
    });

    // And one that is left again.
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    press(&[VK_F2]);
    soon("the picture of the screen", || is_in_front(CAPTURE));
    press(&[VK_ESCAPE]);
    soon("it is gone", || is_gone(CAPTURE));

    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    press(&[VK_F3]);
    soon("a quick note", || folder.asked("FastNotes").contains("QuickNote"));
    soon("the window closes", || is_gone(HUB));

    // Everything is locked, and nothing is left to paste.
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    b"lock".iter().for_each(|key| press(&[letter(*key)]));
    press(&[VK_RETURN]);
    soon("the notes are locked", || folder.asked("FastNotes").contains("Lock"));
    // SAFETY: no conditions.
    let after_lock = unsafe { GetClipboardSequenceNumber() };
    let original = text_of(edit);
    press(&[VK_F1]);
    press(&[VK_DOWN]);
    press(&[VK_RETURN]);
    sleep(Duration::from_millis(350));
    assert!(is_in_front(HUB), "there is nothing to paste");
    assert_eq!(text_of(edit), original);
    // SAFETY: no conditions.
    assert_eq!(unsafe { GetClipboardSequenceNumber() }, after_lock);
    press(&[VK_ESCAPE]);
    soon("the window closes", || is_gone(HUB));

    // Locking must not start a closed vault. Opening it explicitly needs no arguments.
    let vault = folder.0.join("FastVault");
    let opened = vault.join("opened.txt");
    let asked = vault.join("asked.txt");
    assert!(!opened.try_exists().unwrap() && !asked.try_exists().unwrap());
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    b"vault".iter().for_each(|key| press(&[letter(*key)]));
    press(&[VK_RETURN]);
    soon("the vault starts", || opened.exists() || asked.exists());
    assert!(opened.is_file() && !asked.try_exists().unwrap());
    soon("the window closes", || is_gone(HUB));

    // Even when a mock installer is nearby, a portable copy must not offer or run it.
    let note = |name: &str| folder.0.join("FastSetup").join(name);
    assert!(!note("asked.txt").exists() && !note("opened.txt").exists());

    // Only an explicit switch adds this copy to the start menu.
    assert!(!link.exists());
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    b"settings".iter().for_each(|key| press(&[letter(*key)]));
    press(&[VK_RETURN]);
    sleep(Duration::from_millis(500));
    // To the last row, and from there up past the six tools.
    (0..5).for_each(|_| press(&[VK_NEXT]));
    (0..6).for_each(|_| press(&[VK_UP]));
    press(&[VK_RETURN]);
    soon("the entry is made", || link.exists());
    // Until FastHub has heard that it was, another press does nothing.
    sleep(Duration::from_millis(500));
    press(&[VK_RETURN]);
    soon("the entry is gone", || !link.exists());
    press(&[VK_ESCAPE]);
    soon("the window closes", || is_gone(HUB));

    assert!(!note("asked.txt").exists() && !note("opened.txt").exists());
    // Even with a sibling FastSetup the word finds only files and hosts.
    let before = ["FastFiles", "FastRemote"].map(|tool| (tool, folder.asked(tool).len()));
    let since = || before.map(|(tool, length)| folder.asked(tool)[length..].to_owned());
    press(&OPEN);
    soon("the window", || is_in_front(HUB));
    // Give folder discovery time to finish.
    sleep(Duration::from_millis(500));
    b"setup".iter().for_each(|key| press(&[letter(*key)]));
    soon("both are asked", || since().iter().all(|asked| asked.contains(r#"text: "setup""#)));
    sleep(Duration::from_millis(300));
    // Were the command still there, it would be the first line, and Enter would open the settings instead.
    press(&[VK_RETURN]);
    soon("one is opened", || since().concat().contains("OpenItem"));
    soon("the window closes", || is_gone(HUB));

    // Starting it again only shows the one that runs.
    let mut second = folder.start("FastHub");
    soon("the first one shows itself", || is_in_front(HUB));
    assert!(second.ended("the second one ends").success());
    assert!(hub.0.try_wait().unwrap().is_none(), "the first one still runs");
    assert!(notepad.0.try_wait().unwrap().is_none());
    assert!(tools.iter_mut().all(|(_, child)| child.0.try_wait().unwrap().is_none()));
    let reader = folder.0.join("FastOcr");
    assert!(!reader.join("asked.txt").try_exists().unwrap() && !reader.join("opened.txt").try_exists().unwrap());
    assert!(!note("asked.txt").exists() && !note("opened.txt").exists());
    acceptance::committed_text_and_session_messages(folder, &hub, has_room);
    acceptance::delete_and_recover_pin(folder, hub, &notepad, edit, &pins);
}

#[path = "support/ocr.rs"]
mod wire;

/// Set Ctrl on this thread only, for the duration of the key message.
fn text_key(window: HWND, repeated: bool) {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState},
        WindowsAndMessaging::WM_KEYDOWN,
    };
    let mut saved = [0; 256];
    // SAFETY: these are full keyboard states and a window on this thread. No pointers in the message.
    unsafe {
        GetKeyboardState(&mut saved).unwrap();
        let mut held = saved;
        held[VK_CONTROL.0 as usize] = 0x80;
        SetKeyboardState(&held).unwrap();
        let flags = if repeated { 1 << 30 } else { 0 };
        SendMessageW(window, WM_KEYDOWN, Some(WPARAM(0x54)), Some(LPARAM(flags)));
        SetKeyboardState(&saved).unwrap();
    }
}

/// Hold the clipboard on another thread without changing it. Never wait indefinitely for the test thread.
fn while_busy(check: impl FnOnce()) {
    let (opened, ready) = std::sync::mpsc::sync_channel(1);
    let (release, wait) = std::sync::mpsc::sync_channel(1);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            // SAFETY: no owner needed for reading. Close on this same thread.
            soon("hold the clipboard", || unsafe { OpenClipboard(None) }.is_ok());
            let _ = opened.send(());
            let released = wait.recv_timeout(Duration::from_secs(10));
            // SAFETY: opened above.
            unsafe { CloseClipboard() }.unwrap();
            released.unwrap();
        });
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        check();
        release.send(()).unwrap();
    });
}

/// EmptyClipboard notifies the previous owner synchronously. Lose focus at that exact point in the copy.
fn deactivate_on_clear(capture: HWND, copy: impl FnOnce()) {
    use std::cell::Cell;

    use fasthub_win::{clipboard, Window};
    use windows::Win32::{
        Foundation::{HINSTANCE, LRESULT},
        System::{DataExchange::CountClipboardFormats, LibraryLoader::GetModuleHandleW},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, HWND_MESSAGE, WM_ACTIVATE,
            WM_DESTROYCLIPBOARD, WNDCLASSW,
        },
    };

    thread_local! {
        static TARGET: Cell<Option<HWND>> = const { Cell::new(None) };
    }
    unsafe extern "system" fn owner(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if message == WM_DESTROYCLIPBOARD {
            if let Some(target) = TARGET.take() {
                // SAFETY: synchronous message to our own capture window. No pointers.
                unsafe { SendMessageW(target, WM_ACTIVATE, Some(WPARAM(0)), None) };
            }
        }
        // SAFETY: pass on the unmodified window message.
        unsafe { DefWindowProcW(window, message, w, l) }
    }
    struct Previous {
        window: HWND,
    }
    impl Drop for Previous {
        fn drop(&mut self) {
            TARGET.set(None);
            // SAFETY: the message-only window belongs to this thread.
            _ = unsafe { DestroyWindow(self.window) };
        }
    }

    // SAFETY: static class name and procedure, created once in this test process.
    let previous = unsafe {
        let module: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(owner),
            hInstance: module,
            lpszClassName: w!("FastHubTestClipboardOwner"),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let window = CreateWindowExW(
            Default::default(),
            class.lpszClassName,
            None,
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module),
            None,
        );
        Previous { window: window.unwrap() }
    };
    let old = Content::Text("before".to_owned().into());
    clipboard::put(Window(previous.window.0 as isize), &old, Privacy::Secret).unwrap();
    TARGET.set(Some(capture));
    copy();
    assert!(TARGET.get().is_none(), "the previous owner was not notified");
    assert!(is_gone(CAPTURE));
    // SAFETY: only inspect the format count while the clipboard is open on this thread.
    unsafe {
        soon("check the cleared clipboard", || OpenClipboard(None).is_ok());
        let count = CountClipboardFormats();
        CloseClipboard().unwrap();
        assert_eq!(count, 0, "neither text nor privacy markers should remain");
    }
}

/// Real window, timer and clipboard. Only the pixels and the pipe reply are made up.
fn synthetic_text() {
    use fasthub::{shot::Picker, win::open_capture};
    use fasthub_core::capture::{Point, Rect, Screen};
    use fasthub_win::{clipboard, Window};
    use windows::Win32::{
        Graphics::Direct2D::{D2D1CreateFactory, ID2D1Factory, D2D1_FACTORY_TYPE_SINGLE_THREADED},
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::WindowsAndMessaging::{
            DispatchMessageW, GetWindowThreadProcessId, KillTimer, PeekMessageW, MSG, PM_REMOVE, WM_ACTIVATE,
            WM_KEYDOWN, WM_TIMER,
        },
    };

    // SAFETY: all the windows and graphics objects are gone before CoUninitialize.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().unwrap();
    let blank = || {
        let screen = Screen { area: Rect::new(0, 0, 600, 360).unwrap(), image: Image::black(600, 360).unwrap() };
        Picker::new(vec![screen], vec![], Point { x: 2, y: 2 }).unwrap()
    };
    let start = || {
        let (send, jobs) = std::sync::mpsc::sync_channel(1);
        // SAFETY: no pointers. Everything is on this thread.
        let d2d: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.unwrap();
        open_capture(blank().with_ocr(send), fast_ui::theme::DARK, d2d.clone()).unwrap();
        assert!(open_capture(blank(), fast_ui::theme::DARK, d2d).is_err());
        let window = window(CAPTURE).unwrap();
        let mut pid = 0;
        // SAFETY: pid is writable. Only send keys to the window made here.
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        assert_eq!(pid, std::process::id());
        soon("the capture window in front", || is_in_front(CAPTURE));
        // SAFETY: no pointers in the message.
        unsafe { SendMessageW(window, WM_KEYDOWN, Some(WPARAM(VK_RETURN.0.into())), None) };
        (window, jobs)
    };

    let (window, jobs) = start();
    let before = clipboard::sequence();
    text_key(window, false);
    let cancelled = jobs.try_recv().unwrap();
    // SAFETY: simulated deactivation of our window.
    unsafe { SendMessageW(window, WM_ACTIVATE, Some(WPARAM(0)), None) };
    assert!(is_gone(CAPTURE));
    cancelled.run(|_, _| panic!("lost focus"));
    assert_eq!(clipboard::sequence(), before);

    let (window, jobs) = start();
    let text = wire::reply(&[vec!["甲"], vec!["乙"]]);
    let answer = |bytes: &[u8], exit| {
        jobs.try_recv().unwrap().run(|request, _| {
            let reply = request.exchange(std::io::sink(), wire::READY.chain(bytes))?;
            reply.after_exit(exit)
        });
    };
    let next_tick = |window| {
        let mut msg = MSG::default();
        soon("the text timer", || {
            // SAFETY: dispatch only the timer message retrieved for this window.
            unsafe {
                if !PeekMessageW(&mut msg, Some(window), WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                    return false;
                }
                DispatchMessageW(&msg);
            }
            true
        });
        msg.wParam.0
    };
    let tick = || {
        next_tick(window);
    };
    let copied_text = || copied_as(13, |bytes| Some(Content::from_text(bytes)));
    // Another clipboard listener may still hold it after we let go. Use the four attempts left after one busy tick.
    let finish = || {
        for _ in 0..4 {
            if is_gone(CAPTURE) || !text_of(window).contains("正在辨識文字") {
                break;
            }
            tick();
        }
    };
    // Only the first Esc should cancel. Repeats must not remove the selection or close its window.
    text_key(window, false);
    let cancelled = jobs.try_recv().unwrap();
    for flags in [0, 1 << 30, 1 << 30] {
        // SAFETY: our own window, no pointers.
        unsafe { SendMessageW(window, WM_KEYDOWN, Some(WPARAM(VK_ESCAPE.0.into())), Some(LPARAM(flags))) };
    }
    cancelled.run(|_, _| panic!("Esc must cancel the request"));
    assert!(is_in_front(CAPTURE));
    assert!(text_of(window).contains("已取消文字辨識"));
    for (bytes, exit, notice) in [
        (text.as_slice(), Some(2), "文字辨識中斷"),
        (wire::READY, Some(0), "沒有辨識到文字"),
        (wire::READY, Some(2), "文字辨識中斷"),
        (&[4, 0, 0, 0], Some(0), "辨識結果無法安全複製"),
        (wire::READY, None, "文字辨識中斷"),
        (text.as_slice(), None, "文字辨識中斷"),
    ] {
        text_key(window, false);
        answer(bytes, exit);
        tick();
        assert!(is_in_front(CAPTURE));
        assert_eq!(clipboard::sequence(), before);
        assert!(text_of(window).contains(notice));
    }
    // Five failed attempts stop the timer and leave the selection available.
    text_key(window, false);
    answer(&text, Some(0));
    while_busy(|| {
        // A failed open is retryable. It must not even reach the final write checks.
        let other = Content::Text("other".to_owned().into());
        let owner = Window(window.0 as isize);
        let result = clipboard::put_recognized(owner, &other, before, || panic!("clipboard still held"));
        assert_eq!(result, fasthub_core::clipboard::CopyResult::Busy);
        assert_eq!(clipboard::sequence(), before);
        for _ in 0..4 {
            tick();
            assert!(text_of(window).contains("正在辨識文字"));
        }
        let timer = next_tick(window);
        assert!(text_of(window).contains("無法寫入剪貼簿"));
        // SAFETY: the same live window and the ID from its fifth tick. The handler must have removed this timer.
        assert!(unsafe { KillTimer(Some(window), timer) }.is_err());
    });
    assert!(is_in_front(CAPTURE));
    assert_eq!(clipboard::sequence(), before);
    // The clipboard changes between the first attempt and a retry.
    text_key(window, false);
    answer(&text, Some(0));
    while_busy(tick);
    let newer = Content::Text("newer".to_owned().into());
    clipboard::put(Window(window.0 as isize), &newer, Privacy::Secret).unwrap();
    // Closing the clipboard can advance the sequence again. Compare the two closed states and the actual text.
    let state = clipboard::sequence();
    finish();
    assert!(!text_of(window).contains("正在辨識文字"), "{}", text_of(window));
    assert_eq!(clipboard::sequence(), state);
    soon("the newer copy is untouched", || copied_text().as_ref() == Some(&newer));
    assert!(is_in_front(CAPTURE));
    text_key(window, true);
    assert!(jobs.try_recv().is_err(), "a held key must not start another job");
    text_key(window, false);
    answer(&text, Some(0));
    while_busy(tick);
    assert!(is_in_front(CAPTURE));
    assert_eq!(clipboard::sequence(), state);
    finish();
    assert!(is_gone(CAPTURE), "{}", text_of(window));
    let expected = Content::Text("甲\r\n乙".to_owned().into());
    soon("the recognized text", || copied_text().as_ref() == Some(&expected));

    let (window, jobs) = start();
    deactivate_on_clear(window, || {
        text_key(window, false);
        jobs.try_recv().unwrap().run(|request, _| {
            request.exchange(std::io::sink(), wire::READY.chain(text.as_slice()))?.after_exit(Some(0))
        });
        for _ in 0..5 {
            next_tick(window);
            if is_gone(CAPTURE) {
                break;
            }
        }
    });
    // SAFETY: matches the initialization above.
    unsafe { CoUninitialize() };
}
