//! The sign beside the clock, its menu, and what is said there while the window is closed.
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_NONE, NIM_ADD,
                NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICONDATAW_0, NOTIFYICON_VERSION_4,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics, LoadImageW, PostMessageW,
                SetForegroundWindow, TrackPopupMenu, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, MENU_ITEM_FLAGS, MF_CHECKED,
                MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
                WM_APP, WM_NULL,
            },
        },
    },
};

/// Sent to the window when something happens to the sign.
pub const WM_TRAY: u32 = WM_APP + 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Search,
    Clipboard,
    Capture,
    Records,
    LockAll,
    Settings,
    Quit,
}

pub struct Tray(NOTIFYICONDATAW);

impl Tray {
    pub fn new(window: HWND) -> Self {
        let mut about = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon(),
            Anonymous: NOTIFYICONDATAW_0 { uVersion: NOTIFYICON_VERSION_4 },
            ..Default::default()
        };
        copy(&mut about.szTip, "FastHub");
        let tray = Self(about);
        tray.show();
        tray
    }

    /// Also when Explorer has started anew and forgotten it.
    pub fn show(&self) {
        // SAFETY: the structure is as large as it says and outlives the calls.
        unsafe {
            _ = Shell_NotifyIconW(NIM_ADD, &self.0);
            _ = Shell_NotifyIconW(NIM_SETVERSION, &self.0);
        }
    }

    pub fn tell(&self, words: &str) {
        let mut about = self.0;
        about.uFlags = NIF_INFO | NIF_SHOWTIP;
        about.dwInfoFlags = NIIF_NONE;
        copy(&mut about.szInfo, words);
        copy(&mut about.szInfoTitle, "FastHub");
        // SAFETY: as above.
        _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &about) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: as above.
        _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.0) };
    }
}

fn icon() -> HICON {
    // SAFETY: the icon 1 is part of this program. It lives as long as the program.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return HICON::default() };
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let name = PCWSTR(std::ptr::without_provenance(1));
        LoadImageW(Some(module.into()), name, IMAGE_ICON, width, height, LR_DEFAULTCOLOR)
            .map_or(HICON::default(), |icon| HICON(icon.0))
    }
}

/// As much as fits, always with a zero at the end and never half a character.
fn copy(to: &mut [u16], text: &str) {
    let mut at = 0;
    for c in text.chars() {
        if at + c.len_utf16() >= to.len() {
            break;
        }
        at += c.encode_utf16(&mut to[at..]).len();
    }
    to[at] = 0;
}

/// Shows the menu and waits for the choice. Messages go on meanwhile.
pub fn menu(window: HWND, is_recording: bool) -> Option<Pick> {
    use Pick::*;
    let entries = [
        Some((Search, "搜尋")),
        Some((Clipboard, "剪貼簿")),
        Some((Capture, "截圖")),
        None,
        Some((Records, "記錄剪貼簿")),
        Some((LockAll, "鎖定全部")),
        None,
        Some((Settings, "設定")),
        Some((Quit, "結束 FastHub")),
    ];
    // SAFETY: the texts live through the calls, and the menu is destroyed here.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (at, entry) in entries.iter().enumerate() {
            _ = match entry {
                Some((pick, words)) => {
                    let is_checked = *pick == Records && is_recording;
                    let flags = MF_STRING | if is_checked { MF_CHECKED } else { MENU_ITEM_FLAGS(0) };
                    AppendMenuW(menu, flags, at + 1, &HSTRING::from(*words))
                }
                None => AppendMenuW(menu, MF_SEPARATOR, 0, w!("")),
            };
        }
        let mut at = POINT::default();
        _ = GetCursorPos(&mut at);
        // Without this the menu would stay when the user clicks elsewhere.
        _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, flags, at.x, at.y, None, window, None).0;
        _ = PostMessageW(Some(window), WM_NULL, Default::default(), Default::default());
        _ = DestroyMenu(menu);
        entries.get(usize::try_from(picked).ok()?.checked_sub(1)?)?.map(|(pick, _)| pick)
    }
}
