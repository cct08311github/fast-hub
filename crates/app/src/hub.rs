//! What FastHub does with keys, clicks, copies and answers. It holds everything the window shows and calls nothing of
//! Windows: what has to happen outside comes back as a list of `Act`.
#![forbid(unsafe_code)]
use std::hash::{DefaultHasher, Hash, Hasher};

use fast_protocol::{Action, Capture, FileRef, Find, OpenItem, Program};
use fast_ui::{
    icons::Icon,
    input::{Event, Key},
    paint::Rect,
    widgets::{Items, List, ListAction, Row},
};
use fasthub_core::{
    clipboard::{Content, History, Item, Privacy, Skipped},
    image::Image,
    pins::{NotPinned, Pins},
    search::{Ask, Command, Line, Reply, Search, Source},
    secret::looks_secret,
    settings::{is_tool_path, Hotkey, Settings, TOOLS},
    text::{lower, shown},
    updates::Updates,
    when::{ago, Time},
    Millis,
};
use zeroize::Zeroizing;

/// The most lines a search shows, without the headings.
const MOST_LINES: usize = 12;
/// How long what could act on another entry than the one seen is held off, after the list changed by itself.
const SETTLING: Millis = 400;
/// How long a message stays.
const NOTICE: Millis = 6000;
/// How long nothing is recorded after a lock at which Windows did not give the number of the clipboard.
const UNPLACED: Millis = 30_000;
const UNPLACED_WORDS: &str = "Windows 沒有告知剪貼簿的狀態，接下來 30 秒複製的內容可能不會記錄";
const NO_KEY: &str = "沒有設定";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Search,
    Clipboard,
    Settings,
}

/// The keys that work in every program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Search,
    Clipboard,
    Capture,
}

pub const SLOTS: [Slot; 3] = [Slot::Search, Slot::Clipboard, Slot::Capture];

/// A key that is not text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Up, down and pages. Everything else is for the text.
    Move(Key),
    Enter,
    ShiftEnter,
    CtrlEnter,
    Escape,
    Delete,
    Pin,
    Note,
    /// The line with this number, from 1.
    Digit(usize),
    F1,
    F2,
    F3,
}

/// Something to be done outside.
#[derive(Debug, PartialEq)]
pub enum Act {
    /// Ask a tool. Has to be ended with `answered`.
    Ask(Ask),
    /// Refresh FastNotes beside the search box. Do not put search terms in diagnostics.
    ShowNotes,
    /// Hand something to a tool. Has to be ended with `ended`.
    Run(Errand),
    /// Close the window, put this on the clipboard and press Ctrl+V in the program that was in front.
    Paste {
        content: Content,
        privacy: Privacy,
    },
    /// Only put this on the clipboard, and close.
    Copy {
        content: Content,
        privacy: Privacy,
    },
    Capture,
    /// To be answered with `lock_all`, which needs the number of the clipboard.
    LockAll,
    Close,
    /// What the input box is to hold now.
    SetText(String),
    /// Write the settings down and follow them.
    Save,
    RetryWatcher,
    SavePins,
    /// Keep the damaged file under another name and begin with an empty one.
    RenewPins,
    /// Take or let go of the keys for all programs, as `hotkeys` says.
    Hotkeys,
    Autostart(bool),
    /// Put the entry into the start menu, or take it away. To be answered with `start_menu_is`.
    StartMenu(bool),
    /// Let the user show where this tool is.
    Locate(Program),
    /// Ask FastSetup what there is to update. To be answered with `set_updates`.
    LookForUpdates,
    /// Start FastSetup. To be answered with `setup_opened`.
    OpenSetup,
    /// The window is closed, so this has to be said elsewhere.
    Tell(String),
    /// Forget what was drawn.
    Forget,
}

/// Something to hand to a tool.
#[derive(Clone, PartialEq)]
pub struct Errand {
    pub tool: Program,
    pub action: Action,
    /// Whether the tool is opened when it is not open yet.
    pub is_starting: bool,
    /// What the window showed when it was sent, see `Hub::page`.
    pub page: u64,
}

/// Only which action it is: what it carries may be anything the user copied or typed.
impl std::fmt::Debug for Errand {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let action = match self.action {
            Action::OpenItem(_) => "open_item",
            Action::Find(_) => "find",
            Action::Capture(_) => "capture",
            Action::QuickNote {} => "quick_note",
            Action::Show {} => "show",
            Action::Lock {} => "lock",
            _ => "other",
        };
        f.debug_struct("Errand")
            .field("tool", &self.tool)
            .field("action", &action)
            .field("is_starting", &self.is_starting)
            .field("page", &self.page)
            .finish()
    }
}

/// How an errand ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Taken,
    /// This version cannot take the errand, so it was only opened.
    OnlyOpened,
    NotRunning,
    /// It said no. The words are its own.
    Refused(String),
    /// The errand was sent, but it is not known what became of it.
    NoAnswer,
    TooLarge,
    CannotStart,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Opens FastSetup.
    Setup,
    /// What FastSetup can update; opens it as well.
    Update(&'static str),
    Key(Slot),
    Records,
    RetryRecords,
    RenewPins,
    Never(String),
    AddNever,
    Autostart,
    StartMenu,
    Tool(Program),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Heading(&'static str),
    Line(Line),
    Copy(u64),
    Pin(usize),
    Setting(Setting),
}

/// The rows of the list.
#[derive(Default)]
pub struct Rows(Vec<(u64, Entry, Row)>);

impl Rows {
    /// A pin is known by its text, which is there only once: its place changes when one above it goes.
    fn add_pin(&mut self, at: usize, text: &str, row: Row) {
        let mut hasher = DefaultHasher::new();
        (5, text).hash(&mut hasher);
        self.0.push((hasher.finish(), Entry::Pin(at), row));
    }

    fn add(&mut self, entry: Entry, row: Row) {
        let mut hasher = DefaultHasher::new();
        match &entry {
            Entry::Heading(text) => (0, text).hash(&mut hasher),
            Entry::Line(Line::Command(_, name)) => (1, name).hash(&mut hasher),
            Entry::Line(Line::Item(source, item)) => (2, *source == Source::Files, &item.id).hash(&mut hasher),
            Entry::Line(Line::FindIn(tool)) => (3, tool.name()).hash(&mut hasher),
            Entry::Copy(id) => (4, id).hash(&mut hasher),
            Entry::Pin(_) => unreachable!("added by add_pin"),
            Entry::Setting(setting) => (6, format!("{setting:?}")).hash(&mut hasher),
        }
        self.0.push((hasher.finish(), entry, row));
    }

    fn heading(&mut self, text: &'static str) {
        self.add(Entry::Heading(text), Row::new(text).heading());
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.0.iter().map(|(_, entry, _)| entry)
    }

    fn position_of(&self, is_it: impl Fn(&Entry) -> bool) -> Option<usize> {
        self.entries().position(is_it)
    }
}

impl Items for Rows {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn id(&self, index: usize) -> u64 {
        self.0[index].0
    }

    fn row(&self, index: usize) -> Row {
        self.0[index].2.clone()
    }

    fn enabled(&self, index: usize) -> bool {
        !matches!(self.0[index].1, Entry::Heading(_))
    }
}

/// What the pane beside the clipboard list shows.
pub enum Preview<'a> {
    Nothing,
    Secret,
    CoveredPin,
    Text(&'a str),
    Files(&'a [String]),
    Image(u64, &'a Image),
}

/// How a tool that was told to lock ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Locked {
    Yes,
    NotOpen,
    Unknown,
}

/// Where a lock came between the copies. One that is read after it may be from before.
#[derive(Default)]
struct Boundary {
    /// The number of the clipboard at the latest lock.
    state: Option<u32>,
    /// Without a number, only time tells: everything until then counts as before.
    until: Millis,
}

impl Boundary {
    fn set(&mut self, state: u32, now: Millis) {
        match state {
            0 => self.until = now + UNPLACED,
            _ => self.state = Some(state),
        }
    }

    /// The numbers go up and begin anew after the largest one. 0 is no number.
    fn is_after(&self, state: u32, now: Millis) -> bool {
        let is_older = |lock: u32| state != 0 && state.wrapping_sub(lock) as i32 <= 0;
        now < self.until || self.state.is_some_and(is_older)
    }
}

/// How often Windows is asked anew to tell when it is locked.
const MOST_RETRIES: u32 = 10;

#[derive(Debug, PartialEq, Eq)]
pub enum Registration {
    Done,
    Again,
    GivenUp,
}

/// Counts the tries to be told when Windows is locked.
#[derive(Default)]
pub struct SessionWatch {
    retries: u32,
}

impl SessionWatch {
    pub fn tried(&mut self, is_done: bool) -> Registration {
        if is_done {
            Registration::Done
        } else if self.retries < MOST_RETRIES {
            self.retries += 1;
            Registration::Again
        } else {
            Registration::GivenUp
        }
    }
}

/// Until when something is held off because the list changed by itself.
#[derive(Default)]
struct Settling {
    /// The user selected a search result, as opposed to the first automatic match.
    picked: bool,
    /// The keys for the chosen entry: it has gone, and another one is chosen now.
    choice: Millis,
    /// Numbers and presses of the mouse: rows that were there hold something else now.
    rows: Millis,
}

/// What is known of the entry in the start menu. The value is whether it is there, and None when that could not be
/// told.
#[derive(Clone, Copy)]
enum StartMenu {
    /// Being looked at or changed, with what was known before.
    Busy(Option<bool>),
    Known(Option<bool>),
}

struct Notice {
    words: String,
    until: Millis,
    awaiting_display: bool,
    unpin: Option<usize>,
}

pub struct Hub {
    mode: Mode,
    is_open: bool,
    text: String,
    search: Search,
    /// Last search offered to the notes panel, independently of the file and host replies.
    notes_number: u64,
    history: History,
    /// None when the file cannot be read. Nothing may be written then.
    pins: Option<Pins>,
    settings: Settings,
    /// The tools that were found on this computer.
    installed: Vec<Program>,
    /// Whether there is a FastSetup, or should be one. Without, nothing about installing is shown.
    has_setup: bool,
    updates: Updates,
    /// FastSetup is being started, from the page with this number.
    opening_setup: Option<u64>,
    is_autostart: bool,
    start_menu: StartMenu,
    /// What the settings held before the wish for the start menu that is under way.
    start_menu_before: bool,
    /// Keys that another program already has.
    refused: Vec<Slot>,
    pub rows: Rows,
    pub list: List,
    notice: Option<Notice>,
    settling: Settling,
    /// Errands that have not ended yet.
    running: usize,
    /// While everything is being locked: how many tools have not told yet, and how the others ended.
    locking: Option<(usize, Vec<(Program, Locked)>)>,
    /// Everything from before this was locked away.
    locked_all: Boundary,
    /// What looks like a password from before this was.
    locked_session: Boundary,
    /// The number of the clipboard was not known at the lock that is under way.
    is_lock_unplaced: bool,
    /// Goes up whenever the window opens, closes or shows something else.
    page: u64,
    /// The settings could not be read. Nothing is recorded until the user says so, because they may have wished that.
    is_reset: bool,
    watcher_failed: bool,
    /// The key that is being chosen.
    recording: Option<Slot>,
    /// Whether the input box takes the name of a program that is not to be recorded.
    is_adding: bool,
    /// Something copied last was too large to be kept.
    was_too_large: bool,
    now: Millis,
    /// The time now, and how a time in UTC is told here.
    today: Time,
    local: fn(Time) -> Time,
}

impl Hub {
    pub fn new(settings: Settings, pins: Option<Pins>, today: Time, local: fn(Time) -> Time) -> Self {
        let mut hub = Self {
            mode: Mode::Search,
            is_open: false,
            text: String::new(),
            search: Search::new(MOST_LINES, Vec::new()),
            notes_number: 0,
            history: History::default(),
            pins,
            settings,
            installed: Vec::new(),
            has_setup: false,
            updates: Updates::Unknown,
            opening_setup: None,
            is_autostart: false,
            start_menu: StartMenu::Busy(None),
            start_menu_before: false,
            refused: Vec::new(),
            rows: Rows::default(),
            list: List::new(""),
            notice: None,
            settling: Settling::default(),
            running: 0,
            locking: None,
            locked_all: Boundary::default(),
            locked_session: Boundary::default(),
            is_lock_unplaced: false,
            page: 0,
            is_reset: false,
            watcher_failed: false,
            recording: None,
            is_adding: false,
            was_too_large: false,
            now: 0,
            today,
            local,
        };
        hub.refresh();
        hub
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn pins(&self) -> Option<&Pins> {
        self.pins.as_ref()
    }

    pub fn recording(&self) -> Option<Slot> {
        self.recording
    }

    /// The keys to take from all programs now. None at all while a new one is being chosen, because otherwise the
    /// present one could not be pressed.
    pub fn hotkeys(&self) -> Vec<(Slot, Hotkey)> {
        let all = SLOTS.into_iter().filter_map(|slot| Some((slot, self.hotkey(slot)?)));
        all.filter(|_| self.recording.is_none()).collect()
    }

    fn hotkey(&self, slot: Slot) -> Option<Hotkey> {
        match slot {
            Slot::Search => Some(self.settings.search),
            Slot::Clipboard => self.settings.clipboard,
            Slot::Capture => self.settings.capture,
        }
    }

    /// The settings are not those the user had.
    pub fn settings_are_lost(&mut self) {
        self.is_reset = true;
        self.settings.records = false;
        self.settings.start_menu = false;
        self.refresh();
    }

    pub fn set_refused(&mut self, refused: Vec<Slot>) {
        self.refused = refused;
        self.refresh();
    }

    pub fn set_autostart(&mut self, is_on: bool) {
        self.is_autostart = is_on;
        self.refresh();
    }

    /// The tools that are there. The choice of tools to go on searching with follows from it.
    pub fn set_installed(&mut self, installed: Vec<Program>, now: Millis) {
        if self.installed != installed {
            let finders = [Program::FastFiles, Program::FastPdf];
            self.unasked(now, |hub| {
                hub.search.set_finders(finders.into_iter().filter(|tool| installed.contains(tool)).collect());
                hub.installed = installed;
                hub.refresh();
            });
        }
    }

    /// Found out along with the tools. Rows come or go above others.
    pub fn set_has_setup(&mut self, has_setup: bool, now: Millis) {
        if self.has_setup != has_setup {
            self.unasked(now, |hub| {
                hub.has_setup = has_setup;
                hub.search.set_has_setup(has_setup);
                hub.refresh();
            });
        }
    }

    /// What FastSetup said. Rows come in above others, so the choice stays on its entry.
    pub fn set_updates(&mut self, updates: Updates, now: Millis) {
        self.unasked(now, |hub| {
            hub.updates = updates;
            if hub.mode == Mode::Settings {
                hub.refresh();
            }
        });
    }

    pub fn set_pins(&mut self, pins: Option<Pins>) {
        self.cancel_unpin();
        self.pins = pins;
        self.refresh();
    }

    // What the window shows.

    /// Whether the input box is for typing now.
    pub fn takes_text(&self) -> bool {
        self.mode != Mode::Settings || self.is_adding
    }

    pub fn placeholder(&self) -> &'static str {
        match self.mode {
            _ if self.is_adding => "輸入程式的檔名，例如 bank.exe",
            Mode::Search => "搜尋檔案、主機與指令",
            Mode::Clipboard => "搜尋複製過的內容",
            Mode::Settings => "設定",
        }
    }

    /// The message or what is being waited for.
    pub fn notice(&self) -> Option<&str> {
        match &self.notice {
            Some(notice) => Some(&notice.words),
            None if self.recording.is_some() => Some("請按下新的組合鍵"),
            None if self.running > 0 => Some("請稍候…"),
            None => None,
        }
    }

    /// The keys to tell about, and what they do. They can be clicked too.
    pub fn hints(&self) -> Vec<(&'static str, &'static str, Press)> {
        let enter = |words| ("Enter", words, Press::Enter);
        let escape = |words| ("Esc", words, Press::Escape);
        if self.recording.is_some() {
            return vec![escape("取消")];
        } else if self.is_adding {
            return vec![enter("加入"), escape("取消")];
        }
        let mut hints = Vec::new();
        match (self.mode, self.chosen()) {
            (Mode::Search, chosen) => {
                hints.extend(chosen.map(|_| enter("開啟")));
                hints.push(("F1", "剪貼簿", Press::F1));
                hints.push(("F2", "截圖", Press::F2));
                hints.push(("F3", "記一筆", Press::F3));
            }
            (Mode::Clipboard, Some(Entry::Copy(id))) => {
                let item = self.history.get(*id);
                hints.push(enter("貼上"));
                if item.is_some_and(|item| matches!(item.content, Content::Files(_))) {
                    hints.push(("Shift Enter", "貼上路徑", Press::ShiftEnter));
                }
                hints.push(("Ctrl Enter", "只複製", Press::CtrlEnter));
                if item.is_some_and(|item| !item.is_secret()) {
                    if matches!(item.map(|item| &item.content), Some(Content::Text(_))) {
                        hints.push(("Ctrl P", "釘選", Press::Pin));
                    }
                    hints.push(("Ctrl N", "送進筆記", Press::Note));
                }
                hints.push(("Del", "刪除", Press::Delete));
            }
            (Mode::Clipboard, Some(Entry::Pin(_))) => {
                hints.push(enter("貼上"));
                hints.push(("Ctrl Enter", "只複製", Press::CtrlEnter));
                hints.push(("Ctrl P", "取消釘選", Press::Pin));
                if !matches!(self.preview(), Preview::CoveredPin) {
                    hints.push(("Ctrl N", "送進筆記", Press::Note));
                }
            }
            (Mode::Settings, Some(Entry::Setting(setting))) => {
                hints.push(enter("變更"));
                match setting {
                    Setting::Setup | Setting::Update(_) => hints = vec![enter("開啟")],
                    Setting::Key(slot) if *slot != Slot::Search && self.hotkey(*slot).is_some() => {
                        hints.push(("Del", "清除", Press::Delete))
                    }
                    Setting::Never(_) => hints = vec![("Del", "移除", Press::Delete)],
                    Setting::Tool(tool) if self.settings.tools.contains_key(tool.name()) => {
                        hints.push(("Del", "改回預設位置", Press::Delete))
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        hints.push(escape("關閉"));
        hints
    }

    /// What is good to know about what is shown.
    pub fn remark(&self) -> &'static str {
        match self.mode {
            Mode::Search => "密碼不會出現在這裡",
            Mode::Clipboard if self.watcher_failed => "無法記錄，請到設定重試",
            Mode::Clipboard if !self.settings.records => "已暫停記錄",
            Mode::Clipboard if self.was_too_large => "剛才那筆太大，沒有記錄",
            Mode::Clipboard => "只在記憶體，8 小時後清除",
            Mode::Settings => concat!("FastHub ", env!("FAST_VERSION")),
        }
    }

    pub fn preview(&self) -> Preview<'_> {
        match self.chosen() {
            Some(Entry::Copy(id)) => match self.history.get(*id) {
                Some(item) if item.is_secret() => Preview::Secret,
                Some(item) => match &item.content {
                    Content::Text(text) => Preview::Text(text),
                    Content::Files(files) => Preview::Files(files),
                    Content::Image(image) => Preview::Image(item.id, image),
                },
                None => Preview::Nothing,
            },
            Some(Entry::Pin(at)) if self.pin_is_covered(*at) => Preview::CoveredPin,
            Some(Entry::Pin(at)) => self.pin(*at).map_or(Preview::Nothing, |text| Preview::Text(text)),
            _ => Preview::Nothing,
        }
    }

    fn pin_is_covered(&self, at: usize) -> bool {
        self.pins.as_ref().is_some_and(|pins| pins.is_covered(at))
    }

    fn pin(&self, at: usize) -> Option<&Zeroizing<String>> {
        self.pins.as_ref()?.texts().get(at)
    }

    fn chosen(&self) -> Option<&Entry> {
        self.rows.0.get(self.list.selected()?).map(|(_, entry, _)| entry)
    }

    // What happens.

    /// Shows the window anew. `today` is the time of day here.
    pub fn open(&mut self, mode: Mode, now: Millis, today: Time) -> Vec<Act> {
        self.today = today;
        self.is_open = true;
        self.notice = None;
        self.go_to(mode, now)
    }

    fn go_to(&mut self, mode: Mode, now: Millis) -> Vec<Act> {
        self.cancel_unpin();
        self.now = now;
        self.page += 1;
        let was_recording = self.recording.take().is_some();
        self.mode = mode;
        self.is_adding = false;
        self.settling = Settling::default();
        self.text.clear();
        self.search.close();
        self.history.expire(now);
        self.list = List::new(match mode {
            Mode::Search => "",
            Mode::Clipboard => "還沒有複製過的內容",
            Mode::Settings => "",
        });
        // Until the view says how high it is. With no room at all, it would scroll its first heading away.
        self.list.set_rect(Rect::new(0.0, 0.0, 1.0, f32::from(u16::MAX)));
        // What was found the last time may not be so any more.
        if mode == Mode::Settings {
            self.updates = Updates::Looking;
        }
        self.refresh();
        let mut acts = vec![Act::SetText(String::new())];
        acts.extend(was_recording.then_some(Act::Hotkeys));
        acts.extend((mode == Mode::Settings).then_some(Act::LookForUpdates));
        acts
    }

    /// The window is gone, for whatever reason. What was found is forgotten.
    pub fn closed(&mut self) -> Vec<Act> {
        self.is_open = false;
        self.notice = None;
        let mut acts = self.go_to(Mode::Search, self.now);
        acts.push(Act::Forget);
        acts
    }

    /// The text in the input box has changed.
    pub fn typed(&mut self, text: &str, now: Millis) {
        self.now = now;
        // Also told after `SetText`, and then nothing has changed.
        if text == self.text {
            return;
        }
        self.text = text.into();
        self.settling = Settling::default();
        match self.mode {
            Mode::Search => self.search.set_text(text, now),
            Mode::Clipboard => self.list.reset(),
            Mode::Settings => {}
        }
        if !self.is_adding {
            self.notice = None;
        }
        self.refresh();
    }

    /// A held key can be repeated by Windows while the highlighted row changes.
    pub fn key_down(&mut self, press: Press, repeated: bool, now: Millis) -> Vec<Act> {
        if repeated && !matches!(press, Press::Move(_)) {
            return Vec::new();
        }
        self.press(press, now)
    }

    pub fn press(&mut self, press: Press, now: Millis) -> Vec<Act> {
        if press != Press::Pin {
            self.cancel_unpin();
        }
        let mut acts: Vec<Act> = self.expire_first(now).then_some(Act::Forget).into_iter().collect();
        if !self.is_held_off(press) {
            acts.extend(self.pressed(press, now));
        }
        acts
    }

    /// What is too old goes before a key or the mouse counts, also when the timer has not yet come.
    fn expire_first(&mut self, now: Millis) -> bool {
        self.unasked(now, |hub| {
            let is_gone = hub.history.expire(now);
            if is_gone {
                hub.refresh();
            }
            is_gone
        })
    }

    /// Makes a change that the user did not ask for, and notes whether a key or a click that is already under way
    /// could now be taken for another entry than the one that was seen.
    fn unasked<T>(&mut self, now: Millis, change: impl FnOnce(&mut Self) -> T) -> T {
        self.now = now;
        let before: Vec<Entry> = self.rows.entries().cloned().collect();
        let chosen = self
            .chosen()
            .filter(|entry| match entry {
                Entry::Copy(_) | Entry::Setting(_) => true,
                Entry::Line(_) => self.settling.picked,
                _ => false,
            })
            .cloned();
        let result = change(self);
        let is_gone = chosen.is_some_and(|chosen| match chosen {
            Entry::Copy(id) => self.history.get(id).is_none(),
            Entry::Line(line) => !matches!(self.chosen(), Some(Entry::Line(current)) if current.is_same(&line)),
            chosen => !self.rows.entries().any(|entry| *entry == chosen),
        });
        if is_gone {
            self.settling.picked = false;
            self.settling.choice = now + SETTLING;
        }
        // Rows added at the end move nothing.
        if !before.iter().eq(self.rows.entries().take(before.len())) {
            self.settling.rows = now + SETTLING;
        }
        result
    }

    fn is_held_off(&self, press: Press) -> bool {
        if self.recording.is_some() || self.is_adding {
            return false;
        }
        match press {
            Press::Enter | Press::ShiftEnter | Press::CtrlEnter | Press::Delete | Press::Pin | Press::Note => {
                self.now < self.settling.choice
            }
            Press::Digit(_) => self.now < self.settling.rows,
            Press::Move(_) | Press::Escape | Press::F1 | Press::F2 | Press::F3 => false,
        }
    }

    /// The row with this number, from 1. Headings have none.
    fn numbered(&self, number: usize) -> Option<usize> {
        let rows = self.rows.entries().enumerate().filter(|(_, entry)| !matches!(entry, Entry::Heading(_)));
        rows.map(|(at, _)| at).nth(number.saturating_sub(1))
    }

    fn pressed(&mut self, press: Press, now: Millis) -> Vec<Act> {
        if self.recording.is_some() {
            if press == Press::Escape {
                (self.recording, self.notice) = (None, None);
                self.refresh();
                return vec![Act::Hotkeys];
            }
            return Vec::new();
        }
        if self.is_adding {
            return self.press_while_adding(press);
        }
        match press {
            Press::Move(key) => {
                // The user looks for the entry anew.
                self.settling.choice = 0;
                let action = self.list.event(&Event::Key(key), &self.rows);
                self.follow(action)
            }
            Press::Digit(number) => {
                let Some(at) = self.numbered(number) else { return Vec::new() };
                self.list.select(at, &self.rows);
                self.mark();
                self.enter(Press::Enter)
            }
            Press::Enter | Press::ShiftEnter | Press::CtrlEnter => self.enter(press),
            Press::Escape => vec![Act::Close],
            Press::Delete => self.delete(),
            Press::Pin => self.pin_or_not(),
            Press::Note => self.send_to_notes(),
            Press::F1 => self.go_to(Mode::Clipboard, now),
            Press::F2 => vec![Act::Capture],
            // An impatient second one would open a second note.
            Press::F3 if self.running > 0 => Vec::new(),
            Press::F3 => self.run_command(Command::Note),
        }
    }

    /// The mouse, in the coordinates of the window.
    pub fn mouse(&mut self, event: Event, now: Millis) -> Vec<Act> {
        let mut acts: Vec<Act> = self.expire_first(now).then_some(Act::Forget).into_iter().collect();
        // The rows may have moved under the pointer.
        let is_press = matches!(event, Event::Down(..) | Event::DoubleClick(..));
        if is_press {
            self.cancel_unpin();
        }
        let is_held_off = is_press && self.recording.is_none() && !self.is_adding && now < self.settling.rows;
        if !is_held_off {
            acts.extend(self.moused(event));
        }
        acts
    }

    fn moused(&mut self, event: Event) -> Vec<Act> {
        let action = self.list.event(&event, &self.rows);
        if self.recording.is_some() || self.is_adding {
            return Vec::new();
        }
        // One click opens what is found, as in every start menu. In the clipboard it shows the whole content first.
        let is_open_at_once = self.mode != Mode::Clipboard;
        match action {
            Some(ListAction::Activated(..)) if is_open_at_once => Vec::new(),
            Some(ListAction::Selected(..)) if is_open_at_once => {
                self.mark();
                self.enter(Press::Enter)
            }
            action => self.follow(action),
        }
    }

    fn follow(&mut self, action: Option<ListAction>) -> Vec<Act> {
        match action {
            Some(ListAction::Activated(..)) => self.enter(Press::Enter),
            Some(ListAction::Selected(..)) => {
                self.mark();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Tells the search which line was chosen, so that the choice stays when others come in.
    fn mark(&mut self) {
        if let Some(Entry::Line(line)) = self.chosen().cloned() {
            self.search.choose(&line);
            self.settling.picked = true;
        }
    }

    fn enter(&mut self, press: Press) -> Vec<Act> {
        let Some(entry) = self.chosen().cloned() else { return Vec::new() };
        match entry {
            Entry::Heading(_) => Vec::new(),
            Entry::Line(Line::Command(Command::LockAll, _)) => vec![Act::LockAll],
            // Nothing is sent twice because of an impatient second Enter.
            Entry::Line(_) if self.running > 0 => Vec::new(),
            // What is left of an earlier text is not opened by Enter.
            Entry::Line(_) if !self.search.is_ready() => Vec::new(),
            Entry::Line(Line::Command(command, _)) => self.run_command(command),
            Entry::Line(Line::Item(source, item)) => {
                let tool = match source {
                    Source::Files => Program::FastFiles,
                    Source::Hosts => Program::FastRemote,
                };
                // The id belongs to the program that is open now. One that starts anew does not know it.
                self.run(tool, Action::OpenItem(OpenItem { id: item.id }), false)
            }
            Entry::Line(Line::FindIn(tool)) => {
                let text = Some(self.search.text().to_owned());
                self.run(tool, Action::Find(Find { text, folder: None }), true)
            }
            Entry::Copy(_) | Entry::Pin(_) => self.hand_out(press),
            Entry::Setting(setting) => self.change(setting),
        }
    }

    fn run_command(&mut self, command: Command) -> Vec<Act> {
        match command {
            Command::Clipboard => self.go_to(Mode::Clipboard, self.now),
            // The list of updates is at the top of the settings, with its first row chosen.
            Command::Settings | Command::Updates => self.go_to(Mode::Settings, self.now),
            Command::Capture => vec![Act::Capture],
            Command::Note => self.run(Program::FastNotes, Action::QuickNote {}, true),
            Command::OpenVault => self.run(Program::FastVault, Action::Show {}, true),
            Command::LockAll => vec![Act::LockAll],
        }
    }

    fn run(&mut self, tool: Program, action: Action, is_starting: bool) -> Vec<Act> {
        if !self.installed.contains(&tool) {
            return self.say(&format!("找不到 {}，請到設定指定它的位置", tool.name()));
        }
        vec![Act::Run(self.errand(tool, action, is_starting))]
    }

    fn errand(&mut self, tool: Program, action: Action, is_starting: bool) -> Errand {
        self.running += 1;
        self.notice = None;
        Errand { tool, action, is_starting, page: self.page }
    }

    /// Empties everything here, and locks the tools that keep secrets. It works without the window too. `state` is the
    /// number of the clipboard now.
    pub fn lock_all(&mut self, state: u32, now: Millis) -> Vec<Act> {
        self.now = now;
        self.cancel_unpin();
        self.settling = Settling::default();
        self.locked_all.set(state, now);
        self.is_lock_unplaced |= state == 0;
        self.history.clear();
        self.was_too_large = false;
        self.search.close();
        self.text.clear();
        self.refresh();
        let clean = [Act::SetText(String::new()), Act::Forget];
        // Also those that were not found: nothing can be sent to one, but whether it runs is still looked for.
        let tools = [Program::FastNotes, Program::FastVault].into_iter();
        let lock = |tool| Errand { tool, action: Action::Lock {}, is_starting: false, page: self.page };
        let errands: Vec<_> = tools.map(|tool| Act::Run(lock(tool))).collect();
        self.running += errands.len();
        // Asked for twice in a row, all of them have to tell.
        self.locking.get_or_insert_default().0 += errands.len();
        errands.into_iter().chain(clean).chain(self.finish_locking()).collect()
    }

    /// Says what is locked now, once every tool has told.
    fn finish_locking(&mut self) -> Vec<Act> {
        let Some((_, ended)) = self.locking.take_if(|(waiting, _)| *waiting == 0) else { return Vec::new() };
        let names = |how| {
            let names = ended.iter().filter(|(_, locked)| *locked == how).map(|(tool, _)| tool.name());
            names.collect::<Vec<_>>().join(" 與 ")
        };
        let (locked, closed, failed) = (names(Locked::Yes), names(Locked::NotOpen), names(Locked::Unknown));
        let mut words = "已清空剪貼簿清單".to_owned();
        if !locked.is_empty() {
            words += &format!("，{locked} 已鎖定");
        }
        if !closed.is_empty() {
            words += &format!("，{closed} 沒有開著");
        }
        if !failed.is_empty() {
            words += &format!("。無法確認 {failed} 已鎖定，請到它的視窗確認");
        }
        let is_unplaced = std::mem::take(&mut self.is_lock_unplaced);
        if is_unplaced {
            words += &format!("。{UNPLACED_WORDS}");
        }
        let mut acts = self.say(&words);
        if (!failed.is_empty() || is_unplaced) && acts.is_empty() {
            // Said where it stays, too: the window may close at any moment.
            acts.push(Act::Tell(words));
        }
        acts
    }

    /// An errand came back.
    pub fn ended(&mut self, errand: &Errand, outcome: Outcome, now: Millis) -> Vec<Act> {
        self.now = now;
        self.running = self.running.saturating_sub(1);
        if errand.action == (Action::Lock {}) {
            // A tool that is not open has nothing unlocked. One that is not there either is not spoken of.
            let locked = match outcome {
                Outcome::Taken => Some(Locked::Yes),
                Outcome::NotRunning => self.installed.contains(&errand.tool).then_some(Locked::NotOpen),
                _ => Some(Locked::Unknown),
            };
            if let Some((waiting, ended)) = &mut self.locking {
                *waiting = waiting.saturating_sub(1);
                ended.retain(|(tool, _)| *tool != errand.tool);
                ended.extend(locked.map(|locked| (errand.tool, locked)));
            }
            return self.finish_locking();
        }
        // The user may have gone on to something else meanwhile.
        let close = if errand.page == self.page { self.close_if_open() } else { Vec::new() };
        let name = errand.tool.name();
        let is_capture = matches!(errand.action, Action::Capture(_));
        let words = match outcome {
            Outcome::Taken if is_capture => "已送進筆記的收件匣".into(),
            Outcome::Taken => return close,
            Outcome::OnlyOpened if matches!(errand.action, Action::Show {} | Action::QuickNote {}) => {
                return close;
            }
            Outcome::OnlyOpened => {
                let mut acts = close;
                acts.push(Act::Tell(format!("已開啟 {name}，但這一版還不能接收內容")));
                return acts;
            }
            Outcome::NotRunning => format!("{name} 已經關閉，請再找一次"),
            Outcome::Refused(words) if shown(&words).is_empty() => format!("{name} 沒有接受這個要求"),
            Outcome::Refused(words) => format!("{name}：{}", shown(&words)),
            Outcome::NoAnswer => format!("{name} 沒有回應，請到它的視窗確認"),
            Outcome::TooLarge => format!("內容太大，送不進 {name}"),
            Outcome::CannotStart => format!("無法開啟 {name}，請到設定檢查它的位置"),
        };
        self.say(&words)
    }

    fn close_if_open(&self) -> Vec<Act> {
        self.is_open.then_some(Act::Close).into_iter().collect()
    }

    /// Says something in the window, or where it is seen while the window is closed.
    pub fn say(&mut self, words: &str) -> Vec<Act> {
        if self.is_open {
            self.notice =
                Some(Notice { words: words.into(), until: self.now + NOTICE, awaiting_display: true, unpin: None });
            Vec::new()
        } else {
            vec![Act::Tell(words.into())]
        }
    }

    /// A dialog or a write can take longer than the notice lasts. Count from the first refresh after it.
    pub fn notice_shown(&mut self, now: Millis) {
        if let Some(notice) = self.notice.as_mut().filter(|notice| notice.awaiting_display) {
            notice.until = now + NOTICE;
            notice.awaiting_display = false;
        }
    }

    pub fn pins_not_saved(&mut self) -> Vec<Act> {
        self.say("釘選變更未儲存，重新啟動後可能恢復原來的釘選")
    }

    // The search.

    pub fn notes_text(&self) -> Option<&str> {
        let text = self.search.text();
        (self.is_open && self.mode == Mode::Search && !text.is_empty()).then_some(text)
    }

    pub fn answered(&mut self, source: Source, number: u64, reply: Reply, now: Millis) {
        self.unasked(now, |hub| {
            hub.search.answer(source, number, reply);
            hub.refresh();
        });
    }

    /// Everything that is due. To be called at `next_time`.
    pub fn tick(&mut self, now: Millis) -> Vec<Act> {
        self.notice.take_if(|notice| now >= notice.until);
        let is_gone = self.unasked(now, |hub| {
            let is_gone = hub.history.expire(now);
            if hub.is_open {
                hub.search.drop_late(now);
                hub.refresh();
            }
            is_gone
        });
        if !self.is_open {
            return Vec::new();
        }
        let forget = is_gone.then_some(Act::Forget);
        let asks = self.search.asks(now);
        let notes = self.search.next_query(self.notes_number).and_then(|(number, due)| {
            if self.mode != Mode::Search || now < due {
                return None;
            }
            self.notes_number = number;
            Some(Act::ShowNotes)
        });
        forget.into_iter().chain(asks.into_iter().map(Act::Ask)).chain(notes).collect()
    }

    pub fn next_time(&self, now: Millis) -> Option<Millis> {
        let notice = self.notice.as_ref().map(|notice| notice.until);
        let mut times = vec![self.history.next_expiry(), notice];
        if self.is_open && self.mode == Mode::Search {
            times.push(self.search.next_time(now));
            times.push(self.search.next_query(self.notes_number).map(|(_, due)| due));
        }
        if self.is_open && self.mode == Mode::Clipboard {
            // The seconds that are left of a secret, and otherwise the minutes that have passed.
            let has_secret = self.history.items().any(|item| item.is_secret());
            times.push(Some(now + if has_secret { 1000 } else { 30_000 }));
        }
        times.into_iter().flatten().min()
    }

    // The clipboard.

    /// `state` is the number of the clipboard that this was on.
    pub fn copied(&mut self, content: Content, program: Option<String>, state: u32, now: Millis) -> Vec<Act> {
        self.received(content, program, false, state, now)
    }

    /// An external copy may have requested local use only, independently of the history flag.
    pub fn received(
        &mut self,
        content: Content,
        program: Option<String>,
        local_only: bool,
        state: u32,
        now: Millis,
    ) -> Vec<Act> {
        self.now = now;
        let is_locked_away = self.locked_all.is_after(state, now)
            || (self.locked_session.is_after(state, now)
                && matches!(&content, Content::Text(text) if looks_secret(text)));
        if !self.records() || is_locked_away {
            return Vec::new();
        }
        self.unasked(now, |hub| {
            hub.was_too_large = hub.history.add_from(content, program, local_only, now) == Err(Skipped::TooLarge);
            hub.refresh_clipboard();
        });
        self.forget_dropped()
    }

    /// What was drawn of entries that are gone is forgotten. A closed window has nothing drawn.
    fn forget_dropped(&mut self) -> Vec<Act> {
        let is_gone = self.history.take_dropped();
        (is_gone && self.is_open).then_some(Act::Forget).into_iter().collect()
    }

    pub fn skipped(&mut self, why: Skipped) {
        self.was_too_large = why == Skipped::TooLarge;
        self.refresh_clipboard();
    }

    fn refresh_clipboard(&mut self) {
        if self.is_open && self.mode == Mode::Clipboard {
            self.refresh();
        }
    }

    /// Windows was locked. `state` is the number of the clipboard now.
    pub fn session_locked(&mut self, state: u32, now: Millis) -> Vec<Act> {
        self.now = now;
        self.locked_session.set(state, now);
        self.history.clear_secrets();
        self.refresh();
        let mut acts = self.close_if_open();
        acts.push(Act::Forget);
        acts.extend((state == 0).then(|| Act::Tell(UNPLACED_WORDS.into())));
        acts
    }

    /// Enter did not come up, so nothing is pasted: it would come again in the window that is pasted into.
    pub fn enter_stayed_down(&mut self) -> Vec<Act> {
        let mut acts = self.closed();
        acts.extend(self.say("已複製。請放開 Enter，再到要貼上的視窗按 Ctrl+V"));
        acts
    }

    fn hand_out(&mut self, press: Press) -> Vec<Act> {
        let (content, privacy) = match self.chosen() {
            Some(Entry::Copy(id)) => match self.history.get(*id) {
                Some(item) => (item.content.clone(), item.privacy),
                None => return Vec::new(),
            },
            Some(Entry::Pin(at)) => match self.pin(*at) {
                Some(text) if self.pin_is_covered(*at) => (Content::Text(text.clone()), Privacy::Secret),
                // FHP1 stores text only. A pinned copy cannot safely opt back into cloud sync.
                Some(text) => (Content::Text(text.clone()), Privacy::LocalOnly),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        let content = match content {
            Content::Files(files) if press == Press::ShiftEnter => Content::Text(Zeroizing::new(files.join("\r\n"))),
            content => content,
        };
        if press == Press::CtrlEnter {
            vec![Act::Copy { content, privacy }]
        } else {
            vec![Act::Paste { content, privacy }]
        }
    }

    fn delete(&mut self) -> Vec<Act> {
        match self.chosen().cloned() {
            Some(Entry::Copy(id)) => {
                self.history.remove(id);
                self.refresh();
                vec![Act::Forget]
            }
            Some(Entry::Pin(_)) => self.say("要刪除釘選的內容，請按 Ctrl P 取消釘選"),
            Some(Entry::Setting(setting)) => self.reset(setting),
            _ => Vec::new(),
        }
    }

    fn cancel_unpin(&mut self) {
        self.notice.take_if(|notice| notice.unpin.is_some());
    }

    fn pin_or_not(&mut self) -> Vec<Act> {
        if self.mode != Mode::Clipboard {
            return Vec::new();
        }
        let entry = self.chosen().cloned();
        if let Some(Entry::Pin(at)) = entry {
            let confirmed = self.notice.as_ref().is_some_and(|n| n.unpin == Some(at) && self.now < n.until);
            if self.pin_is_covered(at) && !confirmed {
                self.notice = Some(Notice {
                    words: "取消後 30 秒清除。再按 Ctrl P 確認".into(),
                    until: self.now + NOTICE,
                    // Confirmation always counts from the first key press.
                    awaiting_display: false,
                    unpin: Some(at),
                });
                return Vec::new();
            }
        }
        self.cancel_unpin();
        let Some(pins) = &mut self.pins else {
            return self.say("釘選檔讀不出來，請到設定處理");
        };
        // Where an unpinned text went back to.
        let mut back = None;
        let result = match entry {
            Some(Entry::Pin(at)) => {
                let Some(text) = pins.texts().get(at) else { return Vec::new() };
                // It may be the only copy there is, so it goes back to where it came from, or stays a pin.
                let Ok(id) = self.history.add_from(Content::Text(text.clone()), None, true, self.now) else {
                    return self.say("放不回清單，沒有取消釘選");
                };
                back = Some(id);
                pins.remove(at);
                Ok(match self.history.get(id) {
                    Some(item) if item.is_secret() => "已取消釘選。看起來像密碼，30 秒後會從清單清除",
                    _ => "已取消釘選，8 小時內還留在上面的清單",
                })
            }
            Some(Entry::Copy(id)) => match self.history.get(id) {
                Some(item) => pins.add(item).map(|()| "已釘選，會加密存檔"),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        match result {
            Ok(words) => {
                self.refresh();
                // The choice goes with the text, so that Enter does not paste another one.
                let at = back.and_then(|id| self.rows.position_of(|entry| *entry == Entry::Copy(id)));
                if let Some(at) = at {
                    self.list.select(at, &self.rows);
                }
                let mut acts = vec![Act::SavePins];
                acts.extend(self.forget_dropped());
                acts.extend(self.say(words));
                acts
            }
            Err(why) => self.say(match why {
                NotPinned::Secret => "看起來像密碼的內容不能釘選",
                NotPinned::NotText => "只能釘選文字",
                NotPinned::TooLarge => "超過 64 KB 的文字不能釘選",
                NotPinned::Full => "已經釘選 100 筆，請先取消幾筆",
            }),
        }
    }

    fn send_to_notes(&mut self) -> Vec<Act> {
        if self.running > 0 {
            return Vec::new();
        }
        let mut capture = capture_from("剪貼簿");
        match self.preview() {
            Preview::Nothing => return Vec::new(),
            Preview::Secret | Preview::CoveredPin => return self.say("看起來像密碼的內容不會送進筆記"),
            Preview::Text(text) => capture.text = Some(text.into()),
            Preview::Files(files) => {
                let file = |path: &String| FileRef { path: path.clone(), ..FileRef::default() };
                capture.files = Some(files.iter().map(file).collect());
            }
            Preview::Image(_, image) => match image_for_note(image) {
                Ok(image) => capture.image = Some(image),
                Err(words) => return self.say(words),
            },
        }
        self.run(Program::FastNotes, Action::Capture(capture), true)
    }

    /// Sends a finished screenshot.
    pub fn send_shot(&mut self, image: &Image, now: Millis) -> Result<Errand, &'static str> {
        self.now = now;
        if !self.installed.contains(&Program::FastNotes) {
            return Err("找不到 FastNotes，請先存檔再到設定指定位置");
        }
        let capture = Capture { image: Some(image_for_note(image)?), ..capture_from("截圖") };
        Ok(self.errand(Program::FastNotes, Action::Capture(capture), true))
    }

    // The settings.

    fn change(&mut self, setting: Setting) -> Vec<Act> {
        match setting {
            Setting::Key(slot) => {
                self.recording = Some(slot);
                self.notice = None;
                self.refresh();
                vec![Act::Hotkeys]
            }
            Setting::Records => self.set_records(!self.settings.records),
            Setting::RetryRecords if self.watcher_failed && self.settings.records => vec![Act::RetryWatcher],
            Setting::RetryRecords => Vec::new(),
            Setting::Autostart => vec![Act::Autostart(!self.is_autostart)],
            Setting::StartMenu => {
                // Not while it is being looked at or changed. When that could not be told, a press asks for the entry.
                let before = match self.start_menu {
                    StartMenu::Busy(_) => return Vec::new(),
                    StartMenu::Known(before) => before,
                };
                self.start_menu = StartMenu::Busy(before);
                self.refresh();
                let is_on = before != Some(true);
                // Saved before the entry is changed: should this program end in between, the next start does not go
                // against the wish.
                self.start_menu_before = std::mem::replace(&mut self.settings.start_menu, is_on);
                let mut acts = vec![Act::StartMenu(is_on)];
                if self.start_menu_before != is_on {
                    acts.insert(0, Act::Save);
                }
                acts
            }
            Setting::AddNever if self.settings.exclusions_full() => self.say("不記錄的程式已達上限，請先移除一項"),
            Setting::AddNever => {
                self.is_adding = true;
                self.text.clear();
                self.notice = None;
                vec![Act::SetText(String::new())]
            }
            Setting::Never(_) => Vec::new(),
            Setting::RenewPins => vec![Act::RenewPins],
            Setting::Tool(tool) => vec![Act::Locate(tool)],
            Setting::Setup | Setting::Update(_) => self.open_setup(),
        }
    }

    fn open_setup(&mut self) -> Vec<Act> {
        if self.updates == Updates::NoSetup {
            return self.say("找不到 FastSetup。它要放在 FastHub 旁邊的資料夾。");
        }
        // Nothing is started twice because of an impatient second Enter.
        if self.opening_setup.is_some() {
            return Vec::new();
        }
        self.opening_setup = Some(self.page);
        self.notice = None;
        vec![Act::OpenSetup]
    }

    /// Whether FastSetup could be started.
    pub fn setup_opened(&mut self, is_started: bool, now: Millis) -> Vec<Act> {
        self.now = now;
        let Some(page) = self.opening_setup.take() else { return Vec::new() };
        if !is_started {
            return self.say("無法開啟 FastSetup");
        }
        // The user may have gone on to something else meanwhile.
        if page == self.page {
            self.close_if_open()
        } else {
            Vec::new()
        }
    }

    /// What the start menu holds now; `is_there` is None when that could not be told or done. `asked` is what the user
    /// wanted, and None for the look at the start, which says nothing.
    pub fn start_menu_is(&mut self, asked: Option<bool>, is_there: Option<bool>, now: Millis) -> Vec<Act> {
        self.now = now;
        // When it cannot be told after a wish, the state from before is shown.
        let (StartMenu::Busy(before) | StartMenu::Known(before)) = self.start_menu;
        self.start_menu = StartMenu::Known(is_there.or(asked.and(before)));
        self.refresh();
        if asked.is_none_or(|is_on| is_there == Some(is_on)) {
            return Vec::new();
        }
        let mut acts = self.say("Windows 不允許變更這項設定");
        // The wish was saved when it was made, so what was there before is saved again.
        if self.settings.start_menu != self.start_menu_before {
            self.settings.start_menu = self.start_menu_before;
            acts.insert(0, Act::Save);
        }
        acts
    }

    /// A listener failure and the user's recording preference are separate.
    pub fn watcher_failed(&mut self, failed: bool) {
        let failed = failed && self.settings.records;
        if self.watcher_failed != failed {
            self.watcher_failed = failed;
            self.refresh();
        }
    }

    pub fn records(&self) -> bool {
        self.settings.records && !self.watcher_failed
    }

    pub fn set_records(&mut self, is_on: bool) -> Vec<Act> {
        self.settings.records = is_on;
        self.watcher_failed = false;
        self.is_reset = false;
        self.refresh();
        vec![Act::Save]
    }

    fn reset(&mut self, setting: Setting) -> Vec<Act> {
        match setting {
            Setting::Key(Slot::Clipboard) => self.settings.clipboard = None,
            Setting::Key(Slot::Capture) => self.settings.capture = None,
            Setting::Never(name) => self.settings.never_from.retain(|known| *known != name),
            Setting::Tool(tool) => drop(self.settings.tools.remove(tool.name())),
            _ => return Vec::new(),
        }
        self.refresh();
        vec![Act::Save, Act::Hotkeys]
    }

    /// Keys were pressed while a new combination is being chosen.
    pub fn record(&mut self, hotkey: Hotkey, now: Millis) -> Vec<Act> {
        self.now = now;
        let Some(slot) = self.recording else { return Vec::new() };
        if let Err(words) = hotkey.check() {
            return self.say(words);
        }
        if SLOTS.into_iter().any(|other| other != slot && self.hotkey(other) == Some(hotkey)) {
            return self.say("這組按鍵已經用在另一個功能");
        }
        match slot {
            Slot::Search => self.settings.search = hotkey,
            Slot::Clipboard => self.settings.clipboard = Some(hotkey),
            Slot::Capture => self.settings.capture = Some(hotkey),
        }
        self.recording = None;
        self.refresh();
        let mut acts = vec![Act::Save, Act::Hotkeys];
        let words = match hotkey.taken_from() {
            Some(what) => format!("已設定。注意：{what}也用這組按鍵，之後在那裡會失效"),
            None => format!("已設定為 {}", hotkey.label()),
        };
        acts.extend(self.say(&words));
        acts
    }

    fn press_while_adding(&mut self, press: Press) -> Vec<Act> {
        match press {
            Press::Escape => {
                (self.is_adding, self.notice) = (false, None);
                self.text.clear();
                vec![Act::SetText(String::new())]
            }
            Press::Enter if self.settings.add_program(&self.text) => {
                self.is_adding = false;
                let name = std::mem::take(&mut self.text);
                self.refresh();
                let mut acts = vec![Act::SetText(String::new()), Act::Save];
                acts.extend(self.say(&format!("從 {} 複製的內容不會再記錄", name.trim())));
                acts
            }
            Press::Enter => self.say("請輸入還沒加入的程式檔名，以 .exe 結尾，不含資料夾"),
            _ => Vec::new(),
        }
    }

    /// The user has shown where a tool is.
    pub fn located(&mut self, tool: Program, path: String) -> Vec<Act> {
        if !is_tool_path(&path) {
            return self.say("請選這台電腦磁碟上的 .exe 檔");
        }
        self.settings.tools.insert(tool.name(), path);
        self.refresh();
        vec![Act::Save]
    }

    // The rows.

    /// Makes the rows anew. The choice stays on its entry.
    fn refresh(&mut self) {
        self.rows = Rows::default();
        match self.mode {
            Mode::Search => self.search_rows(),
            Mode::Clipboard => self.clipboard_rows(),
            Mode::Settings => self.settings_rows(),
        }
        if self.mode == Mode::Search {
            self.list.set_empty(if self.search.text().is_empty() { "" } else { "沒有找到" }, None);
        } else if self.mode == Mode::Clipboard {
            self.list.set_empty(if self.text.is_empty() { "還沒有複製過的內容" } else { "沒有找到" }, None);
        }
        self.list.update(&self.rows);
        let chosen = self.search.chosen().filter(|_| self.mode == Mode::Search);
        let at = chosen
            .and_then(|line| self.rows.position_of(|entry| matches!(entry, Entry::Line(other) if other.is_same(line))));
        if let Some(at) = at.filter(|at| self.list.selected() != Some(*at)) {
            self.list.select(at, &self.rows);
        }
    }

    fn search_rows(&mut self) {
        let text = self.search.text().to_owned();
        let mut last = "";
        for line in self.search.lines() {
            let (heading, row) = match &line {
                Line::Command(command, name) => ("指令", self.command_row(*command, name)),
                Line::Item(source, item) => {
                    let time = item.modified.as_deref().and_then(Time::from_text);
                    let time = time.map(|time| (self.local)(time).label(&self.today));
                    let about: Vec<_> = item.folder.iter().cloned().chain(time).collect();
                    let icon = if item.is_folder { Icon::Folder } else { Icon::File };
                    let row = Row::new(&item.name).trailing(about.join("　")).middle().sensitive();
                    let row = row.matched(found(&item.name, &text));
                    match source {
                        Source::Files => ("檔案", row.icon(icon)),
                        Source::Hosts => ("主機", row.icon(Icon::Monitor).detail("只選取，不會連線")),
                    }
                }
                Line::FindIn(tool) => {
                    let place = match tool {
                        Program::FastPdf => " PDF 內文",
                        Program::FastRemote => " FastRemote ",
                        _ => "檔案內容",
                    };
                    (
                        "繼續找",
                        Row::new(format!("在{place}中找「{text}」")).trailing(tool.name()).icon(Icon::Text).sensitive(),
                    )
                }
            };
            if heading != last {
                self.rows.heading(heading);
                last = heading;
            }
            self.rows.add(Entry::Line(line), row);
        }
        for source in [Source::Files, Source::Hosts] {
            if self.search.is_late(source, self.now) {
                // Said once, as the last row; it cannot be chosen.
                self.rows.heading(match source {
                    Source::Files => "FastFiles 沒有回應",
                    Source::Hosts => "FastRemote 沒有回應",
                });
            }
        }
    }

    fn command_row(&self, command: Command, name: &str) -> Row {
        let (keys, slot) = match command {
            Command::Clipboard => ("F1", Some(Slot::Clipboard)),
            Command::Capture => ("F2", Some(Slot::Capture)),
            Command::Note => ("F3", None),
            _ => ("", None),
        };
        let own = slot.and_then(|slot| self.hotkey(slot)).map(|hotkey| hotkey.label());
        let row = Row::new(name).trailing(own.unwrap_or(keys.into())).matched(found(name, self.search.text()));
        let row = row.icon(match command {
            Command::Clipboard => Icon::Clipboard,
            Command::Capture => Icon::Capture,
            Command::Note => Icon::Pencil,
            Command::LockAll | Command::OpenVault => Icon::Lock,
            Command::Settings => Icon::Settings,
            Command::Updates => Icon::Info,
        });
        match command {
            Command::LockAll => row.detail("清空剪貼簿清單，並鎖定筆記與保險箱"),
            Command::OpenVault => row.detail("FastVault"),
            Command::Note => row.detail("FastNotes"),
            Command::Updates => row.detail("FastSetup"),
            _ => row,
        }
    }

    fn clipboard_rows(&mut self) {
        let text = lower(self.text.trim());
        let row_of = |item: &Item| {
            let row = Row::new(item.preview()).sensitive();
            let row = row.icon(match item.content {
                Content::Text(_) => Icon::Text,
                Content::Files(_) => Icon::File,
                Content::Image(_) => Icon::Image,
            });
            if item.is_secret() {
                let left = item.expires_at().saturating_sub(self.now).div_ceil(1000);
                return row.icon(Icon::Lock).trailing(format!("看起來像密碼，{left} 秒後清除"));
            }
            let program = item.program.as_deref().map(|name| shown(name.rsplit_once('.').map_or(name, |n| n.0)));
            let about: Vec<_> = program.into_iter().chain([ago(self.now.saturating_sub(item.copied_at()))]).collect();
            row.trailing(about.join("　")).matched(found(&item.preview(), &text))
        };
        let copies: Vec<_> = self.history.find(&text).map(|item| (item.id, row_of(item))).collect();
        let pins = self.pins.iter().flat_map(|pins| pins.texts().iter().enumerate());
        let pins: Vec<_> = pins
            .filter(|(at, pin)| text.is_empty() || (!self.pin_is_covered(*at) && lower(pin).contains(text.as_str())))
            .map(|(at, pin)| {
                if self.pin_is_covered(at) {
                    let row = Row::new("••••••••").icon(Icon::Lock).trailing("取消釘選後 30 秒清除").sensitive();
                    return (at, pin, row);
                }
                let name = shown(pin);
                let matched = found(&name, &text);
                let row = Row::new(name).matched(matched).icon(Icon::Pin).trailing("加密存檔").sensitive();
                (at, pin, row)
            })
            .collect();
        if !copies.is_empty() {
            self.rows.heading("複製過的內容");
            copies.into_iter().for_each(|(id, row)| self.rows.add(Entry::Copy(id), row));
        }
        if !pins.is_empty() {
            self.rows.heading("已釘選");
            pins.into_iter().for_each(|(at, pin, row)| self.rows.add_pin(at, pin, row));
        }
    }

    fn setup_rows(&self, rows: &mut Rows) {
        rows.heading("安裝與更新");
        let words = match &self.updates {
            Updates::Unknown => String::new(),
            Updates::Looking => "正在查看…".into(),
            Updates::NoSetup => "沒有找到".into(),
            Updates::Unasked => "沒有自動查看".into(),
            Updates::NoFolder => "還沒選資料夾".into(),
            Updates::Unreadable => "讀不到資料夾".into(),
            Updates::Failed => "無法查看".into(),
            Updates::Known(updates) if updates.is_empty() => "沒有更新".into(),
            Updates::Known(updates) => format!("{} 項更新", updates.len()),
            Updates::Late => "查看太久，請直接開啟".into(),
            Updates::Unclear(count) => format!("{count} 個工具的安裝狀態不明"),
            Updates::Unusable(count) => format!("{count} 個發佈檔無法使用"),
        };
        let row = Row::new("安裝與更新").trailing(words);
        let row = match self.updates {
            Updates::Unclear(_) => row.detail("按下開啟 FastSetup 修復"),
            Updates::Unasked => row.detail("按下開啟 FastSetup 查看"),
            _ => row,
        };
        rows.add(Entry::Setting(Setting::Setup), row);
        if let Updates::Known(updates) = &self.updates {
            for update in updates {
                // Without a version that is there, it was not finished or is unclear.
                let (detail, words) = match &update.from {
                    Some(from) => (format!("{from} → {}", update.to), "可更新"),
                    None => (format!("重裝 {}", update.to), "需重新安裝"),
                };
                let row = Row::new(update.name).detail(detail).trailing(words).icon(Icon::Info);
                rows.add(Entry::Setting(Setting::Update(update.name)), row);
            }
        }
    }

    fn settings_rows(&mut self) {
        let on_or_off = |is_on| if is_on { "開" } else { "關" };
        let mut rows = Rows::default();
        let add = |rows: &mut Rows, setting, row| rows.add(Entry::Setting(setting), row);
        if self.has_setup {
            self.setup_rows(&mut rows);
        }
        rows.heading("快速鍵，在任何程式都有效");
        for (slot, name) in [(Slot::Search, "搜尋"), (Slot::Clipboard, "剪貼簿"), (Slot::Capture, "截圖")] {
            let hotkey = self.hotkey(slot);
            let row = Row::new(name).trailing(match hotkey {
                _ if self.recording == Some(slot) => "請按下新的組合鍵".into(),
                Some(hotkey) => hotkey.label(),
                None => NO_KEY.into(),
            });
            let row = match hotkey.map(|hotkey| hotkey.taken_from()) {
                Some(_) if self.refused.contains(&slot) => row.icon(Icon::Warning).detail("被另一個程式占用，沒有作用"),
                Some(Some(what)) => row.icon(Icon::Warning).detail(format!("會搶走：{what}")),
                _ => row,
            };
            add(&mut rows, Setting::Key(slot), row);
        }
        rows.heading("剪貼簿");
        let row = Row::new("記錄複製的內容").trailing(on_or_off(self.settings.records));
        let row = match self.is_reset {
            _ if self.watcher_failed => row.icon(Icon::Warning).detail("監看失敗，未記錄。按下關閉設定"),
            true => row.icon(Icon::Warning).detail("設定遺失或無法讀取，已暫停記錄"),
            false => row.detail("只在記憶體，最多 200 筆"),
        };
        add(&mut rows, Setting::Records, row);
        if self.watcher_failed {
            add(&mut rows, Setting::RetryRecords, Row::new("重試剪貼簿監看").icon(Icon::Warning));
        }
        if self.pins.is_none() {
            let row = Row::new("重新開始釘選").detail("現有的釘選檔讀不出來，會改名保留").icon(Icon::Warning);
            add(&mut rows, Setting::RenewPins, row);
        }
        for name in &self.settings.never_from {
            add(&mut rows, Setting::Never(name.clone()), Row::new(name).trailing("不記錄"));
        }
        let row = Row::new("新增不記錄的程式").icon(Icon::Plus).detail("密碼管理與遠端桌面程式本來就不記錄");
        add(&mut rows, Setting::AddNever, row);
        rows.heading("一般");
        let row = Row::new("登入 Windows 時啟動").trailing(on_or_off(self.is_autostart));
        add(&mut rows, Setting::Autostart, row);
        let row = Row::new("顯示在開始功能表");
        let row = match self.start_menu {
            StartMenu::Busy(_) => row.trailing("處理中"),
            StartMenu::Known(Some(is_on)) => row.trailing(on_or_off(is_on)),
            StartMenu::Known(None) => row.trailing("無法確認").detail("按下會加入開始功能表"),
        };
        add(&mut rows, Setting::StartMenu, row);
        rows.heading("工具的位置");
        for tool in TOOLS {
            let row = Row::new(tool.name()).middle();
            let row = match self.settings.tools.get(tool.name()) {
                Some(path) => row.detail(shown(path)),
                None => row,
            };
            let is_there = self.installed.contains(&tool);
            add(&mut rows, Setting::Tool(tool), row.trailing(if is_there { "已找到" } else { "沒有找到" }));
        }
        self.rows = rows;
    }
}

fn image_for_note(image: &Image) -> Result<fast_protocol::Image, &'static str> {
    // Four bytes per pixel on the wire, before the JSON envelope. The protocol checks the final size.
    if image.width() * image.height() >= fast_protocol::MOST_WITH_CAPTURE / 4 {
        return Err("圖片太大，請改用較小的範圍或另存圖片");
    }
    Ok(image.to_message())
}

fn capture_from(title: &str) -> Capture {
    let source =
        fast_protocol::Source { program: Program::FastHub.name().into(), title: Some(title.into()), path: None };
    Capture { source, text: None, image: None, files: None }
}

/// Where the text stands in a name, in upper or lower case. Only for marking it.
fn found(name: &str, text: &str) -> Vec<std::ops::Range<usize>> {
    let wanted: Vec<char> = text.to_lowercase().chars().collect();
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq([b]);
    let at = (0..chars.len())
        .find(|at| wanted.iter().enumerate().all(|(n, b)| chars.get(at + n).is_some_and(|(_, a)| same(*a, *b))));
    let end = |at: usize| chars.get(at + wanted.len()).map_or(name.len(), |(byte, _)| *byte);
    at.filter(|_| !wanted.is_empty()).map(|at| chars[at].0..end(at)).into_iter().collect()
}
