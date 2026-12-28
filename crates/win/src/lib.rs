//! What FastHub needs from Windows. This only carries things back and forth; what to do with them is decided in
//! `fasthub-core`.
#![cfg(windows)]

pub mod clipboard;
pub mod keys;
pub mod pins;
pub mod screen;
pub mod system;

use fasthub_core::Millis;
use windows_sys::Win32::{Foundation::HWND, System::SystemInformation::GetTickCount64};

/// A window of any program. Windows checks it at every call, so it may be gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window(pub isize);

impl Window {
    fn raw(self) -> HWND {
        self.0 as HWND
    }
}

/// The clock of `fasthub-core`. It goes on while the computer sleeps.
pub fn now() -> Millis {
    // SAFETY: no conditions.
    unsafe { GetTickCount64() }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
