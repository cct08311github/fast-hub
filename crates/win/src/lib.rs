//! What FastHub needs from Windows. This only carries things back and forth; what to do with them is decided in
//! `fasthub-core`.
#![cfg(windows)]

pub mod clipboard;
pub mod pins;
pub mod screen;

use fasthub_core::Millis;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

/// The clock of `fasthub-core`. It goes on while the computer sleeps.
pub fn now() -> Millis {
    // SAFETY: no conditions.
    unsafe { GetTickCount64() }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
