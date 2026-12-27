//! Everything the window shows, as a state machine without input or output. The window draws it and carries out the
//! [`Act`]s.
use crate::{Installed, Kind, Look, Offer, Product, Refusal, Version};

/// The most lines of a report that are shown.
const MOST_REPORT_LINES: usize = 8;
/// The longest file name that is shown whole, and how much of the end of a longer one stays, because the end tells
/// what kind of file it is.
const LONGEST_NAME: usize = 60;
const NAME_TAIL: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Dim,
    Good,
    Warning,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub product: Product,
    pub about: &'static str,
    pub state: String,
    pub tone: Tone,
    pub can_choose: bool,
    pub is_chosen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Folder,
    /// Look again.
    Again,
    Remove,
    Cancel,
    Main,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub words: String,
    pub is_enabled: bool,
    pub is_shown: bool,
    pub is_danger: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Look,
    ChooseFolder,
    Install(Vec<Product>),
    Remove(Product),
    StopCopying,
    Open(Product),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Looking,
    Ready,
    Copying,
    Raised,
    AskingToRemove(Product),
}

/// How an installation or a removal ended.
#[derive(Debug)]
pub struct Ended {
    /// Everything that was asked for was done.
    pub is_done: bool,
    /// What is shown when not everything was done: a report line for each program, or what went wrong.
    pub text: String,
}

/// The kind of an offer, without what it carries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Alone,
    New,
    Update,
    Repair,
    Finish,
    NoArchive,
    /// What is installed is newer than what lies in the folder.
    Newer,
    Refused,
}

struct Row {
    product: Product,
    installed: Option<Installed>,
    offered: Option<Version>,
    what: What,
    state: String,
    tone: Tone,
    is_chosen: bool,
}

impl Row {
    fn can_choose(&self) -> bool {
        matches!(self.what, What::New | What::Update | What::Repair | What::Finish)
    }

    /// What cannot be told is never taken as "not installed".
    fn is_installed(&self) -> bool {
        self.installed != Some(Installed::No)
    }
}

/// What the user chose, kept as long as the same is offered.
struct Choice {
    product: Product,
    what: What,
    offered: Option<Version>,
    is_chosen: bool,
}

impl Choice {
    /// The row as it is now.
    fn of(row: &Row) -> Self {
        let Row { product, what, offered, is_chosen, .. } = *row;
        Self { product, what, offered, is_chosen }
    }
}

/// What is said instead of the usual sentence, until the user does the next thing.
enum Notice {
    Said(String, Tone),
    Running(Vec<Product>),
}

pub struct Panel {
    root: String,
    folder: Option<String>,
    stage: Stage,
    rows: Vec<Row>,
    lines: Vec<Line>,
    selected: Option<usize>,
    choices: Vec<Choice>,
    /// Whether any look found a tool installed, or could not tell.
    has_seen_installed: bool,
    running: Vec<Product>,
    /// How many releases cannot be used, and what is said about the first.
    unusable: Option<String>,
    unreadable: Option<String>,
    notice: Option<Notice>,
    /// What was asked for last: installed or removed.
    asked: Vec<Product>,
    is_removing: bool,
    is_stopping: bool,
    copying: Option<(Product, usize, usize)>,
    status: (String, Tone),
}

impl Panel {
    /// `root` is the folder that holds the programs. The first look is under way.
    pub fn new(root: String) -> Self {
        let mut panel = Self {
            root: clean(&root),
            folder: None,
            stage: Stage::Looking,
            rows: Vec::new(),
            lines: Vec::new(),
            selected: None,
            choices: Vec::new(),
            has_seen_installed: false,
            running: Vec::new(),
            unusable: None,
            unreadable: None,
            notice: None,
            asked: Vec::new(),
            is_removing: false,
            is_stopping: false,
            copying: None,
            status: (String::new(), Tone::Plain),
        };
        panel.show();
        panel
    }

    /// The folder with the releases, as it may be shown.
    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    /// Only the text to show; the caller keeps the path, and looks into it next. Says whether the folder was taken: not
    /// while something is installed or removed.
    pub fn set_folder(&mut self, folder: Option<String>) -> bool {
        if matches!(self.stage, Stage::Copying | Stage::Raised) {
            return false;
        }
        self.folder = folder.map(|folder| clean(&folder));
        self.stage = Stage::Looking;
        self.notice = None;
        self.show();
        true
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn status(&self) -> (&str, Tone) {
        (&self.status.0, self.status.1)
    }

    /// What a look found. `running` are the programs that run now. Ignored when no look is under way.
    pub fn looked(&mut self, look: &Look, running: &[Product]) {
        if self.stage != Stage::Looking {
            return;
        }
        let selected = self.selected.and_then(|at| self.rows.get(at)).map(|row| row.product);
        self.stage = Stage::Ready;
        self.running = running.to_vec();
        self.fill(look);
        self.selected = self.rows.iter().position(|row| Some(row.product) == selected);
        self.show();
    }

    fn fill(&mut self, look: &Look) {
        // Only for a first installation is everything chosen, and not again after all was removed.
        self.has_seen_installed |= look.offers.iter().any(|offer| offer.installed != Some(Installed::No));
        let is_first = !self.has_seen_installed;
        self.rows = look.offers.iter().map(row).collect();
        let is_same = |row: &Row, choice: &Choice| {
            (row.product, row.what, row.offered) == (choice.product, choice.what, choice.offered)
        };
        // Without the folder nobody can tell whether the same is still offered, so the choices are kept.
        if look.trouble.is_none() {
            let rows = &self.rows;
            self.choices.retain(|choice| rows.iter().any(|row| is_same(row, choice)));
        }
        for row in &mut self.rows {
            let choice = self.choices.iter().find(|choice| is_same(row, choice));
            row.is_chosen = choice.map_or_else(
                || match row.what {
                    What::Update | What::Finish => true,
                    // Updates are done by the installed FastSetup, so it is always wanted.
                    What::New => is_first || row.product == Product::FastSetup,
                    _ => false,
                },
                |choice| choice.is_chosen,
            );
        }
        self.unreadable = look.trouble.as_ref().map(|error| clean(&format!("無法讀取資料夾：{error}")));
        self.unusable = look.unusable.first().map(|(name, why)| {
            format!("{} 個發佈檔不能使用：{}，{}", look.unusable.len(), file_name(name), clean(&why.to_string()))
        });
    }

    pub fn toggle(&mut self, index: usize) {
        if !matches!(self.stage, Stage::Ready | Stage::AskingToRemove(_)) {
            return;
        }
        self.stage = Stage::Ready;
        self.notice = None;
        if let Some(row) = self.rows.get_mut(index).filter(|row| row.can_choose()) {
            row.is_chosen = !row.is_chosen;
            self.choices.retain(|choice| choice.product != row.product);
            self.choices.push(Choice::of(row));
        }
        self.show();
    }

    /// Ticks the row of `product` or takes the tick away, whatever its place. Nothing happens when it is so already.
    pub fn choose(&mut self, product: Product, is_chosen: bool) {
        let differs = |row: &Row| row.product == product && row.can_choose() && row.is_chosen != is_chosen;
        if let Some(index) = self.rows.iter().position(differs) {
            self.toggle(index);
        }
    }

    pub fn select(&mut self, index: Option<usize>) {
        let index = index.filter(|&index| index < self.rows.len());
        if index == self.selected {
            return;
        }
        // The question and what was said are about what was selected before.
        if matches!(self.stage, Stage::AskingToRemove(_)) {
            self.stage = Stage::Ready;
        }
        // While looking, it is the report of what has just ended, which has not been shown yet.
        if self.selected.is_some() && self.stage != Stage::Looking {
            self.notice = None;
        }
        self.selected = index;
        self.show();
    }

    fn chosen(&self) -> Vec<Product> {
        self.rows.iter().filter(|row| row.is_chosen).map(|row| row.product).collect()
    }

    fn selected_installed(&self) -> Option<Product> {
        self.selected.and_then(|at| self.rows.get(at)).filter(|row| row.is_installed()).map(|row| row.product)
    }

    fn can_open_hub(&self) -> bool {
        let is_whole =
            |row: &Row| row.product == Product::FastHub && matches!(row.installed, Some(Installed::Version(_)));
        self.rows.iter().any(is_whole) && !self.running.contains(&Product::FastHub)
    }

    pub fn face(&self, button: Button) -> Face {
        let is_idle = matches!(self.stage, Stage::Ready | Stage::AskingToRemove(_));
        let is_ready = self.stage == Stage::Ready;
        let face =
            |words: &str, is_enabled| Face { words: words.to_owned(), is_enabled, is_shown: true, is_danger: false };
        match button {
            // Also while looking: a remembered network folder that does not answer must not keep the user there.
            Button::Folder => face("選擇資料夾…", is_idle || self.stage == Stage::Looking),
            Button::Again => face("重新整理", is_idle),
            Button::Remove => face("移除…", is_ready && self.selected_installed().is_some()),
            Button::Cancel => {
                let is_shown = matches!(self.stage, Stage::Copying | Stage::AskingToRemove(_));
                // Once copying is to stop, there is nothing more to cancel. A later question can be taken back.
                let is_spent = self.stage == Stage::Copying && self.is_stopping;
                Face { is_shown, ..face("取消", is_shown && !is_spent) }
            }
            Button::Main => match (self.stage, self.chosen().len()) {
                (Stage::AskingToRemove(product), _) => {
                    Face { is_danger: true, ..face(&format!("移除 {product}"), true) }
                }
                (_, 0) if self.can_open_hub() => face("開啟 FastHub", is_ready),
                (_, 0) => face("安裝", false),
                (_, count) => face(&format!("安裝 {count} 項"), is_ready),
            },
            Button::Close => face("關閉", self.stage != Stage::Raised),
        }
    }

    pub fn press(&mut self, button: Button) -> Vec<Act> {
        let face = self.face(button);
        if !face.is_enabled || !face.is_shown {
            return Vec::new();
        }
        let acts = match button {
            Button::Folder => {
                // Nothing changes until a folder is chosen. A report that waits for the look to end stays.
                if self.stage != Stage::Looking {
                    self.notice = None;
                }
                vec![Act::ChooseFolder]
            }
            Button::Again => {
                self.stage = Stage::Looking;
                self.notice = None;
                vec![Act::Look]
            }
            Button::Remove => {
                self.notice = None;
                match self.selected_installed() {
                    Some(Product::FastSetup) => {
                        let text = format!(
                            "{}要完全移除時，先移除其他工具，再以系統管理員身分刪除 {} 資料夾。",
                            Refusal::IsFastSetup,
                            self.root
                        );
                        self.notice = Some(Notice::Said(text, Tone::Plain));
                    }
                    Some(product) => self.stage = Stage::AskingToRemove(product),
                    None => {}
                }
                Vec::new()
            }
            Button::Cancel if self.stage == Stage::Copying => {
                self.is_stopping = true;
                vec![Act::StopCopying]
            }
            Button::Cancel => {
                self.stage = Stage::Ready;
                Vec::new()
            }
            Button::Main => self.press_main(),
            Button::Close => vec![Act::Close],
        };
        self.show();
        acts
    }

    fn press_main(&mut self) -> Vec<Act> {
        self.notice = None;
        self.is_stopping = false;
        self.copying = None;
        if let Stage::AskingToRemove(product) = self.stage {
            self.stage = Stage::Raised;
            self.is_removing = true;
            self.asked = vec![product];
            return vec![Act::Remove(product)];
        }
        let chosen = self.chosen();
        if chosen.is_empty() {
            // Counted as running from now on, so that it is not started twice.
            self.running.push(Product::FastHub);
            return vec![Act::Open(Product::FastHub)];
        }
        // What was ticked by itself counts as chosen from now on, so that what is not done stays ticked, also when a
        // part of a first installation has made it a later one.
        for row in self.rows.iter().filter(|row| row.is_chosen) {
            self.choices.retain(|choice| choice.product != row.product);
            self.choices.push(Choice::of(row));
        }
        self.stage = Stage::Copying;
        self.is_removing = false;
        self.asked.clone_from(&chosen);
        vec![Act::Install(chosen)]
    }

    pub fn escape(&mut self) -> Vec<Act> {
        match self.stage {
            Stage::Copying | Stage::AskingToRemove(_) => self.press(Button::Cancel),
            Stage::Looking | Stage::Ready => self.press(Button::Close),
            Stage::Raised => Vec::new(),
        }
    }

    pub fn may_close(&self) -> bool {
        self.stage != Stage::Raised
    }

    /// The programs that were found running when an installation or removal was to start. Nothing was changed.
    pub fn blocked(&mut self, running: Vec<Product>) {
        if !matches!(self.stage, Stage::Copying | Stage::Raised) || running.is_empty() {
            return;
        }
        self.stage = Stage::Ready;
        self.is_stopping = false;
        // Newer than the last look, so that a FastHub that was found running is not offered to be opened.
        for &product in &running {
            if !self.running.contains(&product) {
                self.running.push(product);
            }
        }
        self.notice = Some(Notice::Running(running));
        self.show();
    }

    /// Copying the files of the `number`th program of `count`.
    pub fn copying(&mut self, product: Product, number: usize, count: usize) {
        if self.stage == Stage::Copying {
            self.copying = Some((product, number, count));
            self.show();
        }
    }

    /// From now on nothing can be stopped.
    pub fn raising(&mut self) {
        if self.stage == Stage::Copying {
            self.stage = Stage::Raised;
            // Cancelling came too late.
            self.is_stopping = false;
            self.show();
        }
    }

    pub fn ended(&mut self, ended: Ended) -> Vec<Act> {
        let (text, tone) = if ended.is_done {
            // Done with, also a repair that the user chose.
            self.choices.retain(|choice| !self.asked.contains(&choice.product));
            // One sentence says it all, so the report is not repeated.
            let names: Vec<&str> = self.asked.iter().map(|product| product.name()).collect();
            let did = if self.is_removing { "移除" } else { "安裝" };
            (format!("已{did} {}。", names.join("、")), Tone::Good)
        } else {
            // What the report says is done is not done again, such as a repair.
            self.choices.retain(|choice| {
                !(self.asked.contains(&choice.product) && is_done_in(&ended.text, choice.product, self.is_removing))
            });
            let lines: Vec<String> = ended.text.lines().take(MOST_REPORT_LINES).map(report_line).collect();
            (lines.join("\n"), Tone::Warning)
        };
        self.notice = Some(Notice::Said(text, tone));
        self.stage = Stage::Looking;
        self.is_stopping = false;
        self.show();
        vec![Act::Look]
    }

    /// Writes the lines and the sentence anew after a change.
    fn show(&mut self) {
        let running = match &self.notice {
            Some(Notice::Running(running)) => running.as_slice(),
            _ => &[],
        };
        self.lines = self
            .rows
            .iter()
            .map(|row| {
                let (state, tone) = if running.contains(&row.product) {
                    ("執行中，請先關閉".to_owned(), Tone::Warning)
                } else {
                    (row.state.clone(), row.tone)
                };
                Line {
                    product: row.product,
                    about: about(row.product),
                    state,
                    tone,
                    can_choose: row.can_choose(),
                    is_chosen: row.is_chosen,
                }
            })
            .collect();
        self.status = self.sentence();
    }

    fn sentence(&self) -> (String, Tone) {
        let plain = |text: &str| (text.to_owned(), Tone::Plain);
        match self.stage {
            Stage::Looking => plain("正在查看…"),
            Stage::Copying if self.is_stopping => plain("正在取消…"),
            Stage::Copying => match self.copying {
                Some((product, number, count)) => plain(&format!("正在複製 {product}（{number}／{count}）…")),
                None => plain("正在準備…"),
            },
            Stage::Raised => match self.asked.first() {
                Some(product) if self.is_removing => plain(&format!("正在移除 {product}。Windows 詢問時請選「是」。")),
                _ => plain("正在安裝。Windows 詢問時請選「是」。"),
            },
            Stage::AskingToRemove(product) => plain(&format!("要移除 {product} 嗎？只刪除程式，設定與資料會留著。")),
            Stage::Ready => match &self.notice {
                Some(Notice::Said(text, tone)) => (text.clone(), *tone),
                Some(Notice::Running(running)) => (close_first(running), Tone::Warning),
                None => self.summary(),
            },
        }
    }

    fn summary(&self) -> (String, Tone) {
        if let Some(text) = &self.unreadable {
            return (text.clone(), Tone::Problem);
        }
        let has_releases = self.rows.iter().any(|row| row.offered.is_some());
        let updates = self.rows.iter().filter(|row| row.what == What::Update).count();
        let installed = || self.rows.iter().filter(|row| row.is_installed());
        // One without a release does not count, but it must be whole.
        let is_current = installed().any(|row| matches!(row.what, What::Repair | What::Newer))
            && installed().all(|row| match row.what {
                What::Repair | What::Newer => true,
                What::Alone => matches!(row.installed, Some(Installed::Version(_))),
                _ => false,
            });
        let text = if self.folder.is_none() {
            "請選擇放安裝檔的資料夾。".to_owned()
        } else if !has_releases {
            match &self.unusable {
                Some(unusable) => return (unusable.clone(), Tone::Warning),
                None => return ("這個資料夾裡沒有安裝檔（.fastsig 與 .zip）。".to_owned(), Tone::Warning),
            }
        } else if updates > 0 {
            format!("有 {updates} 項可以更新。")
        } else if is_current {
            "已安裝的工具都是最新的。".to_owned()
        } else if !self.rows.iter().any(Row::can_choose) {
            "沒有可以安裝的項目，原因列在各工具的狀態。".to_owned()
        } else {
            "勾選要安裝的工具。".to_owned()
        };
        match &self.unusable {
            Some(unusable) => (format!("{text}\n{unusable}"), Tone::Warning),
            None => (text, Tone::Plain),
        }
    }
}

/// Whether a line of the report says that this was done with `product`. The words are those of `raised.rs` of
/// FastSetup; should they change, the only effect is that a tick stays.
fn is_done_in(report: &str, product: Product, is_removing: bool) -> bool {
    let done = if is_removing { "已移除" } else { "已安裝" };
    report.lines().any(|line| line.split_once('\u{3000}') == Some((product.name(), done)))
}

fn close_first(running: &[Product]) -> String {
    let names: Vec<&str> = running.iter().map(|product| product.name()).collect();
    let mut text = format!("請先存檔並關閉 {}，再試一次。", names.join("、"));
    if running.contains(&Product::FastHub) {
        text.push_str("\n在工作列右下角的 FastHub 圖示按右鍵，選「結束 FastHub」。");
    }
    text
}

fn row(offer: &Offer) -> Row {
    let offered = offer.release.as_ref().map(|found| found.release.version);
    let installed = match offer.installed {
        Some(Installed::Version(version)) => Some(version),
        _ => None,
    };
    let new = offered.map(|version| version.to_string()).unwrap_or_default();
    let old = installed.map(|version| version.to_string()).unwrap_or_default();
    let (what, state, tone) = match &offer.kind {
        Kind::Alone if installed.is_some() => (What::Alone, format!("已安裝 {old}"), Tone::Dim),
        Kind::Alone => (What::Alone, "沒有裝好".to_owned(), Tone::Warning),
        Kind::New => (What::New, format!("可安裝 {new}"), Tone::Plain),
        Kind::Update => (What::Update, format!("{old} → {new}"), Tone::Good),
        Kind::Repair => (What::Repair, format!("已是最新 {new}"), Tone::Dim),
        Kind::Finish => (What::Finish, format!("沒有裝好，可重裝 {new}"), Tone::Warning),
        Kind::NoArchive => (What::NoArchive, "缺少壓縮檔".to_owned(), Tone::Warning),
        // Nothing is wrong when what runs is newer than what lies in the folder.
        Kind::Refused(Refusal::Older { .. }) if installed > offered && offered.is_some() => {
            (What::Newer, format!("已安裝 {old}，資料夾裡是較舊的 {new}"), Tone::Dim)
        }
        Kind::Refused(refusal) => (What::Refused, clean(&refusal.to_string()), Tone::Warning),
    };
    let Offer { product, installed, .. } = *offer;
    Row { product, installed, offered, what, state, tone, is_chosen: false }
}

fn about(product: Product) -> &'static str {
    match product {
        Product::FastSetup => "安裝與更新這些工具",
        Product::FastHub => "搜尋、剪貼簿與截圖",
        Product::FastPdf => "閱讀與編輯 PDF",
        Product::FastEdit => "編輯文字與大型表格",
        Product::FastFiles => "管理檔案",
        Product::FastRemote => "遠端桌面",
        Product::FastNotes => "筆記與工作管理",
        Product::FastVault => "密碼保險箱",
    }
}

/// For names and texts from outside before they are shown: control characters, invisible ones and those that turn
/// the direction of writing are replaced, and a run of blanks becomes one space, so that nothing is pushed out of
/// sight. The same characters count as invisible as in the search of FastHub.
pub fn clean(text: &str) -> String {
    let mut shown = String::new();
    let mut before: Option<char> = None;
    let mut is_after_blank = false;
    for c in text.chars() {
        // Emoji and variants of Chinese characters need the selector behind them. Anywhere else it is not seen.
        let is_shaping =
            is_selector(c) && before.is_some_and(|b| !is_selector(b) && !is_hidden(b) && !b.is_whitespace());
        if is_hidden(c) || is_selector(c) && !is_shaping {
            shown.push(char::REPLACEMENT_CHARACTER);
            is_after_blank = false;
        } else if c.is_whitespace() {
            if !is_after_blank {
                shown.push(' ');
            }
            is_after_blank = true;
        } else {
            shown.push(c);
            is_after_blank = false;
        }
        before = Some(c);
    }
    shown
}

/// Chooses how the character in front of it looks.
fn is_selector(c: char) -> bool {
    matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Controls count, also the tab and the ends of lines: a name has none of them.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{70f}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{16fe4}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d159}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e00ff}'
                | '\u{e01f0}'..='\u{e0fff}'
        )
}

/// A file name, cleaned, and with its middle left out when it is long.
fn file_name(name: &str) -> String {
    let shown = clean(name);
    let length = shown.chars().count();
    if length <= LONGEST_NAME {
        return shown;
    }
    let front: String = shown.chars().take(LONGEST_NAME - NAME_TAIL - 1).collect();
    let back: String = shown.chars().skip(length - NAME_TAIL).collect();
    format!("{front}…{back}")
}

/// A line of the report, which FastSetup writes as the name, a wide blank, and the text. That blank stays.
fn report_line(line: &str) -> String {
    match line.split_once('\u{3000}') {
        Some((name, text)) => format!("{}\u{3000}{}", clean(name), clean(text)),
        None => clean(line),
    }
}
