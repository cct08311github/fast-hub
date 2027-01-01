//! What the user can set, and the text it is stored as. Nothing here is secret.
use std::collections::BTreeMap;

use fast_protocol::{is_path_accepted, Program};
use serde_json::{json, Value};

/// The tools that can be opened from here.
pub const TOOLS: [Program; 6] = [
    Program::FastFiles,
    Program::FastPdf,
    Program::FastEdit,
    Program::FastNotes,
    Program::FastRemote,
    Program::FastVault,
];

const MOST_PROGRAMS: usize = 100;

/// Keys that work in every program. It always has Ctrl or Alt with one more of the three, except for PrintScreen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The number Windows gives the key.
    pub key: u8,
}

const SPACE: u8 = 0x20;
const PRINT: u8 = 0x2C;
const NAMED: [(u8, &str, &str); 8] = [
    (SPACE, "Space", "空白鍵"),
    (PRINT, "PrintScreen", "PrintScreen"),
    (0x21, "PageUp", "PageUp"),
    (0x22, "PageDown", "PageDown"),
    (0x23, "End", "End"),
    (0x24, "Home", "Home"),
    (0x2D, "Insert", "Insert"),
    (0x13, "Pause", "Pause"),
];

/// What other programs use a combination for. They would lose it.
const TAKEN: [(&str, &str); 9] = [
    ("Ctrl+Alt+V", "Excel 與 Word 的選擇性貼上"),
    ("Ctrl+Shift+V", "貼上純文字"),
    ("Ctrl+Shift+P", "指令清單"),
    ("Ctrl+Shift+T", "復原關閉的頁籤"),
    ("Ctrl+Shift+N", "新增資料夾或無痕視窗"),
    ("Ctrl+Shift+S", "另存新檔"),
    ("Ctrl+Shift+Z", "重做"),
    ("Ctrl+Shift+L", "Excel 的篩選"),
    ("Ctrl+Alt+F", "Word 的註腳"),
];

impl Hotkey {
    /// The only one that is set from the start.
    pub const SEARCH: Self = Self { ctrl: true, alt: true, shift: false, key: SPACE };

    /// Whether it may be taken from all other programs.
    pub fn check(&self) -> Result<(), &'static str> {
        if key_name(self.key, false).is_none() {
            return Err("請用字母、數字、F1 到 F24、空白鍵或 PrintScreen");
        }
        let count = [self.ctrl, self.alt, self.shift].iter().filter(|is_held| **is_held).count();
        if count < 2 && self.key != PRINT {
            return Err("請同時按住 Ctrl、Alt、Shift 其中兩個，才不會搶走其他程式的按鍵");
        }
        Ok(())
    }

    /// What the combination is commonly used for.
    pub fn taken_from(&self) -> Option<&'static str> {
        let text = self.to_text();
        TAKEN.iter().find(|(keys, _)| *keys == text).map(|(_, what)| *what)
    }

    pub fn to_text(&self) -> String {
        self.named(false)
    }

    /// As it is shown.
    pub fn label(&self) -> String {
        self.named(true)
    }

    fn named(&self, is_shown: bool) -> String {
        let held = [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")];
        let held: String = held.iter().filter(|(is_held, _)| *is_held).map(|(_, name)| *name).collect();
        held + &key_name(self.key, is_shown).unwrap_or_default()
    }

    /// None for anything but a text made here that passes `check`.
    pub fn from_text(text: &str) -> Option<Self> {
        let has = |name: &str| text.split('+').any(|part| part == name);
        let last = text.rsplit('+').next()?;
        let key = (1..=u8::MAX).find(|key| key_name(*key, false).as_deref() == Some(last))?;
        let hotkey = Self { ctrl: has("Ctrl"), alt: has("Alt"), shift: has("Shift"), key };
        (hotkey.to_text() == text && hotkey.check().is_ok()).then_some(hotkey)
    }
}

fn key_name(key: u8, is_shown: bool) -> Option<String> {
    match key {
        b'A'..=b'Z' | b'0'..=b'9' => Some(char::from(key).into()),
        0x70..=0x87 => Some(format!("F{}", key - 0x6F)),
        _ => {
            let (_, name, shown) = NAMED.iter().find(|(number, ..)| *number == key)?;
            Some(if is_shown { *shown } else { *name }.into())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub search: Hotkey,
    pub clipboard: Option<Hotkey>,
    pub capture: Option<Hotkey>,
    /// Whether copies are remembered.
    pub records: bool,
    /// Whether the start menu holds an entry for FastHub.
    pub start_menu: bool,
    /// File names of programs whose copies are not remembered, besides those that never are.
    pub never_from: Vec<String>,
    /// Where a tool is that does not lie beside FastHub.
    pub tools: BTreeMap<&'static str, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search: Hotkey::SEARCH,
            clipboard: None,
            capture: None,
            records: true,
            start_menu: true,
            never_from: Vec::new(),
            tools: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Whether the list of programs excluded from clipboard history has reached its limit.
    pub fn exclusions_full(&self) -> bool {
        self.never_from.len() >= MOST_PROGRAMS
    }

    /// Rejects invalid or repeated names and additions to a full list.
    pub fn add_program(&mut self, name: &str) -> bool {
        let name = name.trim();
        let is_new = !self.never_from.iter().any(|known| known.to_lowercase() == name.to_lowercase());
        let is_fine = is_program_name(name) && is_new && !self.exclusions_full();
        if is_fine {
            self.never_from.push(name.into());
        }
        is_fine
    }

    pub fn to_text(&self) -> String {
        let key = |hotkey: &Option<Hotkey>| hotkey.map(|hotkey| hotkey.to_text()).unwrap_or_default();
        let all = json!({
            "search": self.search.to_text(),
            "clipboard": key(&self.clipboard),
            "capture": key(&self.capture),
            "records": self.records,
            "start_menu": self.start_menu,
            "never_from": self.never_from,
            "tools": self.tools,
        });
        format!("{all:#}\n")
    }

    /// None when anything in it is wrong. Then the file is kept for a look, and not half of it used: a list of
    /// programs that are not to be recorded must not vanish without a word.
    pub fn from_text(text: &str) -> Option<Self> {
        let all: Value = serde_json::from_str(text).ok()?;
        let key = |name: &str| match all.get(name)?.as_str()? {
            "" => Some(None),
            text => Hotkey::from_text(text).map(Some),
        };
        let mut settings = Self {
            search: key("search")??,
            clipboard: key("clipboard")?,
            capture: key("capture")?,
            records: all.get("records")?.as_bool()?,
            // Settings from before there was this one do not have it.
            start_menu: match all.get("start_menu") {
                None => true,
                Some(value) => value.as_bool()?,
            },
            ..Self::default()
        };
        for name in all.get("never_from")?.as_array()? {
            if !settings.add_program(name.as_str()?) {
                return None;
            }
        }
        for (name, path) in all.get("tools")?.as_object()? {
            let tool = TOOLS.iter().find(|tool| tool.name() == name)?;
            let path = path.as_str().filter(|path| is_tool_path(path))?;
            settings.tools.insert(tool.name(), path.into());
        }
        Some(settings)
    }
}

/// A program on a drive of this computer. Nothing is started from a server only because a setting says so.
pub fn is_tool_path(path: &str) -> bool {
    is_path_accepted(path) && !path.starts_with('\\') && path.to_ascii_lowercase().ends_with(".exe")
}

fn is_program_name(name: &str) -> bool {
    let is_part = !name.contains(['\\', '/']) && is_path_accepted(&format!(r"C:\{name}"));
    is_part && name.len() > 4 && name.to_ascii_lowercase().ends_with(".exe")
}
