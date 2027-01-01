//! Takes a picture of every screen, only into memory. The program must be aware of the scaling of each screen
//! (`PerMonitorV2` in its manifest); otherwise Windows hands out scaled positions.
use std::{
    io,
    ptr::{null, null_mut},
};

use fasthub_core::{
    capture::{Rect, Screen},
    image::{Image, MOST_PIXELS},
};
use windows_sys::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, INVALID_HANDLE_VALUE, LPARAM, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::{
                BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush,
                GetDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, DIB_RGB_COLORS, HDC,
                HMONITOR, SRCCOPY,
            },
        },
        UI::WindowsAndMessaging::{EnumWindows, IsIconic, IsWindowVisible},
    },
};

/// All screens and what they show now. The own window has to be hidden before.
pub fn screens() -> io::Result<Vec<Screen>> {
    let mut areas: Vec<Rect> = Vec::new();
    // SAFETY: the list lives through the call, which is the only time `add_screen` runs.
    let is_done = unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add_screen), &raw mut areas as LPARAM) } != 0;
    if !is_done || areas.is_empty() {
        return Err(io::Error::other("no screens"));
    }
    if areas.iter().map(|area| area.width().saturating_mul(area.height())).fold(0, usize::saturating_add) > MOST_PIXELS
    {
        return Err(io::Error::other("the screens are too large"));
    }
    areas.into_iter().map(|area| Ok(Screen { area, image: take(&area)? })).collect()
}

unsafe extern "system" fn add_screen(_: HMONITOR, _: HDC, area: *mut RECT, list: LPARAM) -> BOOL {
    // SAFETY: Windows hands in a valid area, and `screens` the list.
    let (area, list) = unsafe { (&*area, &mut *(list as *mut Vec<Rect>)) };
    list.extend(Rect::new(area.left, area.top, area.right, area.bottom));
    1
}

fn take(area: &Rect) -> io::Result<Image> {
    let (width, height) = (area.width(), area.height());
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative: from top to bottom.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            // SAFETY: plain numbers.
            ..unsafe { std::mem::zeroed() }
        },
        // SAFETY: plain numbers.
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: everything that is made here is released here. The pixels belong to the bitmap and are read before it
    // is deleted; there are four bytes for each of them.
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err(io::Error::other("cannot obtain the screen DC"));
        }
        let memory = CreateCompatibleDC(screen);
        if memory.is_null() {
            ReleaseDC(null_mut(), screen);
            return Err(io::Error::other("cannot create a capture DC"));
        }
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        let mut result = None;
        if !bitmap.is_null() && !pixels.is_null() {
            let before = SelectObject(memory, bitmap);
            if !before.is_null() && before != INVALID_HANDLE_VALUE {
                let (w, h) = (width as i32, height as i32);
                let copied = BitBlt(memory, 0, 0, w, h, screen, area.left(), area.top(), SRCCOPY | CAPTUREBLT) != 0;
                let flushed = GdiFlush() != 0;
                let restored = SelectObject(memory, before) == bitmap;
                if copied && flushed {
                    let bytes = std::slice::from_raw_parts_mut(pixels.cast::<u8>(), width * height * 4);
                    if restored {
                        result = Image::from_screen(width, height, bytes);
                    }
                    zeroize::Zeroize::zeroize(bytes);
                }
            }
        }
        // Release the DC first even if restoring its previous bitmap failed.
        DeleteDC(memory);
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        ReleaseDC(null_mut(), screen);
        result.ok_or_else(|| io::Error::other("the screen cannot be captured"))
    }
}

/// The visible windows from top to bottom, for choosing one with a click.
pub fn windows() -> Vec<Rect> {
    let mut areas: Vec<Rect> = Vec::new();
    // SAFETY: the list lives through the call, which is the only time `add_window` runs.
    unsafe { EnumWindows(Some(add_window), &raw mut areas as LPARAM) };
    areas
}

unsafe extern "system" fn add_window(window: HWND, list: LPARAM) -> BOOL {
    // SAFETY: Windows hands in a window, `windows` the list, and the sizes are those of the values.
    unsafe {
        // Windows of other desktops, and sleeping apps, count as visible but are cloaked.
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
        // The frame without its invisible border.
        let mut area: RECT = std::mem::zeroed();
        let size = size_of::<RECT>() as u32;
        let has_area =
            DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut area).cast(), size) == 0;
        if IsWindowVisible(window) != 0 && IsIconic(window) == 0 && cloaked == 0 && has_area {
            let list = &mut *(list as *mut Vec<Rect>);
            list.extend(Rect::new(area.left, area.top, area.right, area.bottom));
        }
    }
    1
}
