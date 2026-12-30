//! Keys: those that work in every program, and pressing Ctrl+V for the user.
use std::{io, thread, time::Duration};

use fasthub_core::settings::Hotkey;
use windows_sys::Win32::{
    System::Threading::GetCurrentProcessId,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
            KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_CONTROL, VK_LCONTROL, VK_LMENU,
            VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_V,
        },
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, SetForegroundWindow,
            GUITHREADINFO,
        },
    },
};

use crate::{system::is_above_us, Window};

/// Takes a combination from all programs. `window` of this thread gets `WM_HOTKEY` with the id.
pub fn take(window: Window, id: i32, hotkey: Hotkey) -> io::Result<()> {
    let held = [(hotkey.ctrl, MOD_CONTROL), (hotkey.alt, MOD_ALT), (hotkey.shift, MOD_SHIFT)];
    let held = held.iter().filter(|(is_held, _)| *is_held).fold(MOD_NOREPEAT, |all, (_, key)| all | key);
    // SAFETY: a window of this thread.
    match unsafe { RegisterHotKey(window.raw(), id, held, hotkey.key.into()) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

pub fn give_back(window: Window, id: i32) {
    // SAFETY: a window of this thread. One that was not taken is only an error.
    unsafe { UnregisterHotKey(window.raw(), id) };
}

/// A window to paste into, with whose it is. Windows gives the number of a window that is gone to another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub window: Window,
    process: u32,
    thread: u32,
}

impl Target {
    fn of(window: Window) -> Self {
        let mut process = 0;
        // SAFETY: only fills the value. A window that is gone gives 0.
        let thread = unsafe { GetWindowThreadProcessId(window.raw(), &mut process) };
        Self { window, process, thread }
    }
}

/// The window to paste into later: the one in front, unless it belongs to this program or to the taskbar, which are in
/// front only because the user went there to open FastHub.
pub fn window_to_paste_into() -> Target {
    let target = Target::of(window_in_front());
    let window = target.window;
    let mut class = [0u16; 32];
    // SAFETY: the length goes with the buffer, and a window that is gone only gives an error.
    let is_other = unsafe {
        let length = GetClassNameW(window.raw(), class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        let is_taskbar = class.starts_with("Shell_")
            || class == "NotifyIconOverflowWindow"
            || class.starts_with("TopLevelWindowForOverflow");
        target.process != GetCurrentProcessId() && !is_taskbar
    };
    if is_other {
        target
    } else {
        Target::of(Window(0))
    }
}

/// Waits until Enter is let go, but not forever. False when it is still held: then nothing may be pasted, because it
/// would come again in the window that is pasted into.
pub fn wait_for_enter() -> bool {
    // SAFETY: no conditions.
    let is_held = || unsafe { GetAsyncKeyState(VK_RETURN.into()) } < 0;
    (0..4).any(|_| soon(|| !is_held()))
}

/// Brings a window back to the front and presses Ctrl+V in it. False when the user has to do that: the window does not
/// come to the front or is not the one it was, it has more rights, or Windows does not take all the keys.
pub fn paste_into(target: Target, expected: u32) -> bool {
    let window = target.window;
    // SAFETY: a window that is gone only gives an error.
    unsafe { SetForegroundWindow(window.raw()) };
    if window.0 == 0 || !soon(|| window_in_front() == window) {
        return false;
    }
    // It is in front before it has chosen which of its parts takes the keys. Some never say, and get them anyway.
    soon(has_focus);
    if window_in_front() != window {
        return false;
    }
    // What the user still holds from choosing the entry would make another combination of it.
    let held = [VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LCONTROL, VK_RCONTROL, VK_LWIN, VK_RWIN];
    // SAFETY: no conditions.
    let held = held.into_iter().filter(|key| unsafe { GetAsyncKeyState((*key).into()) } < 0);
    let presses = [(VK_CONTROL, false), (VK_V, false), (VK_V, true), (VK_CONTROL, true)];
    let inputs: Vec<INPUT> = held.map(|key| (key, true)).chain(presses).map(|(key, is_up)| input(key, is_up)).collect();
    // Asked right before sending. These are calls of their own, so a very short gap remains in which the window in
    // front can still change; nothing can close it.
    if is_above_us(window)
        || window_in_front() != window
        || Target::of(window) != target
        || !can_paste(expected, crate::clipboard::sequence())
    {
        return false;
    }
    let sent = send(&inputs);
    if sent > 0 && sent < inputs.len() {
        // Nothing must stay held down.
        send(&[input(VK_V, true), input(VK_CONTROL, true)]);
    }
    sent == inputs.len()
}

fn can_paste(expected: u32, current: u32) -> bool {
    expected != 0 && current == expected
}

#[test]
fn only_the_selected_copy_can_be_pasted() {
    assert!(!can_paste(0, 0));
    assert!(!can_paste(17, 0));
    assert!(!can_paste(17, 18));
    assert!(can_paste(17, 17));
}

/// How many of them Windows took.
fn send(inputs: &[INPUT]) -> usize {
    // SAFETY: the length is that of the list, and the size that of its entries.
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) as usize }
}

/// Waits up to a quarter of a second.
fn soon(is_so: impl Fn() -> bool) -> bool {
    (0..25).any(|attempt| {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(10));
        }
        is_so()
    })
}

/// Whether some part of the window in front takes the keys.
fn has_focus() -> bool {
    // SAFETY: the structure is as large as it says and lives through the call.
    unsafe {
        let mut about: GUITHREADINFO = std::mem::zeroed();
        about.cbSize = size_of::<GUITHREADINFO>() as u32;
        GetGUIThreadInfo(0, &mut about) != 0 && !about.hwndFocus.is_null()
    }
}

fn input(key: u16, is_up: bool) -> INPUT {
    let flags = if is_up { KEYEVENTF_KEYUP } else { 0 };
    let ki = KEYBDINPUT { wVk: key, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

/// The window the user is working in.
pub fn window_in_front() -> Window {
    // SAFETY: no conditions.
    Window(unsafe { GetForegroundWindow() } as isize)
}
