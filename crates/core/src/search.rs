//! One search box for several tools. This only decides whom to ask, when, and what to show; the asking itself
//! happens elsewhere. Nothing is indexed or written down.
//!
//! There is no source for the password safe, so its entries cannot appear here even by mistake.
use fast_protocol::{Answer, Code, Program};

use crate::{text::shown, Millis};

/// Rest after the last key before anyone is asked.
const PAUSE: Millis = 60;
/// After this a tool counts as not answering. An answer that still fits is shown even later.
const PATIENCE: Millis = 1000;
/// The most entries a tool may give.
pub const LIMIT: u64 = 20;
/// Lines every group gets before the rest is shared out.
const LINES_FOR_ALL: usize = 3;

/// The tools that answer, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Files,
    Hosts,
}

const SOURCES: [Source; 2] = [Source::Files, Source::Hosts];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Clipboard,
    Capture,
    Note,
    LockAll,
    OpenVault,
    Settings,
    Updates,
}

const COMMANDS: [(Command, &str, &[&str]); 7] = [
    (Command::Clipboard, "開啟剪貼簿", &["剪貼簿", "貼上", "clipboard", "paste"]),
    (Command::Capture, "截圖", &["擷取", "螢幕", "capture", "screenshot"]),
    (Command::Note, "記一筆", &["筆記", "note"]),
    (Command::LockAll, "鎖定全部", &["鎖", "lock"]),
    (Command::OpenVault, "開啟保險箱", &["密碼", "密码", "帳號", "password", "vault"]),
    (Command::Settings, "設定", &["设置", "快速鍵", "settings", "options"]),
    (Command::Updates, "安裝與更新", &["更新", "安裝", "移除", "update", "install", "setup"]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Given back to the tool it came from, and to no other.
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    pub folder: Option<String>,
    pub modified: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Items(Vec<Item>),
    /// Switched off by the user, or not known to this version. It is not asked again until the box opens anew.
    Off,
    /// The program is not open. Only its own search is offered.
    NotRunning,
    /// Anything else: no answer, busy, or an answer that is not believed.
    Failed,
}

impl Reply {
    /// Reads an answer to `search`. One wrong entry spoils it all: a tool that breaks the rules is not trusted.
    pub fn from_answer(source: Source, answer: &Answer) -> Self {
        match answer.code {
            Code::TAKEN => {}
            Code::ACTION => return Self::Off,
            _ => return Self::Failed,
        }
        let Some(items) = answer.result.get("items").and_then(|items| items.as_array()) else { return Self::Failed };
        if items.len() as u64 > LIMIT {
            return Self::Failed;
        }
        let Some(items) = items.iter().map(|item| read_item(source, item)).collect::<Option<Vec<_>>>() else {
            return Self::Failed;
        };
        // The choice follows the id, so with the same one twice another entry than the marked one could be opened.
        let is_twice = |(at, item): (usize, &Item)| items[..at].iter().any(|before| before.id == item.id);
        if items.iter().enumerate().any(is_twice) {
            return Self::Failed;
        }
        Self::Items(items)
    }
}

fn read_item(source: Source, item: &serde_json::Value) -> Option<Item> {
    let id = item.get("id")?.as_str()?;
    let is_id = (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let kind = item.get("kind")?.as_str()?;
    let fits = match source {
        Source::Files => kind == "file" || kind == "folder",
        Source::Hosts => kind == "host",
    };
    let name = shown(item.get("name")?.as_str()?);
    if !is_id || !fits || name.is_empty() {
        return None;
    }
    let optional = |field: &str| match item.get(field) {
        None => Some(None),
        Some(value) => value.as_str().map(|text| Some(shown(text))),
    };
    Some(Item {
        id: id.into(),
        name,
        is_folder: kind == "folder",
        folder: optional("folder")?,
        modified: optional("modified")?,
    })
}

/// What stands in one line, and what the choice follows when lines move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Command(Command, &'static str),
    Item(Source, Item),
    /// "Find in this tool", which looks into the files themselves or, for hosts, is not open.
    FindIn(Program),
}

impl Line {
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Item(a, x), Self::Item(b, y)) => a == b && x.id == y.id,
            _ => self == other,
        }
    }
}

/// A question to a tool. It carries the number of the text, so a late answer is recognized.
#[derive(Clone, PartialEq, Eq)]
pub struct Ask {
    pub source: Source,
    pub text: String,
    pub number: u64,
}

/// Without the text, which may be anything the user typed.
impl std::fmt::Debug for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Ask").field("source", &self.source).field("number", &self.number).finish_non_exhaustive()
    }
}

struct Group {
    source: Source,
    /// The text that was asked last, and when. While it is there nothing else is asked, so a tool that hangs
    /// holds up only itself.
    waiting: Option<(u64, Millis)>,
    answered: u64,
    reply: Option<Reply>,
}

pub struct Search {
    /// How many lines the window shows.
    most: usize,
    /// The tools that can go on searching with the same text.
    finders: Vec<Program>,
    /// Whether there is anything to install and update with. Without, the command for it would lead nowhere.
    has_setup: bool,
    text: String,
    /// Goes up with every change of the text.
    number: u64,
    typed_at: Millis,
    groups: [Group; SOURCES.len()],
    /// The marked line. It is always one of those shown, because Enter opens it.
    chosen: Option<Line>,
    /// Whether the mark stays on its entry: once the user has moved it, or a tool has answered the present text.
    /// An entry left from an earlier text is settled only by the user.
    is_settled: bool,
}

impl Search {
    pub fn new(most: usize, finders: Vec<Program>) -> Self {
        let groups = SOURCES.map(|source| Group { source, waiting: None, answered: 0, reply: None });
        let mut search = Self {
            most,
            finders,
            has_setup: false,
            text: String::new(),
            number: 0,
            typed_at: 0,
            groups,
            chosen: None,
            is_settled: false,
        };
        search.choose_again();
        search
    }

    pub fn set_text(&mut self, text: &str, now: Millis) {
        // The format allows 1,000 characters; nobody types that many.
        let text: String = text.trim().chars().take(200).collect();
        if text == self.text {
            return;
        }
        self.text = text;
        self.number += 1;
        self.typed_at = now;
        if self.text.is_empty() {
            self.groups.iter_mut().filter(|group| group.reply != Some(Reply::Off)).for_each(|group| group.reply = None);
        }
        self.is_settled = false;
        self.choose_again();
    }

    /// Other tools to go on searching with. Everything is asked anew, and the numbers go on, so an answer to a
    /// question from before is not taken for one to a later one.
    pub fn set_finders(&mut self, finders: Vec<Program>) {
        self.finders = finders;
        self.number += 1;
        self.groups.iter_mut().for_each(|group| group.reply = None);
        self.is_settled = false;
        self.choose_again();
    }

    /// Nothing is asked anew: only the commands depend on it.
    pub fn set_has_setup(&mut self, has_setup: bool) {
        self.has_setup = has_setup;
        self.choose_again();
    }

    /// When the box closes, or everything is locked. Tools that were switched off are asked again next time.
    pub fn close(&mut self) {
        self.text.clear();
        self.number += 1;
        self.groups.iter_mut().for_each(|group| group.reply = None);
        self.is_settled = false;
        self.choose_again();
    }

    /// The text as it is asked for.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The current query number and its deadline for a panel with its own delivery queue.
    pub fn next_query(&self, last: u64) -> Option<(u64, Millis)> {
        (!self.text.is_empty() && self.number != last).then_some((self.number, self.typed_at + PAUSE))
    }

    /// The questions to send now. Each has to be ended with `answer`, also when it fails.
    pub fn asks(&mut self, now: Millis) -> Vec<Ask> {
        if self.text.is_empty() || now < self.typed_at + PAUSE {
            return Vec::new();
        }
        let (text, number) = (&self.text, self.number);
        self.groups
            .iter_mut()
            .filter(|group| group.waiting.is_none() && group.answered != number && group.reply != Some(Reply::Off))
            .map(|group| {
                group.waiting = Some((number, now));
                Ask { source: group.source, text: text.clone(), number }
            })
            .collect()
    }

    pub fn answer(&mut self, source: Source, number: u64, reply: Reply) {
        let current = self.number;
        let group = self.group_mut(source);
        if group.waiting.take_if(|(asked, _)| *asked == number).is_none() || number != current {
            return;
        }
        group.answered = number;
        group.reply = Some(reply);
        self.choose_again();
        // Not on the last resort: what is found may still come in above it. Nor on an entry of an earlier text.
        self.is_settled |=
            self.chosen.as_ref().is_some_and(|line| !matches!(line, Line::FindIn(_)) && !self.is_stale(line));
    }

    /// Whether Enter may open the marked line. An entry left from an earlier text is not opened, also when the user
    /// has chosen it: its id is only good for the answer that gave it. It can be opened once the tool has answered
    /// the present text, and is dropped when that takes too long.
    pub fn is_ready(&self) -> bool {
        !self.chosen.as_ref().is_some_and(|line| self.is_stale(line))
    }

    /// Whether the tool of this entry has not yet answered the present text.
    fn is_stale(&self, line: &Line) -> bool {
        matches!(line, Line::Item(source, _) if self.group(*source).answered != self.number)
    }

    /// Whether a tool has not answered in time. Its old entries, which belong to an earlier text, are dropped.
    pub fn is_late(&self, source: Source, now: Millis) -> bool {
        self.group(source).waiting.is_some_and(|(_, since)| now >= since + PATIENCE)
    }

    /// To be called when `next_time` has come.
    pub fn drop_late(&mut self, now: Millis) {
        for source in SOURCES {
            if self.is_late(source, now) {
                self.group_mut(source).reply = None;
            }
        }
        self.choose_again();
    }

    /// When `asks` or `drop_late` has something to do next.
    pub fn next_time(&self, now: Millis) -> Option<Millis> {
        let is_open = |group: &&Group| {
            group.waiting.is_none() && group.answered != self.number && group.reply != Some(Reply::Off)
        };
        let pause =
            (!self.text.is_empty() && self.groups.iter().any(|group| is_open(&group))).then_some(self.typed_at + PAUSE);
        let patience = self.groups.iter().filter_map(|group| Some(group.waiting?.1 + PATIENCE)).filter(|at| *at > now);
        pause.into_iter().chain(patience).min()
    }

    /// The lines to show: commands, then files, then hosts, then where to go on. Every group gets three lines before
    /// the first ones may fill the rest, so a host is not pushed out by twenty files.
    pub fn lines(&self) -> Vec<Line> {
        let finders = self.finders.iter().filter(|_| !self.text.is_empty()).map(|tool| Line::FindIn(*tool)).collect();
        let groups = [self.commands(), self.lines_of(Source::Files), self.lines_of(Source::Hosts), finders];
        let mut shares = [0; 4];
        let mut left = self.most;
        for limit in [LINES_FOR_ALL, usize::MAX] {
            for (share, group) in shares.iter_mut().zip(&groups) {
                let more = (group.len().min(limit) - *share).min(left);
                *share += more;
                left -= more;
            }
        }
        groups.into_iter().zip(shares).flat_map(|(group, share)| group.into_iter().take(share)).collect()
    }

    /// The marked line. It stays on the same entry when others come in above it.
    pub fn chosen(&self) -> Option<&Line> {
        self.chosen.as_ref()
    }

    /// Marks a line that is shown.
    pub fn choose(&mut self, line: &Line) {
        if let Some(line) = self.lines().into_iter().find(|shown| shown.is_same(line)) {
            self.chosen = Some(line);
            self.is_settled = true;
        }
    }

    /// After every change: keeps the marked entry when it is settled and still there, otherwise marks the first one.
    fn choose_again(&mut self) {
        let lines = self.lines();
        let kept = self
            .chosen
            .as_ref()
            .filter(|_| self.is_settled)
            .and_then(|chosen| lines.iter().find(|line| line.is_same(chosen)));
        // What takes the place of an entry that is gone was chosen by nobody.
        self.is_settled &= kept.is_some();
        self.chosen = kept.or(lines.first()).cloned();
    }

    /// All of them while nothing is typed.
    fn commands(&self) -> Vec<Line> {
        let text = self.text.to_lowercase();
        let fits =
            |name: &str, words: &[&str]| name.contains(&text) || words.iter().any(|word| word.starts_with(&text));
        COMMANDS
            .iter()
            .filter(|(c, name, words)| (self.has_setup || *c != Command::Updates) && fits(name, words))
            .map(|(c, name, _)| Line::Command(*c, name))
            .collect()
    }

    fn lines_of(&self, source: Source) -> Vec<Line> {
        match &self.group(source).reply {
            Some(Reply::Items(items)) => items.iter().map(|item| Line::Item(source, item.clone())).collect(),
            // Files are always among the finders.
            Some(Reply::NotRunning) if source == Source::Hosts => vec![Line::FindIn(Program::FastRemote)],
            _ => Vec::new(),
        }
    }

    fn group(&self, source: Source) -> &Group {
        &self.groups[source as usize]
    }

    fn group_mut(&mut self, source: Source) -> &mut Group {
        &mut self.groups[source as usize]
    }
}
