//! The window of FastHub, and carrying out what the rest decides.
#[cfg(test)]
mod acceptance;
mod draw;
mod files;
mod overlay;
mod shortcut;
mod tools;
mod tray;

pub use overlay::open as open_capture;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex, PoisonError,
    },
    time::Duration,
};

use fast_protocol::{Action, Answer, Code, Failed, Program, Receiver as Listener, Request, Server};
use fast_ui::{
    d2d::{system_theme, wheel_step, EditStyle, Renderer},
    input::{Event, Key},
    paint::{Font, Painter},
    theme::{Theme, DARK, LIGHT},
};
use fasthub_core::{
    clipboard::{Content, Privacy},
    pins::Pins,
    settings::{Hotkey, TOOLS},
};
use fasthub_win::{
    clipboard::{self, put, Watcher},
    keys::{self, Target},
    now,
    pins::{set_aside, PinFile},
    screen,
    system::{
        are_we_elevated, is_autostart, is_dark, is_first, is_on_network, local_time, program_of, set_autostart, utc_now,
    },
    Window,
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{D2D_RECT_F, D2D_SIZE_U},
                D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_FACTORY_TYPE_SINGLE_THREADED,
                D2D1_HWND_RENDER_TARGET_PROPERTIES,
            },
            Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
            Gdi::{
                GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, HDC, MONITORINFO,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION},
        },
        UI::{
            Controls::{EM_EMPTYUNDOBUFFER, EM_LIMITTEXT, WM_MOUSELEAVE},
            HiDpi::GetDpiForWindow,
            Input::Ime::{ImmAssociateContext, HIMC},
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
                VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_LWIN, VK_MENU, VK_NEXT,
                VK_PRIOR, VK_RETURN, VK_RWIN, VK_SHIFT, VK_SNAPSHOT, VK_UP,
            },
            WindowsAndMessaging::*,
        },
    },
};
use zeroize::Zeroizing;

use self::{
    draw::bitmap,
    files::{choose_program, folder, read_settings, save_settings},
    tools::{Beside, News, Tools},
    tray::{Pick, Tray, WM_TRAY},
};
use crate::{
    hub::{Act, Hub, Mode, Outcome, Press, Registration, SessionWatch, Slot, SLOTS},
    shot::{End, Picker},
    view::{pixels, AfterLoss, Losses, View},
};

/// Sent to the window when something lies in its box.
const WM_MAIL: u32 = WM_APP + 1;
/// Sent by the window to itself, for what has to wait until the present message is done.
const WM_LEFT: u32 = WM_APP + 2;
/// Nobody sits before the session any more: switched to another user, disconnected from afar, or locked. See
/// `WM_WTSSESSION_CHANGE`.
const SESSION_LEFT: [usize; 3] = [2, 4, 7];
const TIMER: usize = 1;
/// Tries again to be told when Windows is locked.
const SESSION_TIMER: usize = 2;
const SESSION_AGAIN: u32 = 3000;
/// How long a screenshot waits for the panel of FastNotes to go.
const PANEL_GOES: Duration = Duration::from_millis(600);
/// Free between the window and the panel of FastNotes.
const BESIDE: f32 = 8.0;
/// How wide that panel is at least, or else it is left out, and at most.
const PANEL: (f32, f32) = (180.0, 320.0);
/// What is offered to other tools.
const OFFERED: [&str; 1] = ["show"];

pub enum Letter {
    News(News),
    Clipboard(u64, clipboard::Event),
    Show,
    /// What the start menu holds now, see `Hub::start_menu_is`.
    StartMenu {
        asked: Option<bool>,
        is_there: Option<bool>,
    },
}

impl From<News> for Letter {
    fn from(news: News) -> Self {
        Self::News(news)
    }
}

/// Lets other threads tell the window something.
#[derive(Clone)]
pub struct Mail {
    box_: Sender<Letter>,
    window: isize,
}

impl Mail {
    pub fn tell(&self, letter: Letter) {
        if self.box_.send(letter).is_ok() {
            // SAFETY: only a number is posted. A window that is gone gives an error.
            _ = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), WM_MAIL, WPARAM(0), LPARAM(0)) };
        }
    }
}

struct Door(Mutex<Mail>);

impl Listener for Door {
    fn offers(&self, action: &str) -> bool {
        OFFERED.contains(&action)
    }

    fn take(&self, request: Request, _caller: u32) -> Answer {
        match (request.action, self.0.lock()) {
            (Action::Show {}, Ok(mail)) => {
                mail.tell(Letter::Show);
                Code::TAKEN.into()
            }
            (Action::Show {}, Err(_)) => Code::BUSY.into(),
            _ => Code::ACTION.into(),
        }
    }
}

/// What has to be done while the app is not borrowed, because messages come in meanwhile.
enum Later {
    Paste(Target, u32),
    Capture,
    Locate(Program),
    Menu,
}

struct App {
    window: HWND,
    edit: HWND,
    renderer: Renderer,
    d2d: ID2D1Factory,
    target: Option<ID2D1HwndRenderTarget>,
    losses: Losses,
    /// The picture in the pane: its entry, its size and itself.
    slide: Option<(u64, (usize, usize), ID2D1Bitmap)>,
    theme: Theme,
    scale: f32,
    style: EditStyle,
    hub: Hub,
    view: View,
    tray: Tray,
    tools: Tools,
    mail: Mail,
    letters: Receiver<Letter>,
    /// The part of the screen that the window may use.
    work: RECT,
    /// Where the window is now, to move it only when something changes.
    place: RECT,
    /// The window the user worked in before.
    before: Target,
    folder: PathBuf,
    may_save_settings: bool,
    first_use: bool,
    pin_file: Option<PinFile>,
    watcher: Option<Watcher>,
    watch_round: u64,
    never: Arc<Mutex<Vec<String>>>,
    taken: Vec<Slot>,
    later: Vec<Later>,
    /// Another window of FastHub is in front.
    is_asking: bool,
    session: SessionWatch,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Nothing when the app is busy: then a call it made sent the window a message at once.
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Changes something, carries out what follows from it, and draws.
fn update(f: impl FnOnce(&mut App) -> Vec<Act>) {
    let later = with(|app| {
        let acts = f(app);
        app.perform(acts);
        app.refresh();
        std::mem::take(&mut app.later)
    });
    later.unwrap_or_default().into_iter().for_each(do_later);
}

pub fn say(words: &str) {
    update(|app| app.hub.say(words));
}

fn do_later(what: Later) {
    match what {
        Later::Paste(before, expected) => {
            if !keys::paste_into(before, expected) {
                say(if expected == 0 || clipboard::sequence() != expected {
                    CLIPBOARD_CHANGED
                } else {
                    "已複製。請到要貼上的視窗按 Ctrl+V"
                });
            }
        }
        Later::Capture => capture(),
        Later::Locate(tool) => {
            let Some(window) = with(|app| {
                app.is_asking = true;
                app.window
            }) else {
                return;
            };
            let path = choose_program(window, tool.name());
            let is_far = matches!(&path, Ok(Some(path)) if is_on_network(Path::new(path)));
            update(|app| {
                app.is_asking = false;
                match path {
                    Ok(Some(_)) if is_far => app.hub.say("只能選這台電腦磁碟上的程式"),
                    Ok(Some(path)) => app.hub.located(tool, path),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        fast_log::error("ChooseProgram", error.code().0);
                        app.hub.say("無法選取程式，請稍後再試")
                    }
                }
            });
        }
        Later::Menu => {
            let Some((window, is_recording)) = with(|app| (app.window, app.hub.settings().records)) else { return };
            let Some(pick) = tray::menu(window, is_recording) else { return };
            match pick {
                // SAFETY: a window of this thread.
                Pick::Quit => _ = unsafe { DestroyWindow(window) },
                Pick::Search => show(Mode::Search),
                Pick::Clipboard => show(Mode::Clipboard),
                Pick::Settings => show(Mode::Settings),
                Pick::Capture => capture(),
                Pick::Records => update(|app| app.hub.set_records(!is_recording)),
                Pick::LockAll => update(|app| app.hub.lock_all(lock_state(), now())),
            }
        }
    }
}

/// Whether another window of FastHub is being used, which has to be left first.
fn is_elsewhere() -> bool {
    overlay::is_open() || with(|app| app.is_asking) != Some(false)
}

/// Opens the window, or closes it when it shows just that already.
fn toggle(mode: Mode) {
    if with(|app| app.hub.is_open() && app.hub.mode() == mode && !app.is_asking) == Some(true) {
        update(|_| vec![Act::Close]);
    } else {
        show(mode);
    }
}

fn show(mode: Mode) {
    if is_elsewhere() {
        return;
    }
    update(|app| app.show(mode));
}

/// The number of the clipboard at a lock. What is done without it is said by the hub.
fn lock_state() -> u32 {
    let state = clipboard::sequence();
    if state == 0 {
        fast_log::error("ClipboardState", "Unknown");
    }
    state
}

fn capture() {
    if is_elsewhere() {
        return;
    }
    update(|app| {
        app.hide();
        app.hub.closed()
    });
    // Waited for while the app is not borrowed. After the time, the picture is taken anyway.
    if let Some(gone) = with(|app| app.tools.hide_notes()).flatten() {
        _ = gone.recv_timeout(PANEL_GOES);
    }
    // Until the window is really gone from the screen.
    for _ in 0..2 {
        // SAFETY: no conditions.
        _ = unsafe { DwmFlush() };
    }
    let mut at = POINT::default();
    // SAFETY: `at` outlives the call.
    _ = unsafe { GetCursorPos(&mut at) };
    let windows = screen::windows();
    let pointer = fasthub_core::capture::Point { x: at.x, y: at.y };
    let opened = match screen::screens() {
        Ok(screens) => Picker::new(screens, windows, pointer).and_then(|picker| {
            with(|app| {
                open_capture(picker, app.theme, app.d2d.clone())
                    .inspect_err(|error| fast_log::error("OpenCapture", error.code().0))
                    .is_ok()
            })
        }),
        Err(error) => {
            fast_log::error("Capture", &error);
            None
        }
    };
    if opened != Some(true) {
        say("無法擷取螢幕");
    }
}

const CLIPBOARD_CHANGED: &str = "剪貼簿內容已變更或無法確認，請重新選取要貼上的項目";

fn copy_failure(error: clipboard::WriteError) -> &'static str {
    let (code, words) = copy_error(error);
    fast_log::error("Copy", code);
    words
}

fn copy_error(error: clipboard::WriteError) -> (i32, &'static str) {
    let (error, notice) = match error {
        clipboard::WriteError::Before(error) => (error, "無法寫入剪貼簿，請再試一次"),
        clipboard::WriteError::After(error) => (error, "原剪貼簿內容已清除，複製失敗，請再試一次"),
    };
    (error.raw_os_error().unwrap_or_default(), notice)
}

#[test]
fn only_warn_of_a_clear_after_it_happened() {
    use clipboard::WriteError::{After, Before};
    let error = || std::io::Error::from_raw_os_error(5);
    assert_eq!(copy_error(Before(error())), (5, "無法寫入剪貼簿，請再試一次"));
    assert_eq!(copy_error(After(error())), (5, "原剪貼簿內容已清除，複製失敗，請再試一次"));
}

fn captured(end: End, id: u64) {
    let mut began = false;
    update(|app| {
        if !overlay::current(id) {
            return Vec::new();
        }
        began = true;
        match end {
            End::Copy(image) => {
                let content = Content::Image(image);
                let owner = Window(app.window.0 as isize);
                match clipboard::put_if_current(owner, &content, Privacy::Standard, || overlay::current(id)) {
                    Ok(state) => {
                        app.tray.tell("截圖已複製");
                        if overlay::finish(id, None, false) {
                            return app.hub.copied(content, Some("FastHub.exe".into()), state, now());
                        }
                    }
                    Err(error) => {
                        let words = copy_failure(error);
                        if !overlay::finish(id, Some(words), false) {
                            return app.hub.say(words);
                        }
                    }
                }
            }
            End::Note(image) => match app.hub.send_shot(&image, now()) {
                Ok(errand) => app.tools.run(errand, Some(id)),
                Err(words) => {
                    overlay::finish(id, Some(words), false);
                }
            },
            End::Save(_) | End::Nothing => unreachable!(),
        }
        Vec::new()
    });
    if !began {
        overlay::finish(id, Some("暫時無法處理，請再試一次"), false);
    }
}

fn shot_error(outcome: &Outcome) -> Option<&'static str> {
    Some(match outcome {
        Outcome::Taken => return None,
        Outcome::NoAnswer => "可能已送達，請先存檔再到筆記確認",
        Outcome::TooLarge => "圖片太大，請先另存圖片",
        Outcome::OnlyOpened => "這一版 FastNotes 無法接收，請先另存圖片",
        Outcome::Refused(_) => "FastNotes 未接受圖片，請另存或再試一次",
        Outcome::NotRunning | Outcome::CannotStart => "無法開啟 FastNotes，請先另存圖片",
    })
}

impl App {
    fn show(&mut self, mode: Mode) -> Vec<Act> {
        if !self.hub.is_open() {
            self.before = keys::window_to_paste_into();
        }
        self.tools.look(self.hub.settings());
        let acts = self.hub.open(mode, now(), local_time(utc_now()));
        let mut at = POINT::default();
        // SAFETY: windows of this thread, and values that outlive the calls.
        unsafe {
            _ = GetCursorPos(&mut at);
            let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut about);
            self.work = about.rcWork;
            // Moved there first, because the scaling belongs to the screen.
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            _ = SetWindowPos(self.window, None, self.work.left, self.work.top, 0, 0, flags);
            self.place = RECT::default();
            self.restyle();
            self.arrange();
            _ = ShowWindow(self.window, SW_SHOW);
            _ = SetForegroundWindow(self.window);
            self.focus();
        }
        acts
    }

    fn hide(&mut self) {
        // SAFETY: a window of this thread.
        _ = unsafe { ShowWindow(self.window, SW_HIDE) };
    }

    fn focus(&self) {
        let takes_text = self.hub.takes_text();
        // SAFETY: windows of this thread.
        unsafe {
            _ = ShowWindow(self.edit, if takes_text { SW_SHOWNA } else { SW_HIDE });
            if self.hub.is_open() {
                _ = SetFocus(Some(if takes_text { self.edit } else { self.window }));
            }
        }
    }

    fn perform(&mut self, acts: Vec<Act>) {
        // What follows from an act comes after the rest.
        let mut acts = std::collections::VecDeque::from(acts);
        while let Some(act) = acts.pop_front() {
            acts.extend(self.act(act));
        }
    }

    fn act(&mut self, act: Act) -> Vec<Act> {
        match act {
            Act::Ask(ask) => self.tools.ask(ask),
            Act::ShowNotes => {
                // FastNotes shows its own findings, so they come to nobody else.
                let (x, y) = (self.place.right + self.pixels(BESIDE), self.place.top);
                let width = (self.work.right - x).min(self.pixels(PANEL.1));
                let text = self.hub.notes_text().filter(|_| width >= self.pixels(PANEL.0));
                let height = (self.work.bottom - y).min(self.pixels(480.0));
                self.tools.show_notes(text.map(|text| Beside { text: text.to_owned(), x, y, width, height }));
            }
            Act::Run(errand) => self.tools.run(errand, None),
            Act::Paste { content, privacy } => {
                let expected = match self.copy(&content, privacy) {
                    Ok(state) => state,
                    Err(words) => return self.hub.say(words),
                };
                let is_let_go = keys::wait_for_enter();
                self.hide();
                if expected == 0 || clipboard::sequence() != expected {
                    let mut acts = self.hub.closed();
                    acts.extend(self.hub.say(CLIPBOARD_CHANGED));
                    return acts;
                }
                if !is_let_go {
                    return self.hub.enter_stayed_down();
                }
                self.later.push(Later::Paste(self.before, expected));
                return self.hub.closed();
            }
            Act::Copy { content, privacy } => {
                return match self.copy(&content, privacy) {
                    Ok(_) => vec![Act::Close],
                    Err(words) => self.hub.say(words),
                };
            }
            Act::Capture => self.later.push(Later::Capture),
            Act::LockAll => return self.hub.lock_all(lock_state(), now()),
            Act::Close => {
                self.hide();
                return self.hub.closed();
            }
            Act::SetText(text) => {
                // SAFETY: windows of this thread. The notice of the change finds the app busy, and the hub knows.
                unsafe {
                    _ = SetWindowTextW(self.edit, &HSTRING::from(text));
                    SendMessageW(self.edit, EM_EMPTYUNDOBUFFER, None, None);
                }
                self.style.apply(self.edit, self.hub.placeholder());
                self.focus();
                // Always begun anew, so what FastNotes shows beside it belongs to nothing any more.
                self.tools.show_notes(None);
            }
            Act::Save => return self.follow_settings(true),
            Act::RetryWatcher => {
                self.hub.watcher_failed(false);
                let _ = self.follow_settings(false);
                if !self.hub.records() {
                    return self.hub.say("剪貼簿監看未啟動，仍未記錄");
                }
            }
            Act::SavePins => {
                // A normal first pin must not look like lost settings on the next startup.
                let initial = if std::mem::take(&mut self.first_use) {
                    crate::store::save_first_settings(&self.folder, self.hub.settings())
                } else {
                    Ok(())
                };
                if let Err(error) = &initial {
                    fast_log::error("InitialSettings", error);
                }
                let result = match (&self.pin_file, self.hub.pins()) {
                    (Some(file), Some(pins)) => file.save(pins),
                    _ => Ok(()),
                };
                if let Err(error) = result {
                    fast_log::error("SavePins", &error);
                    return self.hub.pins_not_saved();
                }
                if initial.is_err() {
                    return self.hub.say("釘選已儲存。初始設定無法寫入，下次啟動請確認記錄開關");
                }
            }
            Act::RenewPins => {
                let file = self.folder.join("pins.dat");
                if let Err(error) = set_aside(&file) {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        fast_log::error("RenewPins", &error);
                        return self.hub.say("釘選檔無法改名，請稍後再試");
                    }
                }
                match PinFile::open(&file) {
                    Ok((file, pins)) => {
                        self.pin_file = Some(file);
                        self.hub.set_pins(Some(pins));
                    }
                    Err(error) => {
                        fast_log::error("ReopenPins", &error);
                        return self.hub.say("無法開啟新的釘選檔，請稍後再試");
                    }
                }
            }
            Act::Hotkeys => self.take_hotkeys(),
            Act::Autostart(is_on) => {
                let done = std::env::current_exe().and_then(|file| set_autostart(&file, is_on));
                match done {
                    Ok(()) => self.hub.set_autostart(is_on),
                    Err(error) => {
                        fast_log::error("Autostart", &error);
                        if error.kind() == std::io::ErrorKind::InvalidInput {
                            return self.hub.say("登入啟動的路徑太長，請把 FastHub 移到路徑較短的資料夾");
                        }
                        return self.hub.say("Windows 不允許變更這項設定");
                    }
                }
            }
            Act::StartMenu(is_on) => start_menu(self.mail.clone(), Some(is_on), false),
            Act::Locate(tool) => self.later.push(Later::Locate(tool)),
            Act::LookForUpdates => self.tools.look_for_updates(),
            Act::OpenSetup => self.tools.open_setup(),
            Act::Tell(words) => self.tray.tell(&words),
            Act::Forget => {
                self.renderer.clear_cache();
                self.slide = None;
                if !self.hub.is_open() && !self.is_notes_in_front() {
                    self.tools.show_notes(None);
                }
            }
        }
        Vec::new()
    }

    /// The user went on in the panel of FastNotes, which then stays.
    fn is_notes_in_front(&self) -> bool {
        let program = program_of(keys::window_in_front());
        program.is_some_and(|name| name.eq_ignore_ascii_case(&format!("{}.exe", Program::FastNotes.name())))
    }

    /// The number of the clipboard with the content on it, or nothing when it did not get there.
    fn copy(&self, content: &Content, privacy: Privacy) -> std::result::Result<u32, &'static str> {
        put(Window(self.window.0 as isize), content, privacy).map_err(copy_failure)
    }

    /// Writes the settings down, and does as they say.
    fn follow_settings(&mut self, is_new: bool) -> Vec<Act> {
        let settings = self.hub.settings().clone();
        let mut failed = Vec::new();
        if is_new && !self.may_save_settings {
            failed.push("設定檔讀不出來，也不能改名，所以這次的變更不會保留");
        } else if is_new {
            self.first_use = false;
            if let Err(error) = save_settings(&self.folder, &settings) {
                fast_log::error("SaveSettings", &error);
                failed.push("設定存不進磁碟，結束 FastHub 之後就會消失");
            }
        }
        self.never.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&settings.never_from);
        self.tools.look(&settings);
        if !settings.records {
            self.watcher = None;
        } else if self.watcher.is_none() && self.hub.records() {
            let mail = self.mail.clone();
            self.watch_round += 1;
            let round = self.watch_round;
            match Watcher::start(self.never.clone(), move |event| mail.tell(Letter::Clipboard(round, event))) {
                Ok(watcher) => self.watcher = Some(watcher),
                Err(error) => {
                    fast_log::error("Watch", &error);
                    if is_new {
                        failed.push("剪貼簿監看未啟動，請到設定重試");
                    }
                }
            }
        }
        self.hub.watcher_failed(settings.records && self.watcher.is_none());
        if failed.is_empty() {
            Vec::new()
        } else {
            self.hub.say(&failed.join("。"))
        }
    }

    /// Asks Windows to tell when it is locked, and again after a while when it does not take that.
    fn watch_session(&mut self) -> Vec<Act> {
        // SAFETY: a window of this thread.
        let result = unsafe { WTSRegisterSessionNotification(self.window, NOTIFY_FOR_THIS_SESSION) };
        let next = self.session.tried(result.is_ok());
        // SAFETY: a window of this thread.
        unsafe {
            match next {
                Registration::Again => _ = SetTimer(Some(self.window), SESSION_TIMER, SESSION_AGAIN, None),
                Registration::Done | Registration::GivenUp => _ = KillTimer(Some(self.window), SESSION_TIMER),
            }
        }
        match result {
            Err(error) if next == Registration::GivenUp => {
                fast_log::error("Session", error.code().0);
                self.hub.say("Windows 沒有告知何時鎖定，鎖定時不會自動清除像密碼的內容")
            }
            _ => Vec::new(),
        }
    }

    fn take_hotkeys(&mut self) {
        let window = Window(self.window.0 as isize);
        for slot in self.taken.drain(..) {
            keys::give_back(window, slot as i32);
        }
        let mut refused = Vec::new();
        for (slot, hotkey) in self.hub.hotkeys() {
            match keys::take(window, slot as i32, hotkey) {
                Ok(()) => self.taken.push(slot),
                Err(_) => refused.push(slot),
            }
        }
        self.hub.set_refused(refused);
    }

    fn read_mail(&mut self) -> Vec<Act> {
        let mut acts = Vec::new();
        while let Ok(letter) = self.letters.try_recv() {
            match letter {
                Letter::News(News::Answered { source, number, reply }) => {
                    self.hub.answered(source, number, reply, now());
                }
                Letter::News(News::Ended(errand, outcome, shot)) => {
                    if let Some(id) = shot {
                        overlay::finish(id, shot_error(&outcome), outcome == Outcome::NoAnswer);
                    }
                    acts.extend(self.hub.ended(&errand, outcome, now()));
                }
                Letter::News(News::Found { files, has_setup }) => {
                    let there = TOOLS.into_iter().filter(|tool| files.contains_key(tool.name()));
                    self.hub.set_installed(there.collect(), now());
                    self.hub.set_has_setup(has_setup, now());
                }
                // One that waited here while a newer question was asked is dropped.
                Letter::News(News::Updates(round, updates)) if self.tools.is_latest_look(round) => {
                    self.hub.set_updates(updates, now());
                }
                Letter::News(News::Updates(..)) => {}
                Letter::News(News::SetupStarted(is_started)) => acts.extend(self.hub.setup_opened(is_started, now())),
                // A delayed read can finish after the user stopped and then restarted recording.
                Letter::Clipboard(round, _) if self.watcher.is_none() || round != self.watch_round => {}
                Letter::Clipboard(_, clipboard::Event::Copied { content, program, state, local_only }) => {
                    acts.extend(self.hub.received(content, program, local_only, state, now()));
                }
                Letter::Clipboard(_, clipboard::Event::Skipped(why)) => self.hub.skipped(why),
                Letter::Show if overlay::is_open() || self.is_asking => {}
                // Another program may ask for it at any time, so what the user is doing there stays.
                Letter::Show if self.hub.is_open() => {
                    // SAFETY: a window of this thread.
                    _ = unsafe { SetForegroundWindow(self.window) };
                    self.focus();
                }
                Letter::Show => acts.extend(self.show(Mode::Search)),
                Letter::StartMenu { asked, is_there } => {
                    acts.extend(self.hub.start_menu_is(asked, is_there, now()));
                }
            }
        }
        acts
    }

    // What it looks like.

    fn pixels(&self, dips: f32) -> i32 {
        (dips * self.scale).round() as i32
    }

    /// Takes over the colors and the scaling.
    fn restyle(&mut self) {
        // SAFETY: a window of this thread.
        self.scale = unsafe { GetDpiForWindow(self.window) }.max(96) as f32 / 96.0;
        self.theme = system_theme().unwrap_or(if is_dark() { DARK } else { LIGHT });
        self.style = self.renderer.edit_style(&self.theme, self.scale, Font::Title);
        self.style.apply(self.edit, self.hub.placeholder());
        let dips = |pixels: i32| pixels as f32 / self.scale;
        let edge = 48.0;
        let room = (dips(self.work.right - self.work.left) - edge, dips(self.work.bottom - self.work.top) - edge);
        self.view = View::new(room);
    }

    /// Puts the window where it belongs: in the middle, with its upper edge always in the same place.
    fn arrange(&mut self) {
        let (width, height) = self.view.size(&self.hub);
        self.view.place(&mut self.hub);
        self.hub.list.wheel = wheel_step();
        let (width, height) = (self.pixels(width), self.pixels(height));
        let free = self.work.bottom - self.work.top;
        let left = self.work.left + (self.work.right - self.work.left - width) / 2;
        let top = (self.work.top + free / 6).min(self.work.bottom - height).max(self.work.top);
        let place = RECT { left, top, right: left + width, bottom: top + height };
        if place != self.place {
            self.place = place;
            // SAFETY: windows of this thread.
            unsafe {
                _ = SetWindowPos(self.window, None, left, top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                let input = View::input(width as f32 / self.scale);
                let [x, y, w, h] = [input.x, input.y, input.w, input.h].map(|n| self.pixels(n));
                _ = SetWindowPos(self.edit, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }

    /// Draws anew and asks to be woken when something is due next.
    fn refresh(&mut self) {
        if self.hub.is_open() {
            self.arrange();
        }
        let now = now();
        self.hub.notice_shown(now);
        let wake = self.hub.next_time(now).map(|at| at.saturating_sub(now).clamp(10, 1 << 30) as u32);
        // SAFETY: a window of this thread.
        unsafe {
            match wake {
                Some(after) => _ = SetTimer(Some(self.window), TIMER, after, None),
                None => _ = KillTimer(Some(self.window), TIMER),
            }
            _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    /// Draws, and sees to it when that fails. An error comes back only when it is to be noted.
    fn paint(&mut self) -> Result<()> {
        let Err(error) = self.draw() else {
            self.losses.drawn();
            return Ok(());
        };
        // A lost device, as a rule: the next drawing makes a new target.
        (self.target, self.slide) = (None, None);
        match self.losses.lost() {
            AfterLoss::Again => {
                // SAFETY: a window of this thread.
                _ = unsafe { InvalidateRect(Some(self.window), None, false) };
                Ok(())
            }
            AfterLoss::Report => Err(error),
            AfterLoss::Quiet => Ok(()),
        }
    }

    fn draw(&mut self) -> Result<()> {
        let mut area = RECT::default();
        // SAFETY: `area` outlives the call.
        unsafe { GetClientRect(self.window, &mut area) }?;
        let size = D2D_SIZE_U { width: area.right.max(1) as u32, height: area.bottom.max(1) as u32 };
        if self.target.is_none() {
            let window =
                D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: self.window, pixelSize: size, ..Default::default() };
            // SAFETY: the window is alive.
            self.target = Some(unsafe { self.d2d.CreateHwndRenderTarget(&Default::default(), &window) }?);
            self.slide = None;
        }
        let mut painter = Painter::new(self.theme, self.scale, &self.renderer);
        let slide = self.view.paint(&mut self.hub, &mut painter);
        let shapes = painter.finish();
        let Some(target) = &self.target else { return Ok(()) };
        if let (Some(slide), crate::hub::Preview::Image(_, image)) = (&slide, self.hub.preview()) {
            let (width, height) = pixels(&slide.rect, self.scale);
            let size = (width.min(image.width()), height.min(image.height()));
            if self.slide.as_ref().is_none_or(|(id, old, _)| (*id, *old) != (slide.id, size)) {
                self.slide = Some((slide.id, size, bitmap(target, image, size.0, size.1)?));
            }
        }
        // SAFETY: drawing is between BeginDraw and EndDraw.
        unsafe {
            target.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            _ = target.Resize(&size);
            target.BeginDraw();
            let drawn = self.renderer.draw(target, &shapes);
            if let (Some(slide), Some((.., picture))) = (&slide, &self.slide) {
                let r = slide.rect;
                let to = D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                target.DrawBitmap(picture, Some(&to), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            // Also after a failure, and its error counts first.
            target.EndDraw(None, None)?;
            drawn
        }
    }
}

fn is_held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: no pointers.
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// Keys that belong to FastHub, also while the text has the keyboard. While an input method is composing, the code is
/// none of these.
fn take_key(message: &MSG) -> bool {
    let is_down = matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let code = VIRTUAL_KEY(message.wParam.0 as u16);
    // Windows tells of this key only when it is released.
    let is_print = message.message == WM_KEYUP && code == VK_SNAPSHOT;
    let is_ours = with(|app| app.hub.is_open() && (message.hwnd == app.window || message.hwnd == app.edit));
    if !(is_down || is_print) || is_ours != Some(true) {
        return false;
    }
    let (ctrl, alt, shift) = (is_held(VK_CONTROL), is_held(VK_MENU), is_held(VK_SHIFT));
    let is_recording = with(|app| app.hub.recording().is_some()) == Some(true);
    if is_recording && code != VK_ESCAPE {
        let is_modifier = matches!(code.0, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5);
        if !is_modifier && !is_held(VK_LWIN) && !is_held(VK_RWIN) {
            let hotkey = Hotkey { ctrl, alt, shift, key: u8::try_from(code.0).unwrap_or(0) };
            update(|app| app.hub.record(hotkey, now()));
        }
        return true;
    }
    if alt || is_print {
        return false;
    }
    // Held down keys come again and again. Only moving may.
    let is_again = message.lParam.0 & (1 << 30) != 0;
    // SAFETY: a window of this thread.
    let is_empty = with(|app| unsafe { GetWindowTextLengthW(app.edit) } == 0 || !app.hub.takes_text()) == Some(true);
    let press = match code {
        VK_UP => Press::Move(Key::Up),
        VK_DOWN => Press::Move(Key::Down),
        VK_PRIOR => Press::Move(Key::PageUp),
        VK_NEXT => Press::Move(Key::PageDown),
        VK_RETURN if ctrl => Press::CtrlEnter,
        VK_RETURN if shift => Press::ShiftEnter,
        VK_RETURN => Press::Enter,
        VK_ESCAPE => Press::Escape,
        VK_F1 => Press::F1,
        VK_F2 => Press::F2,
        VK_F3 => Press::F3,
        // With text in the box, it deletes there.
        VK_DELETE if is_empty || ctrl => Press::Delete,
        VIRTUAL_KEY(0x50) if ctrl => Press::Pin,
        VIRTUAL_KEY(0x4E) if ctrl => Press::Note,
        VIRTUAL_KEY(digit @ 0x31..=0x39) if ctrl => Press::Digit(usize::from(digit - 0x30)),
        // Otherwise Windows makes a sound for it.
        VIRTUAL_KEY(0x09) => return true,
        _ => return false,
    };
    update(|app| app.hub.key_down(press, is_again, now()));
    true
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mouse = |make: fn(f32, f32) -> Event| {
        update(|app| {
            let at = |shift: u32| f32::from((lparam.0 >> shift) as u16 as i16) / app.scale;
            let event = make(at(0), at(16));
            match app.view.mouse(&event) {
                Some(press) => app.hub.press(press, now()),
                None => app.hub.mouse(event, now()),
            }
        });
    };
    match message {
        WM_PAINT => {
            // Validated first, so that painting can ask for another one.
            // SAFETY: a window of this thread.
            _ = unsafe { ValidateRect(Some(window), None) };
            if let Some(Err(error)) = with(App::paint) {
                fast_log::error("Paint", error.code().0);
            }
            return LRESULT(0);
        }
        WM_MAIL => update(App::read_mail),
        WM_TIMER if wparam.0 == TIMER => update(|app| app.hub.tick(now())),
        WM_TIMER if wparam.0 == SESSION_TIMER => update(App::watch_session),
        WM_HOTKEY => match SLOTS.into_iter().find(|slot| *slot as usize == wparam.0) {
            Some(Slot::Search) => toggle(Mode::Search),
            Some(Slot::Clipboard) => toggle(Mode::Clipboard),
            Some(Slot::Capture) => capture(),
            None => {}
        },
        WM_TRAY => match lparam.0 as u32 & 0xFFFF {
            WM_CONTEXTMENU => do_later(Later::Menu),
            // NIN_SELECT and NIN_KEYSELECT.
            0x400 | 0x401 => show(Mode::Search),
            _ => {}
        },
        WM_ACTIVATE if wparam.0 as u16 == 0 => {
            // Not now: hiding a window while Windows changes to another one confuses which one comes next.
            // SAFETY: a window of this thread.
            _ = unsafe { PostMessageW(Some(window), WM_LEFT, WPARAM(0), LPARAM(0)) };
        }
        WM_LEFT => {
            // The user may have come back in between.
            let is_gone = keys::window_in_front() != Window(window.0 as isize);
            if is_gone && with(|app| app.hub.is_open() && !app.is_asking) == Some(true) {
                update(|_| vec![Act::Close]);
            }
        }
        WM_COMMAND if (wparam.0 >> 16) as u32 == EN_CHANGE => update(|app| {
            let mut text = Zeroizing::new([0u16; 512]);
            // SAFETY: a window of this thread, and the length goes with the buffer.
            let length = unsafe { GetWindowTextW(app.edit, &mut text[..]) };
            let text = Zeroizing::new(String::from_utf16_lossy(&text[..length.max(0) as usize]));
            app.hub.typed(&text, now());
            if text.trim().is_empty() {
                app.tools.show_notes(None);
            }
            Vec::new()
        }),
        WM_CTLCOLOREDIT => {
            if let Some(brush) = with(|app| app.style.colors(HDC(wparam.0 as *mut _))) {
                return LRESULT(brush.0 as isize);
            }
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            // SAFETY: `track` outlives the call.
            _ = unsafe { TrackMouseEvent(&mut track) };
            mouse(Event::Move);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // SAFETY: a window of this thread.
            unsafe { SetCapture(window) };
            mouse(if message == WM_LBUTTONDBLCLK { Event::DoubleClick } else { Event::Down });
        }
        WM_LBUTTONUP => {
            mouse(Event::Up);
            // SAFETY: no pointers.
            _ = unsafe { ReleaseCapture() };
        }
        WM_MOUSELEAVE => mouse(|_, _| Event::Leave),
        WM_CAPTURECHANGED => mouse(|_, _| Event::CaptureLost),
        WM_MOUSEWHEEL => update(|app| {
            let notches = f32::from((wparam.0 >> 16) as u16 as i16) / 120.0;
            app.hub.mouse(Event::Wheel(notches), now())
        }),
        WM_SYSCOLORCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => update(|app| {
            app.restyle();
            app.place = RECT::default();
            Vec::new()
        }),
        WM_WTSSESSION_CHANGE if SESSION_LEFT.contains(&wparam.0) => {
            overlay::close();
            if with(|_| ()).is_some() {
                update(|app| app.hub.session_locked(lock_state(), now()));
            } else {
                // Busy just now, but this must not be forgotten.
                // SAFETY: only numbers are posted.
                _ = unsafe { PostMessageW(Some(window), message, wparam, lparam) };
            }
        }
        // Windows ends the program right after this.
        WM_ENDSESSION if wparam.0 != 0 => fast_log::end(),
        // The user closes it with Alt+F4; the program goes on beside the clock.
        WM_CLOSE => {
            update(|_| vec![Act::Close]);
            return LRESULT(0);
        }
        WM_DESTROY => {
            // SAFETY: no pointers.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ if message != 0 && message == explorer_is_back() => {
            with(|app| app.tray.show());
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones received.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// The number of the message that Explorer sends to all when it has started anew.
fn explorer_is_back() -> u32 {
    thread_local!(static NUMBER: u32 = {
        // SAFETY: a static text.
        unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
    });
    NUMBER.with(|number| *number)
}

/// Runs until the user ends it. `is_hidden` leaves the window closed at first.
fn run(is_hidden: bool, folder: PathBuf) -> Result<()> {
    // SAFETY: plain window setup; every string is static.
    let (window, edit) = unsafe {
        // For the dialogs, which need it on this thread.
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        make_windows()?
    };
    let (box_, letters) = mpsc::channel();
    let mail = Mail { box_, window: window.0 as isize };
    let loaded = read_settings(&folder);
    let (pin_file, pins) = read_pins(&folder.join("pins.dat"));
    let renderer = Renderer::new()?;
    let style = renderer.edit_style(&LIGHT, 1.0, Font::Title);
    let has_pins = pins.is_some();
    let app = App {
        window,
        edit,
        renderer,
        // SAFETY: no pointers.
        d2d: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?,
        target: None,
        losses: Losses::default(),
        slide: None,
        theme: LIGHT,
        scale: 1.0,
        style,
        hub: Hub::new(loaded.settings, pins, local_time(utc_now()), local_time),
        view: View::new((0.0, 0.0)),
        tray: Tray::new(window),
        tools: Tools::new(mail.clone()),
        mail: mail.clone(),
        letters,
        work: RECT::default(),
        place: RECT::default(),
        before: Target::default(),
        folder,
        may_save_settings: loaded.may_be_saved,
        first_use: loaded.first_use,
        pin_file,
        watcher: None,
        watch_round: 0,
        never: Arc::default(),
        taken: Vec::new(),
        later: Vec::new(),
        is_asking: false,
        session: SessionWatch::default(),
    };
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    // Without it the others cannot call this one, but everything else works.
    let server = Server::start(Program::FastHub, Arc::new(Door(Mutex::new(mail))));
    if let Err(error) = &server {
        fast_log::error("Listen", error.raw_os_error().unwrap_or_default());
    }
    update(|app| {
        app.restyle();
        app.take_hotkeys();
        let file = std::env::current_exe().unwrap_or_default();
        app.hub.set_autostart(is_autostart(&file));
        if loaded.are_lost {
            app.hub.settings_are_lost();
        }
        // Not made anew when it is not known whether the user wanted it.
        start_menu(app.mail.clone(), None, app.hub.settings().start_menu && !loaded.are_lost);
        app.follow_settings(false)
    });
    update(App::watch_session);
    let mut warnings = Vec::new();
    if loaded.are_lost {
        warnings.push("設定遺失或無法讀取，已暫停記錄。請到設定確認");
    }
    if with(|app| app.hub.settings().records && !app.hub.records()) == Some(true) {
        warnings.push("剪貼簿監看未啟動，請到設定重試");
    }
    if with(|app| !app.taken.contains(&Slot::Search)) == Some(true) {
        warnings.push("搜尋快速鍵被占用，請到設定換一組");
    }
    if !has_pins {
        warnings.push("釘選檔讀不出來，原檔已保留，請到設定處理");
    }
    if !warnings.is_empty() {
        say(&warnings.join("。"));
    }
    if !is_hidden {
        show(Mode::Search);
    }
    let mut message = MSG::default();
    // SAFETY: the message lives through the calls.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if !take_key(&message) {
                _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    drop(server);
    APP.with(|slot| slot.borrow_mut().take());
    Ok(())
}

/// Changes the entry in the start menu as the user `asked`, or only looks what is there. With `may_make`, the installed
/// program puts it there at its start. On a thread of its own, which is never waited for: the start menu may lie on a
/// server that does not answer.
fn start_menu(mail: Mail, asked: Option<bool>, may_make: bool) {
    std::thread::spawn(move || {
        // SAFETY: nothing is passed but the kind of the apartment.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let note = |error| fast_log::error("StartMenu", &error);
        let result = std::env::current_exe().and_then(|program| {
            let done = match asked {
                Some(is_on) => shortcut::set(&program, is_on),
                None if may_make && shortcut::is_installed(&program) => shortcut::add(&program),
                None => Ok(()),
            };
            // Looked at also after a failure, so that what is shown is what is there.
            _ = done.map_err(note);
            shortcut::find(&program)
        });
        let is_there = result.map(|found| found == shortcut::Found::Ours).map_err(note).ok();
        if com.is_ok() {
            // SAFETY: balances the call above, and every object made since is gone.
            unsafe { CoUninitialize() };
        }
        mail.tell(Letter::StartMenu { asked, is_there });
    });
}

fn read_pins(file: &Path) -> (Option<PinFile>, Option<Pins>) {
    match PinFile::open(file) {
        Ok((file, pins)) => (Some(file), Some(pins)),
        Err(error) => {
            fast_log::error("ReadPins", &error);
            (None, None)
        }
    }
}

/// # Safety
/// To be called once, on the thread that then takes the messages.
unsafe fn make_windows() -> Result<(HWND, HWND)> {
    // SAFETY: every string is static and the values outlive the calls.
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            style: CS_DBLCLKS | CS_DROPSHADOW,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("FastHub"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let (name, style) = (class.lpszClassName, WS_POPUP | WS_CLIPCHILDREN);
        let kind = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let window = CreateWindowExW(kind, name, w!("FastHub"), style, 0, 0, 10, 10, None, None, Some(module), None)?;
        let style = WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        let kind = Default::default();
        let edit = CreateWindowExW(kind, w!("EDIT"), None, style, 0, 0, 0, 0, Some(window), None, Some(module), None)?;
        // Only the text box takes text. Elsewhere, letters are commands.
        ImmAssociateContext(window, HIMC::default());
        SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(400)), None);
        // Only Windows 11 knows this.
        let round = DWMWCP_ROUND;
        let size = size_of_val(&round) as u32;
        _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size);
        Ok((window, edit))
    }
}

/// Tells why the program does not start.
fn refuse(words: &str) {
    // SAFETY: the text lives through the call.
    unsafe { MessageBoxW(None, &HSTRING::from(words), w!("FastHub"), MB_OK | MB_ICONINFORMATION) };
}

/// A second launch can race the first one. Only a missing pipe means we may try again.
fn ask_to_show(
    mut ask: impl FnMut() -> std::result::Result<Answer, Failed>,
    mut wait: impl FnMut(Duration),
) -> Option<&'static str> {
    for attempt in 1..=20 {
        match ask() {
            Ok(Answer { code: Code::TAKEN, .. }) => return None,
            Err(Failed::NotRunning) if attempt < 20 => wait(Duration::from_millis(100)),
            Ok(Answer { code: Code::NO_ANSWER, .. }) | Err(Failed::NoAnswer) => {
                return Some("FastHub 沒有回應。請先確認視窗是否已開啟。");
            }
            Ok(Answer { code: Code::BUSY, .. }) => return Some("FastHub 目前無法顯示視窗，請稍後再試。"),
            Ok(_) | Err(Failed::Invalid(_)) => return Some("FastHub 無法處理顯示視窗的要求。"),
            Err(Failed::NotAllowed(_)) => {
                return Some(
                    "無法確認連線權限或 FastHub 的程式位置。如果另一個資料夾的 FastHub 正在執行，請先從系統匣結束它。",
                );
            }
            Err(Failed::NotRunning | Failed::NotSent(_)) => break,
        }
    }
    Some("無法連線到正在執行的 FastHub，請稍後再試。")
}

#[test]
fn a_second_launch_waits_only_for_a_missing_pipe() {
    let mut waits = Vec::new();
    let mut starting = [Err(Failed::NotRunning), Ok(Code::TAKEN.into())].into_iter();
    assert_eq!(ask_to_show(|| starting.next().unwrap(), |d| waits.push(d)), None);
    assert_eq!(starting.len(), 0);
    assert_eq!(waits, [Duration::from_millis(100)]);

    waits.clear();
    let mut missing = (0..20).map(|_| Err(Failed::NotRunning));
    let notice = ask_to_show(|| missing.next().unwrap(), |d| waits.push(d)).unwrap();
    assert!(notice.contains("無法連線"));
    assert_eq!(missing.len(), 0);
    assert_eq!(waits, [Duration::from_millis(100); 19]);

    // No retry on a refusal, or when the window may already be on its way.
    for (response, reason) in [
        (Err(Failed::NoAnswer), "沒有回應"),
        (Ok(Code::NO_ANSWER.into()), "沒有回應"),
        (Ok(Code::BUSY.into()), "稍後再試"),
        (Ok(Code::ACTION.into()), "無法處理"),
        (Ok(Code(42).into()), "無法處理"),
        (Err(Failed::Invalid(Code::MALFORMED)), "無法處理"),
        (Err(Failed::NotAllowed("details".into())), "連線權限"),
        (Err(Failed::NotSent(std::io::Error::other("details"))), "無法連線"),
    ] {
        let mut once = Some(response);
        let notice = ask_to_show(|| once.take().expect("must not resend"), |_| panic!("must not wait")).unwrap();
        assert!(notice.contains(reason));
        assert!(!notice.contains("details"));
        assert!(once.is_none());
    }
}

/// Asks the FastHub that runs already to show its window.
fn show_the_other() {
    let Ok(file) = std::env::current_exe() else {
        refuse("無法確認 FastHub 的程式位置。");
        return;
    };
    let request = Request { id: "hub-start".into(), action: Action::Show {} };
    let ask = || fast_protocol::ask(Program::FastHub, &file, &request);
    if let Some(words) = ask_to_show(ask, std::thread::sleep) {
        refuse(words);
    }
}

/// The whole program. Returns its exit code.
pub fn main() -> i32 {
    let argument = std::env::args().nth(1);
    let requested = match argument.as_deref() {
        // Call it first, before anything has used standard input or output. Nothing may print until the reply is sent.
        Some("--request") => match fast_protocol::from_input(Program::FastHub, |action| OFFERED.contains(&action)) {
            fast_protocol::Incoming::Done(code) => return code,
            // With more rights than the caller, nothing is taken over: this run ends here.
            fast_protocol::Incoming::Mine(_, reply) if are_we_elevated() => {
                reply.send(&Code::BUSY.into());
                return 0;
            }
            fast_protocol::Incoming::Mine(_, reply) => Some(reply),
        },
        Some("--capabilities") => {
            use std::io::Write;
            let text = fast_protocol::capabilities(Program::FastHub, env!("FAST_VERSION"), &OFFERED);
            return i32::from(std::io::stdout().write_all(text.as_bytes()).is_err());
        }
        Some("--background") | None => None,
        // Nothing else is known, and nothing is opened by its name.
        Some(_) => return 2,
    };
    let is_hidden = argument.as_deref() == Some("--background");
    if are_we_elevated() {
        refuse("FastHub 不需要系統管理員權限，請用一般方式開啟。");
        return 1;
    }
    if !is_first() {
        if let Some(reply) = requested {
            reply.send(&Code::BUSY.into());
            return 0;
        }
        if !is_hidden {
            show_the_other();
        }
        return 0;
    }
    let profile = folder().and_then(|path| crate::store::lock_profile(&path).ok().map(|guard| (path, guard)));
    let Some((folder, _guard)) = profile else {
        if let Some(reply) = requested {
            reply.send(&Code::BUSY.into());
            return 0;
        }
        if !is_hidden {
            refuse("無法獨占 FastHub 的資料夾。請確認其他登入工作階段已結束 FastHub，且資料夾可以寫入。");
        }
        return 1;
    };
    if let Some(reply) = requested {
        reply.send(&Code::TAKEN.into());
    }
    fast_log::start(&folder, env!("FAST_VERSION"));
    fast_log::catch_crashes();
    let result = run(is_hidden, folder);
    if let Err(error) = &result {
        fast_log::error("Run", error.code().0);
        refuse("FastHub 無法開啟視窗。請重新登入 Windows 後再試一次。");
    }
    fast_log::end();
    i32::from(result.is_err())
}
