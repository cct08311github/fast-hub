//! Exercise the paste policy in the disposable Windows job. Only a fresh child of this test restricts itself.
use std::{
    env,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    thread::sleep,
    time::{Duration, Instant},
};

use fasthub_core::clipboard::{Content, Privacy};
use fasthub_win::{
    clipboard::{put, sequence},
    keys::{paste_into, window_in_front, window_to_paste_into},
    system::{is_above_us, program_of},
    Window,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND},
    Security::{
        CreateWellKnownSid, GetTokenInformation, IsWellKnownSid, SetTokenInformation, TokenIntegrityLevel,
        WinHighLabelSid, WinLowLabelSid, WinMediumLabelSid, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES,
        TOKEN_ADJUST_DEFAULT, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, WELL_KNOWN_SID_TYPE,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
    UI::{
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowTextW, GetWindowThreadProcessId, PeekMessageW,
            SetForegroundWindow, SetWindowTextW, TranslateMessage, MSG, PM_REMOVE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};

use super::wide;

const TEXT: &str = "合成測試";

/// This trial is authorized only on the designated acceptance branch and its pull request.
pub(super) fn acceptance_job() -> bool {
    env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && env::var("GITHUB_REPOSITORY").as_deref() == Ok("cct08311github/fast-hub")
        && ["GITHUB_REF_NAME", "GITHUB_HEAD_REF"]
            .iter()
            .any(|key| env::var(key).as_deref() == Ok("codex/19-windows-acceptance"))
}

fn hosted() {
    assert!(acceptance_job());
    for (key, value) in [("RUNNER_ENVIRONMENT", "github-hosted"), ("RUNNER_OS", "Windows"), ("GITHUB_JOB", "rust")] {
        assert!(env::var(key).is_ok_and(|s| s == value), "unexpected {key}");
    }
}

struct OwnToken(HANDLE);

impl Drop for OwnToken {
    fn drop(&mut self) {
        // SAFETY: this handle was opened in this process and is closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

#[repr(C)]
struct Label {
    header: TOKEN_MANDATORY_LABEL,
    data: [u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)],
}

impl OwnToken {
    fn open(access: u32) -> Self {
        let mut handle = null_mut();
        // SAFETY: only our own process, with a local output and no duplicated or inherited token.
        assert_ne!(unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut handle) }, 0);
        Self(handle)
    }

    fn level(&self) -> WELL_KNOWN_SID_TYPE {
        let mut used = 0;
        // SAFETY: label and trailing SID have the alignment and capacity passed, and outlive the comparison.
        unsafe {
            let mut label: Label = std::mem::zeroed();
            let size = size_of::<Label>() as u32;
            assert_ne!(GetTokenInformation(self.0, TokenIntegrityLevel, (&raw mut label).cast(), size, &mut used), 0);
            [WinLowLabelSid, WinMediumLabelSid, WinHighLabelSid]
                .into_iter()
                .find(|kind| IsWellKnownSid(label.header.Label.Sid, *kind) != 0)
                .expect("expected a desktop integrity level")
        }
    }

    fn restrict_self(&self) {
        assert_ne!(self.level(), WinLowLabelSid);
        const INTEGRITY: u32 = 0x20; // SE_GROUP_INTEGRITY
                                     // SAFETY: the SID is made directly in the aligned storage following the label. Only the child calls this,
                                     // and only with its own handle. The only possible new label is Low.
        unsafe {
            let mut label: Label = std::mem::zeroed();
            let sid = label.data.as_mut_ptr().cast();
            let mut size = SECURITY_MAX_SID_SIZE;
            assert_ne!(CreateWellKnownSid(WinLowLabelSid, null_mut(), sid, &mut size), 0);
            label.header.Label = SID_AND_ATTRIBUTES { Sid: sid, Attributes: INTEGRITY };
            let bytes = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + size;
            assert_ne!(SetTokenInformation(self.0, TokenIntegrityLevel, (&raw const label).cast(), bytes), 0);
        }
        assert_eq!(self.level(), WinLowLabelSid);
    }
}

/// Started only by verify_paste with an anonymous pipe. Validate the target before each attempt.
#[test]
#[ignore = "child of the hosted clipboard test"]
fn sender() {
    hosted();
    assert_eq!(env::var("FASTHUB_PASTE_CHILD").as_deref(), Ok("1"));
    let mut request = String::new();
    io::stdin().read_to_string(&mut request).unwrap();
    let mut values = request.split_whitespace();
    let parent = values.next().unwrap().parse::<u32>().unwrap();
    let target = Window(values.next().unwrap().parse().unwrap());
    let expected = values.next().unwrap().parse::<u32>().unwrap();
    let low = values.next().unwrap().parse::<bool>().unwrap();
    assert!(values.next().is_none() && parent != std::process::id() && expected != 0);
    assert_eq!(program_of(target).as_deref(), env::current_exe().unwrap().file_name().unwrap().to_str());
    let mut owner = 0;
    // SAFETY: target is checked by Windows. The output is local.
    assert_ne!(unsafe { GetWindowThreadProcessId(target.0 as HWND, &mut owner) }, 0);
    assert_eq!(parent, owner);
    assert_eq!(window_in_front(), target);
    assert!(!is_above_us(target));
    if low {
        OwnToken::open(TOKEN_QUERY | TOKEN_ADJUST_DEFAULT).restrict_self();
    }
    let actual = window_to_paste_into();
    assert_eq!(actual.window, target);
    assert_eq!(sequence(), expected);
    assert_eq!(is_above_us(target), low);
    assert_eq!(paste_into(actual, expected), !low);
    println!("paste sender checked {low}");
}

struct Sender(Child);
impl Drop for Sender {
    fn drop(&mut self) {
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

struct Edit(HWND);
impl Drop for Edit {
    fn drop(&mut self) {
        // SAFETY: this thread created the edit control, and destroys it once.
        unsafe { DestroyWindow(self.0) };
    }
}

impl Edit {
    fn pump(&self) {
        // SAFETY: dispatch only messages from the queue of this thread.
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    fn text(&self) -> String {
        let mut chars = [0u16; 64];
        // SAFETY: same thread and a buffer as long as specified.
        let count = unsafe { GetWindowTextW(self.0, chars.as_mut_ptr(), chars.len() as i32) };
        String::from_utf16(&chars[..count as usize]).unwrap()
    }

    fn attempt(&self, low: bool) {
        let target = Window(self.0 as isize);
        // SAFETY: only this test's own control receives these calls.
        unsafe {
            assert_ne!(SetWindowTextW(self.0, wide("").as_ptr()), 0);
            SetForegroundWindow(self.0);
            SetFocus(self.0);
        }
        self.pump();
        assert_eq!(window_in_front(), target);
        assert!(self.text().is_empty());
        let expected = put(target, &Content::Text(TEXT.to_owned().into()), Privacy::Standard).unwrap();
        let child = Command::new(env::current_exe().unwrap())
            .args(["--ignored", "--exact", "integrity::sender", "--nocapture"])
            .env("FASTHUB_PASTE_CHILD", "1")
            .creation_flags(0x0800_0000) // no console to steal focus
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut sender = Sender(child);
        writeln!(sender.0.stdin.take().unwrap(), "{} {} {expected} {low}", std::process::id(), target.0).unwrap();
        let start = Instant::now();
        loop {
            self.pump();
            if let Some(status) = sender.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(15));
            sleep(Duration::from_millis(5));
        }
        let mut report = String::new();
        sender.0.stdout.take().unwrap().read_to_string(&mut report).unwrap();
        assert!(report.contains(&format!("paste sender checked {low}")));
        for _ in 0..50 {
            self.pump();
            sleep(Duration::from_millis(5));
        }
        assert_eq!(sequence(), expected);
        assert_eq!(window_in_front(), target);
        assert_eq!(self.text(), if low { "" } else { TEXT });
    }
}

pub(super) fn verify_paste() {
    hosted();
    let before = OwnToken::open(TOKEN_QUERY).level();
    assert_ne!(before, WinLowLabelSid);
    // SAFETY: the class name lives through the call and the new window is owned by this test thread.
    let raw = unsafe {
        CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            80,
            80,
            380,
            120,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!raw.is_null());
    let edit = Edit(raw);
    edit.attempt(false);
    edit.attempt(true);
    assert_eq!(OwnToken::open(TOKEN_QUERY).level(), before);
    // Record execution even when a successful test's regular output is captured.
    io::stdout().write_all(b"equal integrity pasted and low integrity refused, parent unchanged\n").unwrap();
}
