//! The window. What it shows and what may be done is decided by `fastsetup_core::panel`; here that is drawn with the
//! controls of Windows, so that keyboard, screen readers and high contrast work, and the [`Act`]s are carried out.
//!
//! Sending a message to a control can bring one back at once. So the app is only borrowed to change it, never while
//! Windows is called, and drawing reads what was shown last (`SHOWN`, `STYLE`).
use std::{
    cell::{Cell, RefCell},
    io,
    os::windows::{ffi::OsStringExt, io::OwnedHandle},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use fastsetup_core::{
    panel::{Act, Button, Ended, Face, Line, Panel, Stage, Tone},
    Installed, Look, Place, Product,
};
use windows::{
    core::{w, BOOL, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_CANCELLED, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE},
            Gdi::{
                GetMonitorInfoW, InvalidateRect, MonitorFromPoint, RedrawWindow, ScreenToClient, SetBkColor,
                SetTextColor, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
            },
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            LibraryLoader::GetModuleHandleW,
            Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
            SystemServices::{SS_LEFT, SS_NOPREFIX, SS_PATHELLIPSIS},
            Variant::{VARIANT, VT_I4},
        },
        UI::{
            Accessibility::{
                CAccPropServices, IAccPropServices, LiveSetting_Property_GUID, NotifyWinEvent, Polite,
                HCF_HIGHCONTRASTON, HIGHCONTRASTW,
            },
            Controls::*,
            HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
            Input::KeyboardAndMouse::{
                EnableWindow, GetFocus, IsWindowEnabled, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
                VK_ESCAPE, VK_F5, VK_RETURN, VK_SPACE,
            },
            Shell::{
                FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM,
                FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::*,
        },
    },
};

use crate::{
    draw::{color, ButtonLook, Colors, RowLook, Style, DARK_CONTROLS, ROW},
    user, win,
};

/// The name of the window class, by which a second start finds the first.
const CLASS: PCWSTR = w!("FastSetup");
/// A worker has put a letter in the box.
const WM_MAIL: u32 = WM_APP + 1;
/// Something other than mouse and keyboard, such as a screen reader, wants to change a check box.
const WM_ROW_TOGGLE: u32 = WM_APP + 2;
/// How long closing waits for the copies to be taken away.
const STOPPING: Duration = Duration::from_secs(3);
const MAY_NOT_CLOSE: &str = "正在安裝，完成前不能關閉。";
/// Shown by Windows when the user signs out or shuts down while the raised part works.
const BUSY: PCWSTR = w!("正在安裝或移除，請稍候。");
/// Held by the one window of a session.
const ONLY_WINDOW: &str = r"Local\FastSetup.Window";
/// How long a second start waits for the window of the first to appear, or for the first to end: longer than
/// closing takes.
const APPEARING: Duration = STOPPING.saturating_add(Duration::from_secs(2));

/// The buttons, in the order in which Tab goes through them. The list comes after the first two.
const BUTTONS: [Button; 6] =
    [Button::Folder, Button::Again, Button::Remove, Button::Cancel, Button::Close, Button::Main];
const FIRST_ID: u16 = 101;
const LIST_ID: u16 = 100;

/// The size of the client area in DIPs, at first and at least.
const SIZE_AT_FIRST: (f32, f32) = (720.0, 600.0);
const SIZE_AT_LEAST: (f32, f32) = (560.0, 440.0);

#[derive(Clone, Copy)]
struct Ui {
    window: HWND,
    head: HWND,
    path: HWND,
    list: HWND,
    status: HWND,
    progress: HWND,
    buttons: [HWND; 6],
}

impl Ui {
    fn button(&self, button: Button) -> HWND {
        self.buttons[index_of(button)]
    }
}

fn index_of(button: Button) -> usize {
    BUTTONS.iter().position(|&other| other == button).unwrap_or_default()
}

/// What the controls show now.
struct Shown {
    lines: Vec<Line>,
    selected: Option<usize>,
    faces: [Face; 6],
    stage: Stage,
    folder: Option<String>,
    status: String,
    tone: Tone,
}

enum Letter {
    Looked {
        round: u64,
        look: Look,
        running: Vec<Product>,
    },
    Blocked(Vec<Product>),
    Copying(Product, usize, usize),
    /// Whether the window was in front.
    Raising(bool),
    Ended(Ended),
}

/// Lets a worker tell the window something.
#[derive(Clone)]
struct Mail {
    box_: Sender<Letter>,
    window: isize,
}

impl Mail {
    fn tell(&self, letter: Letter) {
        if self.box_.send(letter).is_ok() {
            // SAFETY: only numbers are posted. A window that is gone gives an error.
            _ = unsafe { PostMessageW(Some(handle(self.window)), WM_MAIL, WPARAM(0), LPARAM(0)) };
        }
    }
}

fn handle(number: isize) -> HWND {
    HWND(number as *mut core::ffi::c_void)
}

struct App {
    panel: Panel,
    look: Option<Arc<Look>>,
    folder: Option<PathBuf>,
    /// The number of the latest look; what an earlier one found is dropped.
    round: u64,
    /// Of the installation that is under way.
    stop: Arc<AtomicBool>,
    /// It was stopped from here, in time.
    is_cancelled: bool,
    was_front: bool,
    mail: Mail,
    letters: Receiver<Letter>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static UI: Cell<Option<Ui>> = const { Cell::new(None) };
    static STYLE: RefCell<Option<Style>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    /// The controls are being set from the panel, so what they tell is not news.
    static IS_SETTING: Cell<bool> = const { Cell::new(false) };
    /// The button and the row under the pointer.
    static HOT: Cell<(isize, i32)> = const { Cell::new((0, -1)) };
    /// What had the keyboard when another window came in front.
    static LAST_FOCUS: Cell<isize> = const { Cell::new(0) };
    /// The window procedures of the list and of the buttons as Windows made them.
    static PROCEDURES: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
}

fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

fn ui() -> Option<Ui> {
    UI.get()
}

/// Runs `f` with the fonts and colors, once they are there.
fn style<T>(f: impl FnOnce(&Style) -> T) -> Option<T> {
    STYLE.with(|style| style.try_borrow().ok()?.as_ref().map(f))
}

fn shown<T>(f: impl FnOnce(&Shown) -> T) -> Option<T> {
    SHOWN.with(|shown| shown.try_borrow().ok()?.as_ref().map(f))
}

fn note(error: &windows::core::Error) {
    fast_log::error("Window", error.code().0);
}

/// Sends a message to a control. Pointers in `lparam` must live through the call.
fn send(window: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: the caller sees to the pointers; a window that is gone takes nothing.
    unsafe { SendMessageW(window, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

// What the panel says, carried out.

/// Changes something, shows it, and carries out what follows from it.
fn update(f: impl FnOnce(&mut App) -> Vec<Act>) {
    let Some(acts) = with(f) else { return };
    render();
    acts.into_iter().for_each(perform);
}

fn press(button: Button) {
    update(|app| app.panel.press(button));
}

fn perform(act: Act) {
    let Some(ui) = ui() else { return };
    match act {
        Act::Look => {
            with(start_look);
        }
        Act::ChooseFolder => choose_folder(ui.window),
        Act::Install(products) => {
            with(|app| start_install(app, products));
        }
        Act::Remove(product) => {
            with(|app| start_remove(app, product));
        }
        Act::StopCopying => {
            with(stop_copying);
        }
        Act::Open(product) => open(product),
        Act::Close => close(),
    }
}

/// A thread for one job. A panic there ends the program, as everywhere.
fn work(job: impl FnOnce() + Send + 'static) {
    thread::spawn(move || {
        // SAFETY: nothing is passed but the kind of the apartment. Asking for consent needs it.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // Every COM object of the job is gone again when it returns.
        job();
        if com.is_ok() {
            // SAFETY: balances the call above.
            unsafe { CoUninitialize() };
        }
    });
}

fn running(products: &[Product]) -> Vec<Product> {
    let found = win::programs_folder().and_then(|folder| win::running(&Place::new(folder), products));
    found.unwrap_or_else(|error| {
        // Only for showing: the raised part looks for itself.
        fast_log::error("Window", &error);
        Vec::new()
    })
}

fn start_look(app: &mut App) {
    app.round += 1;
    let (round, folder, mail) = (app.round, app.folder.clone(), app.mail.clone());
    work(move || {
        let look = user::look(folder.as_deref()).unwrap_or_else(|user::Noted(error)| Look {
            offers: Vec::new(),
            unusable: Vec::new(),
            trouble: Some(error),
        });
        user::note_troubles(&look, true);
        let installed = look.offers.iter().filter(|offer| offer.installed != Some(Installed::No));
        let running = running(&installed.map(|offer| offer.product).collect::<Vec<_>>());
        mail.tell(Letter::Looked { round, look, running });
    });
}

fn ended(result: user::Result<user::Ended>) -> Ended {
    match result {
        Ok(ended) => Ended { is_done: ended.is_done(), text: ended.text },
        Err(user::Noted(error)) if error.kind() == io::ErrorKind::Other => {
            Ended { is_done: false, text: error.to_string() }
        }
        Err(user::Noted(error)) => Ended { is_done: false, text: format!("沒有完成：{error}") },
    }
}

fn start_install(app: &mut App, products: Vec<Product>) {
    // New for each installation, so that nothing from before stops it.
    app.stop = Arc::default();
    app.is_cancelled = false;
    let (look, stop, mail) = (app.look.clone(), app.stop.clone(), app.mail.clone());
    let folder = app.folder.clone();
    work(move || {
        let in_use = running(&products);
        if !in_use.is_empty() {
            return mail.tell(Letter::Blocked(in_use));
        }
        // There is none only when nothing was ever offered, and then nothing can be chosen. Said all the same, so
        // that the window never waits for an end that does not come.
        let Some(look) = look else {
            let text = "請先重新整理，再試一次。".to_owned();
            return mail.tell(Letter::Ended(Ended { is_done: false, text }));
        };
        let tell = |progress| match progress {
            user::Progress::Copying(product, number, count) => mail.tell(Letter::Copying(product, number, count)),
            user::Progress::Raising => mail.tell(Letter::Raising(is_in_front(mail.window))),
        };
        let result = user::install(&look, &products, mail.window, &tell, &stop);
        // Also when it was never chosen, so that `updates` looks where the programs came from.
        if let (true, Some(folder)) = (result.as_ref().is_ok_and(user::Ended::is_done), folder) {
            remember(&folder);
        }
        mail.tell(Letter::Ended(ended(result)));
    });
}

fn start_remove(app: &mut App, product: Product) {
    let mail = app.mail.clone();
    work(move || {
        let in_use = running(&[product]);
        if !in_use.is_empty() {
            return mail.tell(Letter::Blocked(in_use));
        }
        mail.tell(Letter::Raising(is_in_front(mail.window)));
        let result = user::remove(&[product], mail.window);
        mail.tell(Letter::Ended(ended(result)));
    });
}

fn is_in_front(window: isize) -> bool {
    // SAFETY: no pointers.
    unsafe { GetForegroundWindow() == handle(window) }
}

/// Whether the copying is stopped. Too late once the worker has gone on to raise.
fn stop_copying(app: &mut App) -> bool {
    app.is_cancelled = app.is_cancelled || !app.stop.swap(true, Ordering::SeqCst);
    app.is_cancelled
}

/// Whether the work is with the raised part, also when the worker has only just set `stop` to hand it over and the
/// panel has not heard of it yet.
fn is_with_the_raised_part() -> bool {
    let is_handing_over =
        |app: &mut App| app.panel.stage() == Stage::Copying && !app.is_cancelled && app.stop.load(Ordering::SeqCst);
    shown(|shown| shown.stage) == Some(Stage::Raised) || with(is_handing_over) == Some(true)
}

/// Whether to agree when Windows asks if the user may sign out. Copying is cancelled first, as by the button: another
/// program may hold the sign-out up, and the copying must not finish meanwhile and go on to be raised. The one swap of
/// `stop` decides which of the two came first.
fn agrees_to_end_the_session() -> bool {
    if with(|app| app.panel.stage()) == Some(Stage::Copying) {
        press(Button::Cancel);
    }
    !is_with_the_raised_part()
}

/// Stops the copying and waits a while for the worker to delete what it handed over.
fn wait_for_the_end(app: &mut App) {
    let until = Instant::now() + STOPPING;
    loop {
        match app.letters.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Letter::Ended(_) | Letter::Blocked(_)) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => return,
            Ok(_) => {}
        }
    }
}

fn close() {
    let Some(ui) = ui() else { return };
    let Some((may_close, stage)) = with(|app| (app.panel.may_close(), app.panel.stage())) else { return };
    if !may_close || (stage == Stage::Copying && with(stop_copying) != Some(true)) {
        return say(MAY_NOT_CLOSE);
    }
    // SAFETY: a window of this thread.
    unsafe {
        if stage == Stage::Copying {
            _ = ShowWindow(ui.window, SW_HIDE);
            with(wait_for_the_end);
        }
        if let Err(error) = DestroyWindow(ui.window) {
            note(&error);
        }
    }
}

/// Starts the installed program, only at its fixed place, and ends.
fn open(product: Product) {
    let started = win::programs_folder().and_then(|folder| {
        let folder = Place::new(folder).program(product);
        Command::new(folder.join(format!("{product}.exe"))).current_dir(&folder).spawn()
    });
    match started {
        Ok(_) => close(),
        Err(error) => {
            fast_log::error("Window", &error);
            let text = format!("無法開啟 {product}。");
            update(|app| app.panel.ended(Ended { is_done: false, text }));
        }
    }
}

fn remember(folder: &Path) {
    if let Some(own) = user::own_folder() {
        // Noted by itself; the folder is used all the same.
        _ = user::remember(&own, folder);
    }
}

fn choose_folder(owner: HWND) {
    let Some(current) = with(|app| app.folder.clone()) else { return };
    // To start the dialog in a folder of a computer that does not answer would freeze it, and the window with it. A
    // computer that answered a while ago may not do so now, so none is started in.
    let current = current.filter(|folder| !win::is_on_network(folder));
    // SAFETY: the texts live through the calls, and the one that Windows gives is freed once it was copied.
    let chosen = unsafe {
        (|| -> windows::core::Result<PathBuf> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            dialog.SetTitle(w!("選擇放安裝檔的資料夾"))?;
            if let Some(current) = &current {
                let item: windows::core::Result<IShellItem> =
                    SHCreateItemFromParsingName(&HSTRING::from(current.as_os_str()), None);
                // Without it the dialog starts where it likes.
                if let Ok(item) = item {
                    _ = dialog.SetFolder(&item);
                }
            }
            dialog.Show(Some(owner))?;
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let chosen = std::ffi::OsString::from_wide(path.as_wide()).into();
            CoTaskMemFree(Some(path.0.cast()));
            Ok(chosen)
        })()
    };
    match chosen {
        Ok(folder) => update(|app| {
            if !app.panel.set_folder(Some(folder.display().to_string())) {
                return Vec::new();
            }
            remember(&folder);
            app.folder = Some(folder);
            vec![Act::Look]
        }),
        // The user changed their mind.
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => {}
        Err(error) => note(&error),
    }
}

fn read_mail() {
    loop {
        let Some(Some(letter)) = with(|app| app.letters.try_recv().ok()) else { return };
        let mut is_to_front = false;
        update(|app| match letter {
            Letter::Looked { round, look, running } => {
                if round == app.round {
                    app.panel.looked(&look, &running);
                    app.look = Some(Arc::new(look));
                }
                Vec::new()
            }
            Letter::Blocked(running) => {
                app.panel.blocked(running);
                Vec::new()
            }
            Letter::Copying(product, number, count) => {
                app.panel.copying(product, number, count);
                Vec::new()
            }
            Letter::Raising(was_front) => {
                app.was_front = was_front;
                app.panel.raising();
                Vec::new()
            }
            Letter::Ended(ended) => {
                is_to_front = std::mem::take(&mut app.was_front);
                app.panel.ended(ended)
            }
        });
        if let Some(ui) = ui().filter(|_| is_to_front) {
            // SAFETY: a window of this thread.
            _ = unsafe { SetForegroundWindow(ui.window) };
        }
    }
}

// What the panel says, shown.

fn render() {
    let Some(now) = with(|app| {
        let (status, tone) = app.panel.status();
        Shown {
            lines: app.panel.lines().to_vec(),
            selected: app.panel.selected(),
            faces: BUTTONS.map(|button| app.panel.face(button)),
            stage: app.panel.stage(),
            folder: app.panel.folder().map(str::to_owned),
            status: status.to_owned(),
            tone,
        }
    }) else {
        return;
    };
    let Some(ui) = ui() else { return };
    // Asked first: Windows takes the focus from a button that is disabled.
    // SAFETY: no conditions.
    let focused = unsafe { GetFocus() };
    let Some(before) = SHOWN.with(|shown| Some(shown.try_borrow_mut().ok()?.replace(now))) else { return };
    let was_setting = IS_SETTING.replace(true);
    shown(|now| apply(&ui, before.as_ref(), now));
    layout(&ui);
    keep_the_keyboard(&ui, focused, before.map(|before| before.stage));
    IS_SETTING.set(was_setting);
    redraw(ui.window);
}

/// Draws the window and every control anew: rows and texts are placed by the width that they have.
fn redraw(window: HWND) {
    // SAFETY: a window of this thread.
    _ = unsafe { RedrawWindow(Some(window), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN) };
}

fn set_text(window: HWND, text: &str) {
    // SAFETY: a window of this thread; the text lives through the call.
    if let Err(error) = unsafe { SetWindowTextW(window, &HSTRING::from(text)) } {
        note(&error);
    }
}

fn apply(ui: &Ui, before: Option<&Shown>, now: &Shown) {
    if before.is_none_or(|before| before.folder != now.folder) {
        set_text(ui.path, now.folder.as_deref().unwrap_or("尚未選擇資料夾"));
    }
    for (at, face) in now.faces.iter().enumerate() {
        let button = ui.buttons[at];
        if before.is_none_or(|before| before.faces[at] != *face) {
            set_text(button, &face.words);
            // SAFETY: windows of this thread.
            unsafe {
                _ = ShowWindow(button, if face.is_shown { SW_SHOWNA } else { SW_HIDE });
                _ = EnableWindow(button, face.is_enabled && face.is_shown);
                _ = InvalidateRect(Some(button), None, false);
            }
        }
    }
    fill_list(ui.list, before.map_or(&[][..], |before| &before.lines), now);
    if before.is_none_or(|before| before.status != now.status) {
        set_status(ui, &now.status);
    }
    let is_busy = matches!(now.stage, Stage::Copying | Stage::Raised);
    let was_busy = before.is_some_and(|before| matches!(before.stage, Stage::Copying | Stage::Raised));
    if is_busy != was_busy {
        send(ui.progress, PBM_SETMARQUEE, usize::from(is_busy), 30);
        // SAFETY: a window of this thread.
        _ = unsafe { ShowWindow(ui.progress, if is_busy { SW_SHOWNA } else { SW_HIDE }) };
    }
    let is_raised = now.stage == Stage::Raised;
    if is_raised != before.is_some_and(|before| before.stage == Stage::Raised) {
        // SAFETY: a window of this thread, and a static text.
        let asked = unsafe {
            if is_raised {
                ShutdownBlockReasonCreate(ui.window, BUSY)
            } else {
                ShutdownBlockReasonDestroy(ui.window)
            }
        };
        if let Err(error) = asked {
            note(&error);
        }
    }
}

/// Sets the sentence and tells screen readers that it changed.
fn set_status(ui: &Ui, text: &str) {
    set_text(ui.status, &text.replace('\n', "\r\n"));
    for event in [EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_LIVEREGIONCHANGED] {
        // SAFETY: a window of this thread.
        unsafe { NotifyWinEvent(event, ui.status, OBJID_CLIENT.0, CHILDID_SELF as i32) };
    }
}

fn accessibility() -> windows::core::Result<IAccPropServices> {
    // SAFETY: no conditions; COM is ready on the thread of the window.
    unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER) }
}

/// Makes the sentence a live region, which screen readers read out when it changes, without the keyboard going there.
fn announce_changes(status: HWND) {
    let mut polite = VARIANT::default();
    // SAFETY: an empty value becomes a number, which owns nothing.
    unsafe {
        let value = &mut *polite.Anonymous.Anonymous;
        value.vt = VT_I4;
        value.Anonymous.lVal = Polite.0;
    }
    let (object, child) = (OBJID_CLIENT.0 as u32, CHILDID_SELF);
    let set = accessibility().and_then(|services| {
        // SAFETY: a window of this thread; the value lives through the call.
        unsafe { services.SetHwndProp(status, object, child, LiveSetting_Property_GUID, &polite) }
    });
    // Without it the window works as well.
    if let Err(error) = set {
        note(&error);
    }
}

/// Takes back what `announce_changes` said about the control, before it is gone.
fn forget_changes(status: HWND) {
    let cleared = accessibility().and_then(|services| {
        let (object, child) = (OBJID_CLIENT.0 as u32, CHILDID_SELF);
        // SAFETY: a window of this thread.
        unsafe { services.ClearHwndProps(status, object, child, &[LiveSetting_Property_GUID]) }
    });
    if let Err(error) = cleared {
        note(&error);
    }
}

/// A sentence of the window itself, until the panel says something new.
fn say(words: &str) {
    let Some(ui) = ui() else { return };
    SHOWN.with(|shown| {
        if let Some(shown) = shown.try_borrow_mut().ok().as_mut().and_then(|shown| shown.as_mut()) {
            (shown.status, shown.tone) = (words.to_owned(), Tone::Warning);
        }
    });
    set_status(&ui, words);
    layout(&ui);
    redraw(ui.window);
}

/// The keyboard never stays on a button that cannot be used. When a removal is asked about, it goes to the way out,
/// so that pressing Enter twice removes nothing.
fn keep_the_keyboard(ui: &Ui, focused: HWND, before: Option<Stage>) {
    let Some(stage) = shown(|shown| shown.stage) else { return };
    let is_new_question = matches!(stage, Stage::AskingToRemove(_)) && before != Some(stage);
    // Another window has the keyboard, and keeps it.
    if focused.is_invalid() {
        return;
    }
    // SAFETY: windows of this thread.
    unsafe {
        let is_lost = ui.buttons.contains(&focused)
            && (!IsWindowEnabled(focused).as_bool() || !IsWindowVisible(focused).as_bool());
        let to = if is_new_question { ui.button(Button::Cancel) } else { ui.list };
        if is_new_question || is_lost {
            _ = SetFocus(Some(to));
        }
    }
}

fn item_state(list: HWND, at: usize, mask: LIST_VIEW_ITEM_STATE_FLAGS) -> u32 {
    send(list, LVM_GETITEMSTATE, at, mask.0 as isize) as u32
}

fn set_item_state(list: HWND, at: usize, state: u32, mask: LIST_VIEW_ITEM_STATE_FLAGS) {
    if item_state(list, at, mask) == state {
        return;
    }
    let item = LVITEMW { state: LIST_VIEW_ITEM_STATE_FLAGS(state), stateMask: mask, ..Default::default() };
    send(list, LVM_SETITEMSTATE, at, &raw const item as isize);
}

/// The texts are in three columns, so that a screen reader reads them all, though the rows are drawn by hand.
fn set_item(list: HWND, message: u32, at: usize, column: i32, text: &str) {
    let mut words: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let item = LVITEMW {
        mask: LVIF_TEXT,
        iItem: at as i32,
        iSubItem: column,
        pszText: PWSTR(words.as_mut_ptr()),
        ..Default::default()
    };
    let wparam = if message == LVM_SETITEMTEXTW { at } else { 0 };
    send(list, message, wparam, &raw const item as isize);
}

fn fill_list(list: HWND, before: &[Line], now: &Shown) {
    let is_same = before.len() == now.lines.len()
        && before.iter().zip(&now.lines).all(|(before, line)| before.product == line.product);
    if !is_same {
        send(list, LVM_DELETEALLITEMS, 0, 0);
    }
    for (at, line) in now.lines.iter().enumerate() {
        if !is_same {
            set_item(list, LVM_INSERTITEMW, at, 0, line.product.name());
            set_item(list, LVM_SETITEMTEXTW, at, 1, line.about);
        }
        if !is_same || before[at].state != line.state {
            set_item(list, LVM_SETITEMTEXTW, at, 2, &line.state);
        }
        // 0: no box. 1: empty. 2: ticked.
        let image = if line.can_choose { 1 + u32::from(line.is_chosen) } else { 0 };
        set_item_state(list, at, image << 12, LVIS_STATEIMAGEMASK);
    }
    match now.selected {
        Some(at) => {
            let both = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0);
            set_item_state(list, at, both.0, both);
        }
        // Where Space and the arrows begin.
        None if !is_same && !now.lines.is_empty() => set_item_state(list, 0, LVIS_FOCUSED.0, LVIS_FOCUSED),
        None => {}
    }
}

fn client(window: HWND) -> RECT {
    let mut area = RECT::default();
    // SAFETY: `area` outlives the call.
    _ = unsafe { GetClientRect(window, &mut area) };
    area
}

fn place(window: HWND, x: i32, y: i32, width: i32, height: i32) {
    // SAFETY: a window of this thread.
    if let Err(error) =
        unsafe { SetWindowPos(window, None, x, y, width.max(0), height.max(0), SWP_NOZORDER | SWP_NOACTIVATE) }
    {
        note(&error);
    }
}

/// Puts every control where it belongs.
fn layout(ui: &Ui) {
    let area = client(ui.window);
    let (width, height) = (area.right, area.bottom);
    let Some((words, shown_buttons, status)) = shown(|shown| {
        let words = shown.faces.each_ref().map(|face| face.words.clone());
        (words, shown.faces.each_ref().map(|face| face.is_shown), shown.status.clone())
    }) else {
        return;
    };
    let Some(m) = style(|style| Metrics::of(style, &words, &status, width - 2 * style.pixels(20.0))) else { return };
    let (edge, control) = (m.pixels(20.0), m.pixels(fast_look::CONTROL));
    let right = width - edge;

    place(ui.head, edge, m.pixels(10.0), right - edge, m.pixels(30.0));
    let row = m.pixels(44.0);
    let again = right - m.widths[index_of(Button::Again)];
    place(ui.button(Button::Again), again, row, right - again, control);
    let folder = again - m.pixels(8.0) - m.widths[index_of(Button::Folder)];
    place(ui.button(Button::Folder), folder, row, again - m.pixels(8.0) - folder, control);
    place(ui.path, edge, row + (control - m.line) / 2, folder - m.pixels(12.0) - edge, m.line);

    let buttons = height - m.pixels(16.0) - control;
    place(ui.progress, edge, buttons - m.pixels(9.0), right - edge, m.pixels(4.0));
    let remove = m.widths[index_of(Button::Remove)];
    place(ui.button(Button::Remove), edge, buttons, remove, control);
    let mut end = right;
    for button in [Button::Main, Button::Close, Button::Cancel] {
        if shown_buttons[index_of(button)] {
            let wide = m.widths[index_of(button)];
            place(ui.button(button), end - wide, buttons, wide, control);
            end -= wide + m.pixels(8.0);
        }
    }

    // At the first size the eight tools fit into the list without scrolling.
    let list = m.pixels(84.0);
    let status_end = buttons - m.pixels(14.0);
    // Three lines, more for a long report, but the list keeps room for two rows.
    let room = status_end - list - m.pixels(8.0 + 2.0 * ROW);
    let status_height = m.status.max(3 * m.line).min(room.max(2 * m.line));
    place(ui.status, edge, status_end - status_height, right - edge, status_height);
    // Inside the frame that the window draws around it.
    let list_height = status_end - status_height - m.pixels(8.0) - list;
    place(ui.list, edge + 1, list + 1, right - edge - 2, list_height - 2);
    set_columns(ui.list);
}

struct Metrics {
    dpi: u32,
    widths: [i32; 6],
    /// The height of one line of text, and of the whole sentence of the status.
    line: i32,
    status: i32,
}

impl Metrics {
    fn of(style: &Style, words: &[String; 6], status: &str, width: i32) -> Self {
        let widths = std::array::from_fn(|at| {
            let least = if BUTTONS[at] == Button::Main { 120.0 } else { 88.0 };
            let SIZE { cx, .. } = style.measure(style.text, &words[at]);
            style.pixels(least).max(cx + style.pixels(28.0))
        });
        let line = style.measure(style.text, "安裝 Ag").cy;
        Self { dpi: style.dpi, widths, line, status: style.height_of(style.text, status, width) }
    }

    fn pixels(&self, dips: f32) -> i32 {
        (dips * self.dpi as f32 / 96.0).round() as i32
    }
}

/// The columns share the width, so that there is never a scroll bar at the bottom.
fn set_columns(list: HWND) {
    let width = client(list).right;
    let (name, about) = (width * 30 / 100, width * 35 / 100);
    for (column, wide) in [name, about, width - name - about].into_iter().enumerate() {
        if send(list, LVM_GETCOLUMNWIDTH, column, 0) != wide as isize {
            send(list, LVM_SETCOLUMNWIDTH, column, wide as isize);
        }
    }
}

// The window and its controls.

fn is_high_contrast() -> bool {
    let size = size_of::<HIGHCONTRASTW>() as u32;
    let mut about = HIGHCONTRASTW { cbSize: size, ..Default::default() };
    let at = Some((&raw mut about).cast());
    // SAFETY: the structure is as large as stated and outlives the call.
    let asked = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, size, at, Default::default()) };
    asked.is_ok() && about.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// Takes over the colors and the scaling.
fn restyle(ui: &Ui) {
    // SAFETY: a window of this thread.
    let dpi = unsafe { GetDpiForWindow(ui.window) }.max(96);
    let is_high = is_high_contrast();
    let is_dark = !is_high && win::is_dark();
    let colors = if is_high { Colors::high_contrast() } else { Colors::light_or_dark(is_dark) };
    let new = Style::new(dpi, colors);
    let fonts = [(ui.head, new.large), (ui.path, new.text), (ui.status, new.text), (ui.list, new.text)];
    // The old fonts go only after the controls have the new ones.
    let Some(_old) = STYLE.with(|style| Some(style.try_borrow_mut().ok()?.replace(new))) else { return };
    for (window, font) in fonts.into_iter() {
        send(window, WM_SETFONT, font.0 as usize, 0);
    }
    style(|style| ui.buttons.map(|button| send(button, WM_SETFONT, style.text.0 as usize, 0)));
    for message in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] {
        send(ui.list, message, 0, color(colors.pane).0 as isize);
    }
    send(ui.list, LVM_SETTEXTCOLOR, 0, color(colors.ink).0 as isize);
    send(ui.progress, PBM_SETBKCOLOR, 0, color(colors.line).0 as isize);
    send(ui.progress, PBM_SETBARCOLOR, 0, color(colors.accent).0 as isize);
    // SAFETY: windows of this thread; the values live through the calls.
    unsafe {
        let value = BOOL::from(is_dark);
        let size = size_of::<BOOL>() as u32;
        // Older versions of Windows do not know it.
        _ = DwmSetWindowAttribute(ui.window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const value).cast(), size);
        let theme = if is_dark { DARK_CONTROLS } else { w!("Explorer") };
        _ = SetWindowTheme(ui.list, theme, None);
        // A list only asks for the height of its rows when its size is said to have changed.
        let area = client(ui.list);
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        let changed = WINDOWPOS { hwnd: ui.list, cx: area.right, cy: area.bottom, flags, ..Default::default() };
        send(ui.list, WM_WINDOWPOSCHANGED, 0, &raw const changed as isize);
    }
    layout(ui);
    redraw(ui.window);
}

fn child(
    parent: HWND,
    class: PCWSTR,
    text: PCWSTR,
    style: u32,
    id: u16,
    module: HINSTANCE,
) -> windows::core::Result<HWND> {
    let style = WS_CHILD | WINDOW_STYLE(style);
    let menu = (id != 0).then(|| HMENU(usize::from(id) as *mut core::ffi::c_void));
    // SAFETY: the texts live through the call.
    unsafe {
        CreateWindowExW(Default::default(), class, text, style, 0, 0, 0, 0, Some(parent), menu, Some(module), None)
    }
}

/// Puts `procedure` before the one of the control, and returns that one.
fn subclass(window: HWND, procedure: WNDPROC) -> isize {
    let procedure = procedure.map_or(0, |procedure| procedure as usize as isize);
    // SAFETY: a window of this thread, and a window procedure.
    unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, procedure) }
}

/// Passes a message on to the procedure that the control had.
fn pass(before: isize, window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the number is what `subclass` got for this kind of control, and the arguments are the ones received.
    unsafe {
        let before: WNDPROC = std::mem::transmute::<isize, WNDPROC>(before);
        CallWindowProcW(before, window, message, wparam, lparam)
    }
}

fn redraw_row(list: HWND, row: i32) {
    if row >= 0 {
        send(list, LVM_REDRAWITEMS, row as usize, row as isize);
    }
}

fn track_leave(window: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    // SAFETY: `track` outlives the call.
    _ = unsafe { TrackMouseEvent(&mut track) };
}

fn row_at(list: HWND, lparam: LPARAM) -> i32 {
    let at = |shift: u32| i32::from((lparam.0 >> shift) as u16 as i16);
    let mut about = LVHITTESTINFO { pt: POINT { x: at(0), y: at(16) }, ..Default::default() };
    send(list, LVM_HITTEST, 0, &raw mut about as isize) as i32
}

fn select_row(row: usize) {
    update(|app| {
        app.panel.select(Some(row));
        Vec::new()
    });
}

/// The row is selected, and its box changes.
fn choose_row(row: usize) {
    select_row(row);
    update(|app| {
        app.panel.toggle(row);
        Vec::new()
    });
}

/// Whether a click is left of where the name of the row begins, that is, on its box.
fn is_on_box(list: HWND, row: usize, lparam: LPARAM) -> bool {
    // Its `left` says which part of the row is asked for: 0, all of it.
    let mut area = RECT::default();
    if send(list, LVM_GETITEMRECT, row, &raw mut area as isize) == 0 {
        return false;
    }
    let x = i32::from(lparam.0 as u16 as i16);
    style(|style| x < area.left + style.name_start()) == Some(true)
}

/// Mouse and Space go to the panel and not to the list, so that each reaches it once and the panel stays the truth.
unsafe extern "system" fn list_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let before = PROCEDURES.get().0;
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // SAFETY: a window of this thread.
            _ = unsafe { SetFocus(Some(window)) };
            if let Ok(row) = usize::try_from(row_at(window, lparam)) {
                // A click selects. The box changes by a click on it, or by a double click anywhere on the row.
                if message == WM_LBUTTONDBLCLK || is_on_box(window, row, lparam) {
                    choose_row(row);
                } else {
                    select_row(row);
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN if wparam.0 == usize::from(VK_SPACE.0) => {
            let is_again = lparam.0 & (1 << 30) != 0;
            let focused = send(window, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
            if let Some(row) = usize::try_from(focused).ok().filter(|_| !is_again) {
                choose_row(row);
            }
            return LRESULT(0);
        }
        WM_KEYUP if wparam.0 == usize::from(VK_SPACE.0) => return LRESULT(0),
        WM_CHAR if wparam.0 == usize::from(b' ') => return LRESULT(0),
        WM_MOUSEMOVE => {
            let (button, old) = HOT.get();
            let row = row_at(window, lparam);
            if row != old {
                HOT.set((button, row));
                redraw_row(window, old);
                redraw_row(window, row);
            }
            track_leave(window);
        }
        WM_MOUSELEAVE => {
            let (button, old) = HOT.get();
            HOT.set((button, -1));
            redraw_row(window, old);
        }
        WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE => {
            let result = pass(before, window, message, wparam, lparam);
            // SAFETY: a window of this thread.
            _ = unsafe { InvalidateRect(Some(window), None, false) };
            return result;
        }
        _ => {}
    }
    pass(before, window, message, wparam, lparam)
}

/// Only to know which button is under the pointer.
unsafe extern "system" fn button_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let (old, row) = HOT.get();
    let own = window.0 as isize;
    match message {
        WM_MOUSEMOVE if old != own => {
            HOT.set((own, row));
            track_leave(window);
            // SAFETY: a window of this thread.
            _ = unsafe { InvalidateRect(Some(window), None, false) };
        }
        WM_MOUSELEAVE if old == own => {
            HOT.set((0, row));
            // SAFETY: a window of this thread.
            _ = unsafe { InvalidateRect(Some(window), None, false) };
        }
        _ => {}
    }
    pass(PROCEDURES.get().1, window, message, wparam, lparam)
}

fn make_controls(window: HWND, module: HINSTANCE) -> windows::core::Result<Ui> {
    let classes = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES | ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES,
    };
    // SAFETY: the structure lives through the call.
    _ = unsafe { InitCommonControlsEx(&classes) };
    let text = WS_VISIBLE.0 | SS_LEFT.0 | SS_NOPREFIX.0;
    let head = child(window, w!("STATIC"), w!("安裝與更新"), text, 0, module)?;
    let path = child(window, w!("STATIC"), w!(""), text | SS_PATHELLIPSIS.0, 0, module)?;
    // Made in the order in which Tab goes through them.
    let button = |at: usize| -> windows::core::Result<HWND> {
        let style = WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32;
        child(window, w!("BUTTON"), w!(""), style, FIRST_ID + at as u16, module)
    };
    let (folder, again) = (button(0)?, button(1)?);
    let style = WS_VISIBLE.0
        | WS_TABSTOP.0
        | LVS_REPORT
        | LVS_NOCOLUMNHEADER
        | LVS_SINGLESEL
        | LVS_SHOWSELALWAYS
        | LVS_OWNERDRAWFIXED;
    // Its name is what a screen reader calls the list.
    let list = child(window, w!("SysListView32"), w!("工具"), style, LIST_ID, module)?;
    let extended = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, extended as isize);
    for (at, title) in [w!("工具"), w!("說明"), w!("狀態")].into_iter().enumerate() {
        let column = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            cx: 10,
            pszText: PWSTR(title.0 as *mut u16),
            ..Default::default()
        };
        send(list, LVM_INSERTCOLUMNW, at, &raw const column as isize);
    }
    let rest = [button(2)?, button(3)?, button(4)?, button(5)?];
    let status = child(window, w!("STATIC"), w!(""), text, 0, module)?;
    let progress = child(window, w!("msctls_progress32"), w!(""), PBS_MARQUEE, 0, module)?;
    // The plain kind, which takes the colors it is given.
    // SAFETY: a window of this thread.
    _ = unsafe { SetWindowTheme(progress, w!(""), w!("")) };
    let buttons = [folder, again, rest[0], rest[1], rest[2], rest[3]];
    let of_list = subclass(list, Some(list_procedure));
    let of_button = buttons.map(|button| subclass(button, Some(button_procedure)))[0];
    PROCEDURES.set((of_list, of_button));
    Ok(Ui { window, head, path, list, status, progress, buttons })
}

fn draw_item(item: &DRAWITEMSTRUCT) {
    let Some(ui) = ui() else { return };
    let state = |flag: ODS_FLAGS| item.itemState.0 & flag.0 != 0;
    if item.CtlType == ODT_BUTTON {
        let Some(at) = ui.buttons.iter().position(|&button| button == item.hwndItem) else { return };
        let look = ButtonLook {
            is_main: BUTTONS[at] == Button::Main,
            is_hot: HOT.get().0 == item.hwndItem.0 as isize,
            is_pressed: state(ODS_SELECTED),
            has_focus: state(ODS_FOCUS) && !state(ODS_NOFOCUSRECT),
        };
        shown(|shown| style(|style| style.button(item.hDC, &item.rcItem, &shown.faces[at], &look)));
    } else if item.CtlType == ODT_LISTVIEW {
        let at = item.itemID as usize;
        // SAFETY: no conditions.
        let is_in_list = unsafe { GetFocus() } == ui.list;
        let is_hidden = send(ui.list, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS != 0;
        let is_focused = item_state(ui.list, at, LVIS_FOCUSED) != 0;
        shown(|shown| {
            let look = RowLook {
                is_selected: shown.selected == Some(at),
                is_hot: HOT.get().1 == at as i32,
                has_focus: is_in_list && is_focused && !is_hidden,
            };
            let line = shown.lines.get(at)?;
            style(|style| style.row(item.hDC, &item.rcItem, line, &look))
        });
    }
}

/// The theme of Windows draws lines between the columns, also where there is no row, so that part is painted over.
/// The list gathers its picture before it is shown, so nothing flickers.
fn cover_below_rows(list: HWND, dc: HDC) {
    let mut below = client(list);
    let count = usize::try_from(send(list, LVM_GETITEMCOUNT, 0, 0)).unwrap_or(0);
    if let Some(last) = count.checked_sub(1) {
        // Its `left` says which part of the row is asked for: 0, all of it.
        let mut row = RECT::default();
        if send(list, LVM_GETITEMRECT, last, &raw mut row as isize) == 0 {
            return;
        }
        below.top = below.top.max(row.bottom);
    }
    if below.top < below.bottom {
        style(|style| style.fill(dc, &below, style.colors.pane));
    }
}

/// What the list tells. Returns what the list is answered.
fn notified(lparam: LPARAM) -> isize {
    let Some(ui) = ui() else { return 0 };
    // SAFETY: with WM_NOTIFY comes a structure that begins with this one.
    let header = unsafe { &*(lparam.0 as *const NMHDR) };
    if header.hwndFrom != ui.list {
        return 0;
    }
    if header.code == NM_CUSTOMDRAW {
        // SAFETY: with this code comes a structure that begins with this one.
        let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
        return match draw.dwDrawStage {
            CDDS_PREPAINT => CDRF_NOTIFYPOSTPAINT as isize,
            CDDS_POSTPAINT => {
                cover_below_rows(ui.list, draw.hdc);
                CDRF_DODEFAULT as isize
            }
            _ => CDRF_DODEFAULT as isize,
        };
    }
    if IS_SETTING.get() {
        return 0;
    }
    if header.code != LVN_ITEMCHANGING && header.code != LVN_ITEMCHANGED {
        return 0;
    }
    // SAFETY: with these two codes it is this structure.
    let change = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
    let Ok(row) = usize::try_from(change.iItem) else { return 0 };
    let changed = change.uOldState ^ change.uNewState;
    if header.code == LVN_ITEMCHANGING {
        // Refused, and asked of the panel instead.
        if change.uChanged.0 & LVIF_STATE.0 != 0 && changed & LVIS_STATEIMAGEMASK.0 != 0 {
            // The program and the state that is wished, not the row: the list may be filled anew before this arrives.
            let product = shown(|shown| shown.lines.get(row).map(|line| line.product)).flatten();
            if let Some(at) = product.and_then(|product| Product::ALL.iter().position(|one| *one == product)) {
                // The second state picture is the ticked box.
                let is_chosen = (change.uNewState & LVIS_STATEIMAGEMASK.0) >> 12 == 2;
                // SAFETY: only numbers are posted.
                _ = unsafe { PostMessageW(Some(ui.window), WM_ROW_TOGGLE, WPARAM(at), LPARAM(isize::from(is_chosen))) };
            }
            return 1;
        }
    } else if changed & change.uNewState & LVIS_SELECTED.0 != 0 {
        update(|app| {
            app.panel.select(Some(row));
            Vec::new()
        });
    }
    0
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MAIL => {
            read_mail();
            return LRESULT(0);
        }
        WM_ROW_TOGGLE => {
            update(|app| {
                if let Some(&product) = Product::ALL.get(wparam.0) {
                    app.panel.choose(product, lparam.0 != 0);
                }
                Vec::new()
            });
            return LRESULT(0);
        }
        WM_COMMAND => {
            let (id, code) = (wparam.0 as u16, (wparam.0 >> 16) as u32);
            // Esc, as IsDialogMessageW sends it.
            if id == IDCANCEL.0 as u16 {
                update(|app| app.panel.escape());
            } else if let Some(&button) = id.checked_sub(FIRST_ID).and_then(|at| BUTTONS.get(usize::from(at))) {
                if code == BN_CLICKED {
                    press(button);
                }
            }
            return LRESULT(0);
        }
        WM_MEASUREITEM => {
            // SAFETY: with this message comes this structure.
            let item = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
            if let Some(height) = style(|style| style.pixels(ROW)) {
                item.itemHeight = height as u32;
                return LRESULT(1);
            }
        }
        WM_DRAWITEM => {
            // SAFETY: with this message comes this structure.
            draw_item(unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) });
            return LRESULT(1);
        }
        WM_NOTIFY => return LRESULT(notified(lparam)),
        WM_CTLCOLORSTATIC => {
            let (dc, control) = (HDC(wparam.0 as *mut _), handle(lparam.0));
            let tone = shown(|shown| shown.tone).unwrap_or(Tone::Plain);
            let brush = style(|style| {
                let ui = ui()?;
                let rgb = if control == ui.status {
                    style.colors.tone(tone)
                } else if control == ui.path {
                    style.colors.muted
                } else {
                    style.colors.ink
                };
                // SAFETY: the device context of the message.
                unsafe {
                    SetTextColor(dc, color(rgb));
                    SetBkColor(dc, color(style.colors.back));
                }
                Some(style.back)
            });
            if let Some(brush) = brush.flatten() {
                return LRESULT(brush.0 as isize);
            }
        }
        WM_ERASEBKGND => {
            let dc = HDC(wparam.0 as *mut _);
            if let Some(ui) = ui() {
                let mut frame = RECT::default();
                // SAFETY: windows of this thread; the two corners of the rectangle are two points.
                unsafe {
                    _ = GetWindowRect(ui.list, &mut frame);
                    let corners = (&raw mut frame).cast::<POINT>();
                    _ = ScreenToClient(window, corners);
                    _ = ScreenToClient(window, corners.add(1));
                }
                let around =
                    RECT { left: frame.left - 1, top: frame.top - 1, right: frame.right + 1, bottom: frame.bottom + 1 };
                style(|style| {
                    style.fill(dc, &client(window), style.colors.back);
                    style.fill(dc, &around, style.colors.line);
                });
                return LRESULT(1);
            }
        }
        WM_SIZE => {
            if let Some(ui) = ui() {
                layout(&ui);
                redraw(window);
            }
        }
        WM_GETMINMAXINFO => {
            // SAFETY: with this message comes this structure.
            let about = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            if let Some((width, height)) = outer_size(window, SIZE_AT_LEAST) {
                about.ptMinTrackSize = POINT { x: width, y: height };
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            // SAFETY: with this message comes the rectangle that Windows suggests.
            let to = unsafe { &*(lparam.0 as *const RECT) };
            place(window, to.left, to.top, to.right - to.left, to.bottom - to.top);
            if let Some(ui) = ui() {
                restyle(&ui);
            }
            return LRESULT(0);
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            if let Some(ui) = ui() {
                restyle(&ui);
            }
        }
        // The keyboard goes back to where it was.
        WM_ACTIVATE => {
            if wparam.0 as u16 == 0 {
                // SAFETY: no conditions.
                LAST_FOCUS.set(unsafe { GetFocus() }.0 as isize);
                return LRESULT(0);
            }
        }
        WM_SETFOCUS => {
            if let Some(ui) = ui() {
                let last = handle(LAST_FOCUS.get());
                // SAFETY: windows of this thread.
                unsafe {
                    let is_usable = IsChild(ui.window, last).as_bool()
                        && IsWindowVisible(last).as_bool()
                        && IsWindowEnabled(last).as_bool();
                    _ = SetFocus(Some(if is_usable { last } else { ui.list }));
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            close();
            return LRESULT(0);
        }
        // The raised part is not to be cut off: Windows asks the user, and shows the reason that was given.
        WM_QUERYENDSESSION if !agrees_to_end_the_session() => return LRESULT(0),
        // Windows ends the program right after this.
        WM_ENDSESSION if wparam.0 != 0 => {
            if with(|app| app.panel.stage()) == Some(Stage::Copying) && with(stop_copying) == Some(true) {
                with(wait_for_the_end);
            }
            fast_log::end();
        }
        WM_DESTROY => {
            if let Some(ui) = ui() {
                forget_changes(ui.status);
            }
            // SAFETY: no pointers.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones received.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// The size of the whole window for a client area of this many DIPs.
fn outer_size(window: HWND, (width, height): (f32, f32)) -> Option<(i32, i32)> {
    // SAFETY: a window of this thread.
    let dpi = unsafe { GetDpiForWindow(window) }.max(96);
    let pixels = |dips: f32| (dips * dpi as f32 / 96.0).round() as i32;
    let mut area = RECT { left: 0, top: 0, right: pixels(width), bottom: pixels(height) };
    // SAFETY: `area` outlives the call.
    unsafe { AdjustWindowRectExForDpi(&mut area, WS_OVERLAPPEDWINDOW, false, Default::default(), dpi) }.ok()?;
    Some((area.right - area.left, area.bottom - area.top))
}

/// In the middle of the screen where the pointer is, and no larger than it.
fn center(window: HWND) {
    let mut at = POINT::default();
    let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: the values outlive the calls.
    unsafe {
        _ = GetCursorPos(&mut at);
        _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut about);
    }
    let work = about.rcWork;
    // Moved there first, because the scaling belongs to the screen.
    place(window, work.left, work.top, 0, 0);
    let Some((width, height)) = outer_size(window, SIZE_AT_FIRST) else { return };
    let (width, height) = (width.min(work.right - work.left), height.min(work.bottom - work.top));
    let left = work.left + (work.right - work.left - width) / 2;
    let top = work.top + (work.bottom - work.top - height) / 2;
    place(window, left, top, width, height);
}

fn make_window(module: HINSTANCE) -> windows::core::Result<HWND> {
    // SAFETY: the texts are static and the values outlive the calls. The icon 1 is part of this program.
    unsafe {
        let icon = LoadIconW(Some(module), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: module,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let extended = WS_EX_CONTROLPARENT;
        CreateWindowExW(extended, CLASS, w!("FastSetup"), style, 0, 0, 10, 10, None, None, Some(module), None)
    }
}

/// Brings the window of the FastSetup that runs already to the front, or the dialog that it has open. False when
/// there is none to be seen, or it does not answer. It is never waited for.
fn show_the_other() -> bool {
    // SAFETY: a static text, and calls that take a window that may be gone.
    unsafe {
        let found = FindWindowW(CLASS, PCWSTR::null()).ok().filter(|&other| IsWindowVisible(other).as_bool());
        let Some(other) = found else { return false };
        if IsHungAppWindow(other).as_bool() {
            return false;
        }
        if IsIconic(other).as_bool() {
            // Only asked for: the other may stop answering right now.
            _ = ShowWindowAsync(other, SW_RESTORE);
        }
        _ = SetForegroundWindow(GetLastActivePopup(other));
        true
    }
}

/// Claims to be the one window. While another holds that, its window is brought to the front; it may still be
/// starting or already closing, so it is waited for. The error is the code to end with.
fn claim_the_window() -> Result<io::Result<Option<OwnedHandle>>, u32> {
    let until = Instant::now() + APPEARING;
    loop {
        match win::claim(ONLY_WINDOW) {
            Ok(None) => {}
            claimed => return Ok(claimed),
        }
        if show_the_other() {
            return Err(0);
        }
        if Instant::now() >= until {
            tell_and_end("FastSetup 正在關閉或沒有回應，請稍後再試。");
            return Err(1);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Keys that work wherever the keyboard is. True when the message needs nothing else.
fn take_key(message: &MSG) -> bool {
    let Some(ui) = ui() else { return false };
    // SAFETY: windows of this thread.
    let is_ours = message.hwnd == ui.window || unsafe { IsChild(ui.window, message.hwnd) }.as_bool();
    if message.message != WM_KEYDOWN || !is_ours {
        return false;
    }
    let key = message.wParam.0 as u16;
    // A key that is held down presses nothing again and again.
    let is_again = message.lParam.0 & (1 << 30) != 0;
    if key == VK_F5.0 {
        if !is_again {
            press(Button::Again);
        }
    } else if key == VK_RETURN.0 {
        if !is_again {
            // A button that has the keyboard is pressed, as everywhere in Windows; else the main one.
            // SAFETY: no conditions.
            let focused = unsafe { GetFocus() };
            let at = ui.buttons.iter().position(|&button| button == focused);
            press(at.map_or(Button::Main, |at| BUTTONS[at]));
        }
    } else {
        return key == VK_ESCAPE.0 && is_again;
    }
    true
}

fn tell_and_end(words: &str) {
    // SAFETY: the text lives through the call.
    unsafe { MessageBoxW(None, &HSTRING::from(words), w!("FastSetup"), MB_OK | MB_ICONINFORMATION) };
}

/// Runs until the user closes it.
pub fn run() -> io::Result<u32> {
    // Before anything is written: raised through UAC, nothing may go into a folder that the user controls. Refused
    // also when Windows does not tell.
    if !matches!(win::is_raised_by_uac(), Ok(false)) {
        tell_and_end(user::RAISED_BY_UAC);
        return Ok(1);
    }
    // Made before the window, so that of two starts at once only one goes on.
    let only = match claim_the_window() {
        Ok(only) => only,
        Err(code) => return Ok(code),
    };
    if let Some(folder) = user::own_folder() {
        fast_log::start(&folder, env!("CARGO_PKG_VERSION"));
        fast_log::catch_crashes();
    }
    // Held until the end. That it cannot be made is no reason to have no window.
    let _only = only.inspect_err(|error| fast_log::error("Window", error));
    let result = run_window();
    if let Err(error) = &result {
        note(error);
        tell_and_end("FastSetup 無法開啟視窗。請重新登入 Windows 後再試一次。");
    }
    fast_log::end();
    Ok(u32::from(result.is_err()))
}

fn run_window() -> windows::core::Result<()> {
    // Keeps the code of Windows.
    let programs = win::programs_folder().map_err(windows::core::Error::from)?;
    // SAFETY: nothing is passed but the kind of the apartment. The dialog for folders needs it.
    _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // SAFETY: the module of this program.
    let module: HINSTANCE = unsafe { GetModuleHandleW(None) }?.into();
    let window = make_window(module)?;
    let ui = make_controls(window, module)?;
    announce_changes(ui.status);
    let (box_, letters) = mpsc::channel();
    // One that cannot be read has been noted.
    let remembered = user::own_folder().and_then(|own| user::remembered(&own).unwrap_or_default());
    let folder = remembered.or_else(user::first_folder);
    let mut panel = Panel::new(programs.display().to_string());
    panel.set_folder(folder.as_ref().map(|folder| folder.display().to_string()));
    let app = App {
        panel,
        look: None,
        folder,
        round: 0,
        stop: Arc::default(),
        is_cancelled: false,
        was_front: false,
        mail: Mail { box_, window: window.0 as isize },
        letters,
    };
    APP.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(app);
        }
    });
    UI.set(Some(ui));
    restyle(&ui);
    center(window);
    restyle(&ui);
    render();
    // SAFETY: windows of this thread.
    unsafe {
        _ = ShowWindow(window, SW_SHOW);
        _ = SetForegroundWindow(window);
        _ = SetFocus(Some(ui.list));
    }
    perform(Act::Look);
    let mut message = MSG::default();
    // SAFETY: the message lives through the calls.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if !take_key(&message) && !IsDialogMessageW(window, &message).as_bool() {
                _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    UI.set(None);
    // Dropped after the borrow has ended.
    let _app = APP.with(|slot| slot.try_borrow_mut().ok()?.take());
    Ok(())
}
