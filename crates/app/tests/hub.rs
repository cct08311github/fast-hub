//! What FastHub does with keys, clicks, copies and answers, without Windows.
use fast_protocol::{Action, Program};
use fast_ui::{
    input::{Event, Key},
    paint::{Painter, Shape},
    theme::LIGHT,
    widgets::{Items, Row},
};
use fasthub::{
    hub::{Act, Entry, Errand, Hub, Mode, Outcome, Press, Preview, Registration, SessionWatch, Setting, Slot},
    view::{Plain, View},
};
use fasthub_core::{
    clipboard::{Content, Privacy, Skipped},
    image::Image,
    pins::Pins,
    search::{Ask, Item, Line, Reply, Source},
    settings::{Hotkey, Settings, TOOLS},
    updates::{Update, Updates},
    when::Time,
};
use zeroize::Zeroizing;

const TODAY: Time = Time { year: 2026, month: 3, day: 5, hour: 9, minute: 30 };
const F9: Hotkey = Hotkey { ctrl: true, alt: false, shift: true, key: 0x78 };

fn hub() -> Hub {
    let mut hub = hub_without_setup();
    hub.set_has_setup(true, 0);
    hub
}

fn hub_without_setup() -> Hub {
    let mut hub = Hub::new(Settings::default(), Some(Pins::default()), TODAY, |time| time);
    hub.set_installed(TOOLS.to_vec(), 0);
    hub
}

fn open(mode: Mode) -> Hub {
    let mut hub = hub();
    hub.open(mode, 0, TODAY);
    hub
}

fn text(words: &str) -> Content {
    Content::Text(Zeroizing::new(words.into()))
}

fn item(id: &str, name: &str) -> Item {
    Item { id: id.into(), name: name.into(), is_folder: false, folder: None, modified: None }
}

#[test]
fn held_delete_cannot_cross_from_the_filter_into_clipboard_history() {
    let mut hub = hub();
    hub.copied(text("first"), None, 1, 100);
    hub.copied(text("second"), None, 2, 200);
    hub.open(Mode::Clipboard, 300, TODAY);
    hub.typed("second", 301);
    // The first Delete went to the native edit control.
    hub.typed("", 302);
    assert_eq!(hub.key_down(Press::Delete, true, 900), []);
    assert_eq!(hub.key_down(Press::Delete, true, 990), []);
    assert_eq!(hub.press(Press::CtrlEnter, 1000), [Act::Copy { content: text("second"), privacy: Privacy::Standard }]);
    assert_eq!(hub.key_down(Press::Delete, false, 1100), [Act::Forget]);
    assert_eq!(hub.key_down(Press::Delete, true, 2100), []);
    assert_eq!(hub.press(Press::CtrlEnter, 2200), [Act::Copy { content: text("first"), privacy: Privacy::Standard }]);
}

#[test]
fn notes_uses_the_latest_query_even_when_the_other_sources_are_off() {
    let mut hub = open(Mode::Search);
    hub.set_installed(vec![Program::FastNotes], 10);
    let first = ask(&mut hub, "first");
    for question in first {
        hub.answered(question.source, question.number, Reply::Off, 1100);
    }
    hub.typed("old", 1200);
    hub.typed("  current  ", 1230);
    assert_eq!(hub.next_time(1230), Some(1290));
    assert_eq!(hub.tick(1289), []);
    assert_eq!(hub.tick(1290), [Act::ShowNotes]);
    assert_eq!(hub.notes_text(), Some("current"));
    assert_eq!(hub.tick(1291), []);
    assert_eq!(hub.next_time(1291), None);
    hub.typed("next", 1300);
    hub.typed(" ", 1320);
    assert_eq!(hub.tick(1400), []);
    assert_eq!(hub.notes_text(), None);
    hub.typed("closed", 1500);
    hub.closed();
    assert_eq!(hub.tick(1570), []);
    assert_eq!(hub.notes_text(), None);
}

#[test]
fn an_unanswered_file_request_does_not_hold_up_notes_or_send_clipboard_filter_text() {
    let mut hub = open(Mode::Search);
    let first = ask(&mut hub, "first");
    hub.typed("second", 1200);
    assert_eq!(hub.tick(1260), [Act::ShowNotes]);
    assert_eq!(hub.notes_text(), Some("second"));
    answer(&mut hub, &first, Vec::new(), Vec::new());
    let following = hub.tick(1600);
    assert_eq!(following.len(), 2);
    assert!(following.iter().all(|act| matches!(act, Act::Ask(ask) if ask.text == "second")));
    hub.typed("search", 1700);
    hub.open(Mode::Clipboard, 1710, TODAY);
    hub.typed("filter", 1720);
    assert_eq!(hub.tick(1790), []);
    assert_eq!(hub.notes_text(), None);
}

#[test]
fn an_unsaved_unpin_warns_that_the_on_disk_copy_can_return() {
    let mut hub = hub();
    hub.copied(text("first"), None, 1, 100);
    hub.open(Mode::Clipboard, 100, TODAY);
    assert_eq!(hub.press(Press::Pin, 200), [Act::SavePins]);
    go_to(&mut hub, |entry| *entry == Entry::Pin(0));
    assert_eq!(hub.press(Press::Pin, 300), [Act::SavePins]);
    assert_eq!(hub.pins_not_saved(), []);
    let words = hub.notice().unwrap();
    assert!(words.contains("未儲存") && words.contains("原來的釘選") && !words.contains("消失"), "{words}");
    hub.notice_shown(10_000);
    assert_eq!(hub.next_time(10_000), Some(16_000));
    assert!(hub.pins().unwrap().texts().is_empty());
}

/// Types, and gives back the questions that follow.
fn ask(hub: &mut Hub, words: &str) -> Vec<Ask> {
    hub.typed(words, 1000);
    let at = hub.next_time(1000).expect("something is asked soon");
    let mut acts = hub.tick(at);
    assert_eq!(acts.pop(), Some(Act::ShowNotes));
    let asks: Vec<_> = acts
        .into_iter()
        .map(|act| match act {
            Act::Ask(ask) => ask,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(asks.len(), 2);
    asks
}

fn answer(hub: &mut Hub, asks: &[Ask], files: Vec<Item>, hosts: Vec<Item>) {
    for ask in asks {
        let items = if ask.source == Source::Files { &files } else { &hosts };
        hub.answered(ask.source, ask.number, Reply::Items(items.clone()), 1500);
    }
}

fn errand(acts: &[Act]) -> Errand {
    let runs: Vec<_> =
        acts.iter().filter_map(|act| if let Act::Run(errand) = act { Some(errand) } else { None }).collect();
    assert_eq!(runs.len(), 1, "{acts:?}");
    runs[0].clone()
}

fn go_to(hub: &mut Hub, is_it: impl Fn(&Entry) -> bool) {
    let at = hub.rows.entries().position(is_it).expect("the entry is shown");
    hub.list.select(at, &hub.rows);
}

#[test]
fn enter_opens_what_was_found() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx"), item("b", "report.pdf")], vec![item("h", "report-01")]);
    hub.press(Press::Move(Key::Down), 1600);
    let opened = errand(&hub.press(Press::Enter, 1600));
    assert_eq!(opened.tool, Program::FastFiles);
    assert!(matches!(&opened.action, Action::OpenItem(item) if item.id == "b"));
    assert!(!opened.is_starting, "a program that starts anew does not know the id");
    assert_eq!(hub.press(Press::Enter, 1601), [], "an impatient second Enter does nothing");
    assert_eq!(hub.ended(&opened, Outcome::Taken, 1700), [Act::Close]);
}

#[test]
fn a_program_that_was_closed_is_told() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx")], Vec::new());
    let opened = errand(&hub.press(Press::Enter, 1600));
    assert_eq!(hub.ended(&opened, Outcome::NotRunning, 1700), []);
    assert_eq!(hub.notice(), Some("FastFiles 已經關閉，請再找一次"));
    hub.tick(1700 + 6000);
    assert_eq!(hub.notice(), None);
}

#[test]
fn words_of_another_tool_are_shown_plainly() {
    let mut hub = open(Mode::Search);
    let note = errand(&hub.press(Press::F3, 0));
    hub.ended(&note, Outcome::Refused("first\u{202e}\nsecond".into()), 10);
    let notice = hub.notice().unwrap();
    assert!(notice.starts_with("FastNotes：first") && !notice.contains(['\u{202e}', '\n']), "{notice}");
}

#[test]
fn a_late_answer_opens_nothing_else() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    let of = |source| asks.iter().find(|ask| ask.source == source).unwrap();
    let hosts = Reply::Items(vec![item("h", "report-01")]);
    hub.answered(Source::Hosts, of(Source::Hosts).number, hosts, 1500);
    let files = Reply::Items(vec![item("a", "report.xlsx")]);
    hub.answered(Source::Files, of(Source::Files).number, files, 1600);
    assert_eq!(errand(&hub.press(Press::Enter, 1601)).tool, Program::FastRemote);
}

#[test]
fn enter_waits_if_a_later_answer_displaces_the_selected_host() {
    let mut hub = hub_without_setup();
    hub.open(Mode::Search, 0, TODAY);
    let asks = ask(&mut hub, "report");
    let of = |source| asks.iter().find(|ask| ask.source == source).unwrap().number;
    let items = |count| Reply::Items((0..count).map(|i| item(&format!("id{i}"), &format!("report-{i}"))).collect());
    hub.answered(Source::Hosts, of(Source::Hosts), items(10), 1500);
    for _ in 0..4 {
        hub.press(Press::Move(Key::Down), 1501);
    }
    hub.answered(Source::Files, of(Source::Files), items(20), 1600);
    assert!(hub.press(Press::Enter, 1601).is_empty());
    assert!(hub.press(Press::Enter, 1999).is_empty());
    assert_eq!(errand(&hub.press(Press::Enter, 2000)).tool, Program::FastFiles);
}

#[test]
fn nothing_found_stays_after_closing() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx")], Vec::new());
    assert!(hub.closed().contains(&Act::Forget));
    assert!(!hub
        .rows
        .entries()
        .any(|entry| matches!(entry, Entry::Line(line) if format!("{line:?}").contains("report"))));
    hub.answered(Source::Files, asks[0].number, Reply::Items(vec![item("a", "report.xlsx")]), 2000);
    assert!(!hub.rows.entries().any(|entry| format!("{entry:?}").contains("report")));
}

#[test]
fn copies_are_pasted_and_only_copied() {
    let mut hub = hub();
    hub.copied(text("one"), Some("notepad.exe".into()), 1, 100);
    hub.copied(Content::Files(Zeroizing::new(vec![r"C:\a.txt".into(), r"C:\b.txt".into()])), None, 1, 200);
    hub.open(Mode::Clipboard, 300, TODAY);
    let files = Content::Files(Zeroizing::new(vec![r"C:\a.txt".into(), r"C:\b.txt".into()]));
    assert_eq!(hub.press(Press::Enter, 300), [Act::Paste { content: files, privacy: Privacy::Standard }]);
    let paths = text("C:\\a.txt\r\nC:\\b.txt");
    assert_eq!(hub.press(Press::ShiftEnter, 300), [Act::Paste { content: paths, privacy: Privacy::Standard }]);
    assert_eq!(hub.press(Press::Digit(2), 300), [Act::Paste { content: text("one"), privacy: Privacy::Standard }]);
    assert_eq!(hub.press(Press::CtrlEnter, 300), [Act::Copy { content: text("one"), privacy: Privacy::Standard }]);
    assert_eq!(hub.press(Press::Digit(9), 300), []);
}

fn painted_text(hub: &mut Hub) -> Vec<String> {
    let mut view = View::new((1200.0, 800.0));
    view.place(hub);
    let mut painter = Painter::new(LIGHT, 1.0, &Plain);
    view.paint(hub, &mut painter);
    painter
        .finish()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => Some(text.text().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_secret_is_never_shown_pinned_or_sent() {
    let mut hub = hub();
    hub.copied(text("aB3$xK9!qLm2"), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert!(matches!(hub.preview(), Preview::Secret));
    let words = painted_text(&mut hub);
    assert!(words.iter().any(|word| word.contains("看起來像密碼")));
    assert!(words.iter().all(|word| !word.contains("xK9")));
    assert_eq!(hub.press(Press::Pin, 200), []);
    assert_eq!(hub.press(Press::Note, 200), []);
    assert!(hub.pins().unwrap().texts().is_empty());
    assert_eq!(hub.press(Press::Enter, 200), [Act::Paste { content: text("aB3$xK9!qLm2"), privacy: Privacy::Secret }]);
    hub.session_locked(1, 200);
    hub.open(Mode::Clipboard, 300, TODAY);
    assert_eq!(hub.press(Press::Enter, 300), []);
}

#[test]
fn a_secret_ends_by_itself() {
    let mut hub = hub();
    hub.copied(text("aB3$xK9!qLm2"), None, 1, 100);
    let end = hub.next_time(100).unwrap();
    assert!(end <= 100 + 30_000);
    hub.tick(end);
    hub.open(Mode::Clipboard, end, TODAY);
    assert_eq!(hub.press(Press::Enter, end), []);
}

#[test]
fn no_cloud_follows_paste_copy_pin_unpin_and_duplicate() {
    let mut hub = hub_without_setup();
    hub.received(text("local example"), None, true, 1, 100);
    hub.copied(text("local example"), None, 2, 110);
    hub.open(Mode::Clipboard, 200, TODAY);
    let paste = [Act::Paste { content: text("local example"), privacy: Privacy::LocalOnly }];
    let copy = [Act::Copy { content: text("local example"), privacy: Privacy::LocalOnly }];
    assert_eq!(hub.press(Press::Enter, 200), paste);
    assert_eq!(hub.press(Press::CtrlEnter, 201), copy);
    // A manual note goes to the local program. Its capture request never changes clipboard permissions.
    let note = errand(&hub.press(Press::Note, 201));
    assert!(matches!(&note.action, Action::Capture(c) if c.text.as_deref() == Some("local example")));
    hub.ended(&note, Outcome::Taken, 202);
    assert_eq!(hub.press(Press::Pin, 202), [Act::SavePins]);
    let pins = Pins::from_bytes(&hub.pins().unwrap().to_bytes()).unwrap();
    hub.set_pins(Some(pins));
    go_to(&mut hub, |entry| matches!(entry, Entry::Pin(_)));
    assert_eq!(hub.press(Press::CtrlEnter, 203), copy);
    assert_eq!(hub.press(Press::Pin, 204), [Act::SavePins]);
    assert_eq!(hub.press(Press::Enter, 205), paste);
}

#[test]
fn cloud_restrictions_also_apply_to_paths_and_never_relax_secret_handling() {
    let mut hub = hub();
    let paths = Content::Files(Zeroizing::new(vec!["file.txt".into()]));
    hub.received(paths, None, true, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(
        hub.press(Press::ShiftEnter, 200),
        [Act::Paste { content: text("file.txt"), privacy: Privacy::LocalOnly }]
    );
    hub.received(text("密碼：示例*符號甲乙"), None, true, 2, 201);
    hub.open(Mode::Clipboard, 800, TODAY);
    assert!(matches!(hub.press(Press::Enter, 800)[..], [Act::Paste { privacy: Privacy::Secret, .. }]));
}

#[test]
fn pins_come_and_go() {
    let mut hub = hub();
    hub.copied(text("often used"), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(hub.press(Press::Pin, 200), [Act::SavePins]);
    go_to(&mut hub, |entry| matches!(entry, Entry::Pin(_)));
    assert_eq!(hub.press(Press::Delete, 200), [], "Delete alone does not lose a pinned text");
    assert_eq!(hub.pins().unwrap().texts().len(), 1);
    hub.lock_all(1, 200);
    go_to(&mut hub, |entry| matches!(entry, Entry::Pin(_)));
    assert_eq!(hub.press(Press::Pin, 200), [Act::SavePins]);
    assert!(hub.pins().unwrap().texts().is_empty());
    assert_eq!(hub.press(Press::Enter, 200), [Act::Paste { content: text("often used"), privacy: Privacy::LocalOnly }]);
}

#[test]
fn a_damaged_file_of_pins_is_not_written_over() {
    let mut hub = Hub::new(Settings::default(), None, TODAY, |time| time);
    hub.copied(text("often used"), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(hub.press(Press::Pin, 200), []);
    hub.open(Mode::Settings, 300, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::RenewPins));
    assert_eq!(hub.press(Press::Enter, 300), [Act::RenewPins]);
}

#[test]
fn a_failed_listener_can_be_retried_or_switched_off() {
    let mut hub = hub_without_setup();
    hub.open(Mode::Settings, 0, TODAY);
    hub.watcher_failed(true);
    assert!(hub.settings().records && !hub.records());
    assert!(painted_text(&mut hub).iter().any(|word| word.contains("重試")));
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::RetryRecords));
    assert_eq!(hub.press(Press::Enter, 0), [Act::RetryWatcher]);
    assert!(hub.settings().records && !hub.records());
    hub.watcher_failed(false);
    assert!(hub.records());
    hub.watcher_failed(true);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Records));
    assert_eq!(hub.press(Press::Enter, 0), [Act::Save]);
    assert!(!hub.settings().records && !hub.records());
    assert!(!Settings::from_text(&hub.settings().to_text()).unwrap().records);
    hub.watcher_failed(true);
    assert!(!hub.rows.entries().any(|entry| *entry == Entry::Setting(Setting::RetryRecords)));
    hub.watcher_failed(false);
    assert!(!hub.records());
    assert_eq!(hub.set_records(true), [Act::Save]);
    assert!(hub.records());
}

#[test]
fn nothing_is_recorded_while_it_is_off() {
    let mut hub = hub();
    assert_eq!(hub.set_records(false), [Act::Save]);
    hub.copied(text("one"), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(hub.press(Press::Enter, 200), []);
    assert_eq!(hub.remark(), "已暫停記錄");
    hub.set_records(true);
    hub.skipped(Skipped::TooLarge);
    assert_eq!(hub.remark(), "剛才那筆太大，沒有記錄");
}

#[test]
fn opening_the_vault_needs_only_its_window() {
    let mut hub = hub_without_setup();
    hub.open(Mode::Search, 0, TODAY);
    hub.typed("密碼", 100);
    let opened = errand(&hub.press(Press::Enter, 200));
    assert_eq!(opened.tool, Program::FastVault);
    assert_eq!(opened.action, Action::Show {});
    assert!(opened.is_starting);
    assert_eq!(hub.ended(&opened, Outcome::OnlyOpened, 300), [Act::Close]);
    assert_eq!(hub.notice(), None);
}

#[test]
fn locking_empties_the_list_and_tells_who_did_not_lock() {
    let mut hub = hub();
    hub.copied(text("one"), None, 1, 100);
    let errands: Vec<_> = hub
        .lock_all(1, 200)
        .into_iter()
        .filter_map(|act| match act {
            Act::Run(errand) => Some(errand),
            _ => None,
        })
        .collect();
    let tools: Vec<_> = errands.iter().map(|errand| errand.tool).collect();
    assert_eq!(tools, [Program::FastNotes, Program::FastVault]);
    assert!(errands.iter().all(|errand| !errand.is_starting));
    assert_eq!(hub.ended(&errands[0], Outcome::NotRunning, 200), []);
    let Act::Tell(words) = &hub.ended(&errands[1], Outcome::NoAnswer, 300)[0] else { panic!() };
    assert_eq!(words, "已清空剪貼簿清單，FastNotes 沒有開著。無法確認 FastVault 已鎖定，請到它的視窗確認");
    hub.open(Mode::Clipboard, 400, TODAY);
    assert_eq!(hub.press(Press::Enter, 400), []);
}

#[test]
fn keys_are_chosen_with_care() {
    let mut hub = open(Mode::Settings);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Key(Slot::Capture)));
    assert_eq!(hub.press(Press::Enter, 0), [Act::Hotkeys]);
    assert!(hub.hotkeys().is_empty(), "otherwise the present one could not be pressed");
    hub.record(Hotkey { shift: false, ..F9 }, 0);
    assert!(hub.recording().is_some(), "one key more is needed");
    hub.record(Settings::default().search, 0);
    assert!(hub.recording().is_some(), "taken already");
    assert_eq!(hub.record(F9, 0), [Act::Save, Act::Hotkeys]);
    assert_eq!(hub.settings().capture, Some(F9));
    assert_eq!(hub.hotkeys().len(), 2);
    assert_eq!(hub.press(Press::Delete, 0), [Act::Save, Act::Hotkeys]);
    assert_eq!(hub.settings().capture, None);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Key(Slot::Search)));
    assert_eq!(hub.press(Press::Delete, 0), [], "without this one nothing could be opened");
}

#[test]
fn leaving_the_choice_of_a_key_gives_the_old_ones_back() {
    let mut hub = open(Mode::Settings);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Key(Slot::Search)));
    hub.press(Press::Enter, 0);
    assert_eq!(hub.press(Press::Escape, 0), [Act::Hotkeys]);
    hub.press(Press::Enter, 0);
    assert!(hub.closed().contains(&Act::Hotkeys));
    assert_eq!(hub.hotkeys().len(), 1);
}

#[test]
fn programs_not_to_be_recorded() {
    let mut hub = open(Mode::Settings);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::AddNever));
    hub.press(Press::Enter, 0);
    assert!(hub.takes_text());
    hub.typed(r"C:\bank.exe", 0);
    assert_eq!(hub.press(Press::Enter, 0), [], "only a name");
    hub.typed("bank.exe", 0);
    assert_eq!(hub.press(Press::Enter, 0), [Act::SetText(String::new()), Act::Save]);
    assert_eq!(hub.settings().never_from, ["bank.exe"]);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::AddNever));
    hub.press(Press::Enter, 0);
    hub.typed("BANK.exe", 0);
    assert!(hub.press(Press::Enter, 0).is_empty());
    assert_eq!(hub.settings().never_from, ["bank.exe"]);
    assert!(hub.notice().unwrap().contains("還沒加入"));
    hub.press(Press::Escape, 0);
    go_to(&mut hub, |entry| matches!(entry, Entry::Setting(Setting::Never(_))));
    hub.press(Press::Delete, 0);
    assert!(hub.settings().never_from.is_empty());
}

#[test]
fn a_full_exclusion_list_is_reported_before_asking_for_a_name() {
    let mut settings = Settings::default();
    for n in 0..100 {
        assert!(settings.add_program(&format!("tool{n}.exe")));
    }
    let mut hub = Hub::new(settings, Some(Pins::default()), TODAY, |time| time);
    hub.open(Mode::Settings, 0, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::AddNever));
    assert!(hub.press(Press::Enter, 0).is_empty());
    assert!(hub.notice().unwrap().contains("上限"));
    assert!(!hub.takes_text());
    assert_eq!(hub.settings().never_from.len(), 100);
}

#[test]
fn a_tool_that_is_missing_is_told() {
    let mut hub = Hub::new(Settings::default(), None, TODAY, |time| time);
    hub.open(Mode::Search, 0, TODAY);
    assert_eq!(hub.press(Press::F3, 0), []);
    assert!(hub.notice().unwrap().contains("找不到 FastNotes"));
    let image = Image::black(4, 4).unwrap();
    hub.closed();
    assert!(hub.send_shot(&image, 0).unwrap_err().contains("找不到 FastNotes"));
}

#[test]
fn oversized_pictures_are_refused_before_encoding_and_a_smaller_selection_still_works() {
    let mut hub = hub_without_setup();
    let large = Image::black(4096, 2048).unwrap();
    assert!(hub.send_shot(&large, 0).unwrap_err().contains("圖片太大"));
    hub.copied(Content::Image(large), None, 1, 0);
    hub.open(Mode::Clipboard, 10, TODAY);
    assert!(hub.press(Press::Note, 20).is_empty());
    assert!(hub.notice().unwrap().contains("圖片太大"));
    hub.closed();
    let small = Image::black(32, 16).unwrap();
    let sent = hub.send_shot(&small, 30).unwrap();
    assert!(matches!(&sent.action, Action::Capture(capture) if capture.image == Some(small.to_message())));
    assert!(matches!(&hub.ended(&sent, Outcome::Taken, 40)[..], [Act::Tell(_)]));
}

#[test]
fn everything_shown_fits_the_window() {
    for room in [(1500.0, 900.0), (700.0, 420.0), (300.0, 200.0), (0.0, 0.0), (-9.0, -9.0)] {
        for mode in [Mode::Search, Mode::Clipboard, Mode::Settings] {
            let mut hub = hub();
            hub.copied(text(&"long ".repeat(9000)), Some("x.exe".into()), 1, 1);
            hub.copied(Content::Image(Image::black(900, 30).unwrap()), None, 1, 2);
            hub.open(mode, 3, TODAY);
            let mut view = View::new(room);
            let (width, height) = view.size(&hub);
            view.place(&mut hub);
            let mut painter = Painter::new(LIGHT, 1.5, &Plain);
            let slide = view.paint(&mut hub, &mut painter);
            assert!((0.0..=room.0.max(0.0)).contains(&width));
            assert!((0.0..=room.1.max(0.0)).contains(&height));
            if width >= 300.0 && height >= 200.0 {
                let list = hub.list.rect();
                assert!(list.x >= 0.0 && list.y >= 0.0 && list.right() <= width && list.bottom() <= height);
                let input = View::input(width);
                assert!(input.x >= 0.0 && input.y >= 0.0 && input.right() <= width && input.bottom() <= height);
            }
            if let Some(slide) = slide {
                assert!(slide.rect.x >= 0.0 && slide.rect.y >= 0.0);
                assert!(slide.rect.right() <= width && slide.rect.bottom() <= height);
            }
            hub.mouse(Event::Down(50.0, 90.0), 4);
            hub.mouse(Event::Up(50.0, 90.0), 4);
            hub.mouse(Event::Wheel(-3.0), 4);
        }
    }
}

#[test]
fn hints_can_be_clicked() {
    let mut hub = open(Mode::Search);
    let mut view = View::new((1500.0, 900.0));
    let (width, height) = view.size(&hub);
    view.place(&mut hub);
    view.paint(&mut hub, &mut Painter::new(LIGHT, 1.0, &Plain));
    let mut found = Vec::new();
    for x in 0..width as i32 {
        let (x, y) = (x as f32, height - 20.0);
        view.mouse(&Event::Down(x, y));
        found.extend(view.mouse(&Event::Up(x, y)));
    }
    found.dedup();
    assert_eq!(found, [Press::Enter, Press::F1, Press::F2, Press::F3, Press::Escape]);
    view.mouse(&Event::Down(20.0, height - 20.0));
    assert_eq!(view.mouse(&Event::Up(width - 5.0, height - 20.0)), None, "let go elsewhere");
}

#[test]
fn locking_is_told_whatever_else_is_running() {
    let mut hub = open(Mode::Search);
    let note = errand(&hub.press(Press::F3, 0));
    let locks: Vec<_> = hub
        .lock_all(1, 200)
        .into_iter()
        .filter_map(|act| if let Act::Run(errand) = act { Some(errand) } else { None })
        .collect();
    hub.ended(&locks[0], Outcome::Taken, 10);
    // Asked for once more before the second one has told.
    let more = hub.lock_all(1, 200).into_iter().filter(|act| matches!(act, Act::Run(_))).count();
    assert_eq!(more, 2);
    assert_eq!(hub.ended(&locks[1], Outcome::NoAnswer, 20), []);
    assert_eq!(hub.ended(&locks[0], Outcome::Taken, 20), []);
    let told = hub.ended(&locks[1], Outcome::NoAnswer, 20);
    // Beside the clock too, because the note closes the window.
    assert!(matches!(&told[..], [Act::Tell(words)] if words.contains("無法確認 FastVault 已鎖定")), "{told:?}");
    assert!(hub.notice().unwrap().contains("無法確認 FastVault 已鎖定"));
    hub.ended(&note, Outcome::Taken, 30);

    // Tools that were not found are told too, and nothing is said about those that are not open either.
    let mut hub = Hub::new(Settings::default(), None, TODAY, |time| time);
    let locks: Vec<_> = hub
        .lock_all(1, 200)
        .into_iter()
        .filter_map(|act| if let Act::Run(errand) = act { Some(errand) } else { None })
        .collect();
    assert_eq!(locks.len(), 2);
    assert_eq!(hub.ended(&locks[0], Outcome::NotRunning, 10), []);
    assert_eq!(hub.ended(&locks[1], Outcome::NotRunning, 20), [Act::Tell("已清空剪貼簿清單".into())]);
}

#[test]
fn a_slow_tool_does_not_close_what_was_opened_since() {
    let mut hub = open(Mode::Search);
    let note = errand(&hub.press(Press::F3, 0));
    hub.press(Press::F1, 10);
    assert_eq!(hub.ended(&note, Outcome::Taken, 9000), []);
}

#[test]
fn nothing_is_recorded_after_the_settings_were_lost() {
    let mut hub = hub();
    hub.settings_are_lost();
    assert!(!hub.settings().start_menu);
    hub.copied(text("one"), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(hub.press(Press::Enter, 200), []);
    hub.open(Mode::Settings, 300, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Records));
    assert_eq!(hub.press(Press::Enter, 300), [Act::Save]);
    assert!(hub.settings().records);
}

#[test]
fn what_is_left_of_an_earlier_text_is_not_opened_by_enter() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx"), item("b", "report.pdf")], Vec::new());
    hub.typed("reports", 1600);
    assert_eq!(hub.press(Press::Enter, 1600), []);
    // Finding the tools anew asks again, and an answer to a question from before is not taken.
    hub.set_installed(vec![Program::FastFiles], 1600);
    hub.answered(Source::Files, asks[0].number, Reply::Items(vec![item("c", "old")]), 1700);
    assert!(!hub.rows.entries().any(|entry| format!("{entry:?}").contains("old")));

    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx"), item("b", "report.pdf")], Vec::new());
    hub.typed("reports", 1600);
    hub.press(Press::Move(Key::Down), 1600);
    // Not even when the user chose it: its number belongs to the answer to the earlier text.
    assert_eq!(hub.press(Press::Enter, 1600), []);
    assert_eq!(hub.press(Press::Digit(2), 1600), []);
    // Once the tool does not answer in time, its old entries go, so Enter is not held back for good.
    let at = hub.next_time(1600).unwrap();
    let asks: Vec<_> =
        hub.tick(at).into_iter().filter_map(|act| if let Act::Ask(ask) = act { Some(ask) } else { None }).collect();
    assert_eq!(asks.len(), 2);
    hub.tick(at + 1000);
    assert!(
        matches!(&hub.press(Press::Enter, at + 1400)[..], [Act::Run(errand)] if matches!(errand.action, Action::Find(_)))
    );
}

#[test]
fn what_is_too_old_is_gone_before_a_key_or_a_click_counts() {
    let secret = "aB3$xK9!qLm2";
    for older in [false, true] {
        for press in [Press::Enter, Press::Digit(1), Press::Digit(2)] {
            let mut hub = hub();
            if older {
                hub.copied(text("older"), None, 1, 100);
            }
            hub.copied(text(secret), None, 1, 100);
            hub.open(Mode::Clipboard, 200, TODAY);
            // No tick in between. The second line is the older entry, which moves up to the first.
            let acts = hub.press(press, 100 + 30_000);
            assert_eq!(acts, [Act::Forget], "{older} {press:?}");
        }
    }
    let mut hub = hub();
    hub.copied(text(secret), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(hub.mouse(Event::Wheel(1.0), 100 + 30_000), [Act::Forget]);
}

/// The clipboard with an older text under a secret one, which is chosen and about to go.
fn secret_over_older() -> Hub {
    let mut hub = hub();
    hub.copied(text("older"), None, 1, 100);
    hub.copied(text("aB3$xK9!qLm2"), None, 2, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    hub
}

#[test]
fn keys_that_are_about_no_entry_count_also_when_the_chosen_one_went() {
    let end = 100 + 30_000;
    assert_eq!(secret_over_older().press(Press::Escape, end), [Act::Forget, Act::Close]);
    assert_eq!(secret_over_older().press(Press::F2, end), [Act::Forget, Act::Capture]);
    let mut hub = secret_over_older();
    assert_eq!(hub.press(Press::F1, end), [Act::Forget, Act::SetText(String::new())]);
    let mut hub = secret_over_older();
    hub.copied(text("oldest"), None, 3, 100);
    assert_eq!(hub.press(Press::F3, end).len(), 2);
    let mut hub = secret_over_older();
    assert_eq!(hub.press(Press::Move(Key::Down), end), [Act::Forget]);
    for press in [Press::Enter, Press::ShiftEnter, Press::CtrlEnter, Press::Delete, Press::Pin, Press::Note] {
        let mut hub = secret_over_older();
        assert_eq!(hub.press(press, end), [Act::Forget], "{press:?}");
        assert!(hub.pins().unwrap().texts().is_empty());
        assert!(matches!(hub.preview(), Preview::Text("older")), "{press:?} left it");
    }
}

#[test]
fn keys_go_on_while_a_name_is_typed_or_a_key_chosen() {
    let mut hub = hub();
    hub.copied(text("aB3$xK9!qLm2"), None, 1, 100);
    hub.open(Mode::Settings, 200, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::AddNever));
    hub.press(Press::Enter, 200);
    hub.typed("bank.exe", 200);
    assert_eq!(hub.press(Press::Enter, 100 + 30_000), [Act::Forget, Act::SetText(String::new()), Act::Save]);

    let mut hub = hub_with_a_secret_and_a_key_being_chosen();
    assert_eq!(hub.press(Press::Escape, 100 + 30_000), [Act::Forget, Act::Hotkeys]);
}

fn hub_with_a_secret_and_a_key_being_chosen() -> Hub {
    let mut hub = hub();
    hub.copied(text("aB3$xK9!qLm2"), None, 1, 100);
    hub.open(Mode::Settings, 200, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Key(Slot::Search)));
    hub.press(Press::Enter, 200);
    assert!(hub.recording().is_some());
    hub
}

#[test]
fn no_press_of_the_mouse_counts_when_something_went_just_then() {
    let at_the_first_line = |hub: &mut Hub| {
        let view = View::new((1200.0, 800.0));
        view.place(hub);
        let list = hub.list.rect();
        (list.x + 20.0, list.y + 1.5 * hub.list.row_height())
    };
    for event in [Event::Down, Event::DoubleClick] {
        let mut hub = secret_over_older();
        let (x, y) = at_the_first_line(&mut hub);
        assert_eq!(hub.mouse(event(x, y), 100 + 30_000), [Act::Forget]);
        assert_eq!(hub.mouse(Event::Up(x, y), 100 + 30_001), [], "the press was not taken");
    }
    // Without anything going, the same two open it.
    let mut hub = secret_over_older();
    let (x, y) = at_the_first_line(&mut hub);
    hub.mouse(Event::Down(x, y), 300);
    hub.mouse(Event::Up(x, y), 300);
    assert!(matches!(hub.mouse(Event::DoubleClick(x, y), 300)[..], [Act::Paste { privacy: Privacy::Secret, .. }]));
    // Other events go on: a press that was taken before still ends.
    let mut hub = secret_over_older();
    let (x, y) = at_the_first_line(&mut hub);
    assert_eq!(hub.mouse(Event::Move(x, y), 100 + 30_000), [Act::Forget]);
}

/// Whether a copy with this number gets into the list.
fn kept(hub: &mut Hub, words: &str, state: u32, now: u64) -> bool {
    hub.copied(text(words), None, state, now);
    hub.open(Mode::Clipboard, now, TODAY);
    let is_there = hub.rows.entries().any(|entry| matches!(entry, Entry::Copy(_)));
    is_there
}

#[test]
fn what_was_copied_before_everything_was_locked_is_dropped() {
    for (lock, older, newer) in
        [(100, [99, 100], [101, 5000]), (u32::MAX - 1, [u32::MAX - 9, u32::MAX - 1], [u32::MAX, 3])]
    {
        for state in older {
            let mut hub = hub();
            hub.lock_all(lock, 10);
            assert!(!kept(&mut hub, "plain words", state, 20), "{lock} {state}");
        }
        for state in newer {
            let mut hub = hub();
            hub.lock_all(lock, 10);
            assert!(kept(&mut hub, "plain words", state, 20), "{lock} {state}");
        }
    }
    assert!(kept(&mut hub(), "plain words", u32::MAX, 20), "there was no lock yet");
}

#[test]
fn a_lock_of_windows_drops_only_earlier_secrets() {
    let secret = "aB3$xK9!qLm2";
    let locked = || {
        let mut hub = hub();
        hub.session_locked(100, 10);
        hub
    };
    assert!(!kept(&mut locked(), secret, 100, 20));
    assert!(kept(&mut locked(), secret, 101, 20));
    assert!(kept(&mut locked(), "plain words", 100, 20));
    // Each lock has its own line.
    let mut hub = locked();
    hub.lock_all(50, 10);
    assert!(!kept(&mut hub, secret, 80, 20));
}

#[test]
fn a_lock_without_a_number_drops_copies_for_a_while_and_says_so() {
    let mut hub = hub();
    let errands: Vec<_> = hub
        .lock_all(0, 1000)
        .into_iter()
        .filter_map(|act| if let Act::Run(errand) = act { Some(errand) } else { None })
        .collect();
    hub.ended(&errands[0], Outcome::Taken, 1100);
    let told = hub.ended(&errands[1], Outcome::Taken, 1100);
    assert!(matches!(&told[..], [Act::Tell(words)] if words.contains("接下來 30 秒")), "{told:?}");
    assert!(!kept(&mut hub, "plain words", 7, 30_999));
    assert!(kept(&mut hub, "plain words", 8, 31_000), "recording goes on");

    let mut hub = self::hub();
    assert!(hub.session_locked(0, 1000).iter().any(|act| matches!(act, Act::Tell(_))));
    assert!(!kept(&mut hub, "aB3$xK9!qLm2", 7, 2000));
    let mut hub = self::hub();
    hub.session_locked(0, 1000);
    assert!(kept(&mut hub, "plain words", 7, 2000));
    // What FastHub copies itself may have no number: it is not taken for an old one.
    let mut hub = self::hub();
    hub.lock_all(100, 10);
    assert!(kept(&mut hub, "plain words", 0, 20));
}

#[test]
fn locking_from_the_search_asks_for_the_number_of_the_clipboard() {
    let mut hub = open(Mode::Search);
    let pending = errand(&hub.press(Press::F3, 0));
    hub.typed("lock", 0);
    go_to(&mut hub, |entry| matches!(entry, Entry::Line(line) if format!("{line:?}").contains("LockAll")));
    // Not opened while the text is still new to the search.
    let at = hub.next_time(0).unwrap();
    hub.tick(at);
    assert_eq!(hub.press(Press::Enter, at), [Act::LockAll]);
    hub.ended(&pending, Outcome::Taken, at + 1);
}

#[test]
fn an_enter_that_stays_down_leaves_the_pasting_to_the_user() {
    let mut hub = open(Mode::Clipboard);
    let acts = hub.enter_stayed_down();
    assert!(!hub.is_open());
    assert!(acts.contains(&Act::Forget));
    assert_eq!(acts.last(), Some(&Act::Tell("已複製。請放開 Enter，再到要貼上的視窗按 Ctrl+V".into())));
}

#[test]
fn windows_is_asked_again_to_tell_of_locks() {
    let mut watch = SessionWatch::default();
    for _ in 0..10 {
        assert_eq!(watch.tried(false), Registration::Again);
    }
    assert_eq!(watch.tried(false), Registration::GivenUp);
    assert_eq!(SessionWatch::default().tried(true), Registration::Done);
}

#[test]
fn entries_that_go_while_the_window_is_open_are_forgotten_in_the_drawing_too() {
    let mut hub = hub();
    assert_eq!(hub.copied(text("aB3$xK9!qLm2"), None, 1, 100), []);
    hub.open(Mode::Clipboard, 200, TODAY);
    assert_eq!(hub.tick(100 + 30_000), [Act::Forget]);
    assert_eq!(hub.tick(100 + 31_000), []);
    for n in 0..200 {
        assert_eq!(hub.copied(text(&format!("entry {n}")), None, 1, 40_000), []);
    }
    assert_eq!(hub.copied(text("entry 7"), None, 1, 40_000), [], "only moved to the top");
    assert_eq!(hub.copied(text("one more"), None, 1, 40_000), [Act::Forget]);
    hub.closed();
    assert_eq!(hub.copied(text("and another"), None, 1, 40_000), []);
}

#[test]
fn an_unpinned_text_stays_chosen() {
    let mut hub = hub();
    for words in ["A", "B"] {
        hub.copied(text(words), None, 1, 100);
        hub.open(Mode::Clipboard, 100, TODAY);
        assert_eq!(hub.press(Press::Pin, 100), [Act::SavePins]);
    }
    hub.lock_all(1, 200);
    hub.open(Mode::Clipboard, 200, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Pin(0));
    assert_eq!(hub.press(Press::Pin, 200), [Act::SavePins]);
    let pasted = [Act::Paste { content: text("A"), privacy: Privacy::LocalOnly }];
    assert_eq!(hub.press(Press::Enter, 200), pasted);
    assert_eq!(hub.press(Press::Pin, 200), [Act::SavePins]);
    let pins: Vec<&str> = hub.pins().unwrap().texts().iter().map(|pin| pin.as_str()).collect();
    assert_eq!(pins, ["B", "A"]);
}

#[test]
fn a_pin_is_only_given_up_when_it_is_back_in_the_list() {
    // An empty text cannot go back to the list.
    let pins = Pins::from_bytes(b"FHP1\0\0\0\0").unwrap();
    let mut hub = Hub::new(Settings::default(), Some(pins), TODAY, |time| time);
    hub.open(Mode::Clipboard, 100, TODAY);
    assert_eq!(hub.press(Press::Pin, 100), []);
    assert_eq!(hub.notice(), Some("放不回清單，沒有取消釘選"));
    assert_eq!(hub.pins().unwrap().texts().len(), 1);

    let pins = Pins::from_bytes(b"FHP1\x08\0\0\0P@ssw0rd").unwrap();
    let mut hub = Hub::new(Settings::default(), Some(pins), TODAY, |time| time);
    hub.open(Mode::Clipboard, 100, TODAY);
    assert!(matches!(hub.preview(), Preview::CoveredPin));
    let words = painted_text(&mut hub);
    assert!(words.iter().all(|word| !word.contains("ssw0rd") && !word.contains("自動清除")));
    assert!(words.iter().any(|word| word.contains("取消釘選後 30 秒清除")));
    assert!(hub.press(Press::Note, 100).is_empty());
    assert!(matches!(hub.press(Press::Enter, 100)[..], [Act::Paste { privacy: Privacy::Secret, .. }]));
    assert!(hub.press(Press::Pin, 100).is_empty());
    assert!(hub.notice().unwrap().contains("再按"));
    hub.notice_shown(5000);
    assert!(hub.press(Press::Pin, 7000).is_empty(), "no late confirmation");
    hub.press(Press::Move(Key::Down), 7001);
    assert!(hub.press(Press::Pin, 7002).is_empty());
    assert_eq!(hub.pins().unwrap().texts().len(), 1);
    assert_eq!(hub.press(Press::Pin, 7003), [Act::SavePins]);
    assert_eq!(hub.notice(), Some("已取消釘選。看起來像密碼，30 秒後會從清單清除"));
    assert!(matches!(hub.preview(), Preview::Secret));
    assert!(hub.pins().unwrap().texts().is_empty());
    hub.tick(37_002);
    assert!(matches!(hub.preview(), Preview::Secret));
    hub.tick(37_003);
    assert!(matches!(hub.preview(), Preview::Nothing));
}

#[test]
fn a_second_impatient_note_is_not_opened() {
    let mut hub = open(Mode::Search);
    errand(&hub.press(Press::F3, 0));
    assert_eq!(hub.press(Press::F3, 1), []);
}

#[test]
fn what_was_typed_or_copied_is_not_in_the_output_of_a_test() {
    let mut hub = hub();
    hub.copied(text("private words"), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    let acts = [hub.press(Press::Enter, 200), hub.press(Press::Note, 200)];
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "private");
    let said = format!("{acts:?} {asks:?}");
    assert!(!said.contains("private") && said.contains("capture") && said.contains("Text"), "{said}");
}

#[test]
fn names_of_copied_files_cannot_turn_around_in_the_pane() {
    let mut hub = hub();
    hub.copied(Content::Files(Zeroizing::new(vec!["C:\\report\u{202e}fdp.exe".into()])), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    let words = painted_text(&mut hub);
    assert!(words.iter().any(|word| word.contains("report�fdp.exe")));
    assert!(words.iter().all(|word| !word.contains('\u{202e}')));
}

#[test]
fn a_preview_marks_hidden_characters_but_the_copy_is_untouched() {
    let mut hub = hub();
    let original = "first\r\n\t例\u{fe0f}\u{202e}afternoon\u{200b}";
    hub.copied(text(original), None, 1, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    let words = painted_text(&mut hub);
    assert!(words.iter().any(|word| word == "first\n\u{2409}例\u{fe0f}�afternoon�"));
    assert!(words.iter().all(|word| !word.contains(['\u{202e}', '\u{200b}'])));
    assert!(matches!(&hub.press(Press::CtrlEnter, 201)[..], [Act::Copy { content, .. }] if *content == text(original)));
}

#[test]
fn a_hotkey_can_be_cancelled_by_clicking_even_after_an_error() {
    for invalid in [false, true] {
        let mut hub = hub_with_a_secret_and_a_key_being_chosen();
        if invalid {
            hub.record(Hotkey { shift: false, ..F9 }, 201);
            assert!(hub.recording().is_some());
        }
        let mut view = View::new((660.0, 600.0));
        let (_, height) = view.size(&hub);
        view.place(&mut hub);
        let mut painter = Painter::new(LIGHT, 1.0, &Plain);
        view.paint(&mut hub, &mut painter);
        let words = painter.finish();
        assert!(words.iter().any(|s| matches!(s, Shape::Text(t) if t.text()=="Esc")));
        assert!(words.iter().any(|s| matches!(s, Shape::Text(t) if t.text()=="取消")));
        view.mouse(&Event::Down(40.0, height - 20.0));
        assert_eq!(view.mouse(&Event::Up(40.0, height - 20.0)), Some(Press::Escape));
    }
}

/// The second line of the clipboard list, in the coordinates of the window.
fn second_line(hub: &mut Hub) -> (f32, f32) {
    View::new((1200.0, 800.0)).place(hub);
    let list = hub.list.rect();
    (list.x + 20.0, list.y + 2.5 * hub.list.row_height())
}

const ON_THE_CHOSEN: [Press; 6] =
    [Press::Enter, Press::ShiftEnter, Press::CtrlEnter, Press::Delete, Press::Pin, Press::Note];

#[test]
fn keys_wait_a_moment_when_the_timer_took_the_chosen_entry() {
    let end = 100 + 30_000;
    let mut hub = secret_over_older();
    assert_eq!(hub.tick(end), [Act::Forget]);
    for press in ON_THE_CHOSEN {
        assert_eq!(hub.press(press, end), [], "{press:?}");
        assert_eq!(hub.press(press, end + 399), [], "{press:?}");
    }
    assert!(hub.pins().unwrap().texts().is_empty());
    assert!(matches!(hub.preview(), Preview::Text("older")));
    assert_eq!(hub.press(Press::Enter, end + 400), [Act::Paste { content: text("older"), privacy: Privacy::Standard }]);
    assert_eq!(hub.press(Press::Pin, end + 400), [Act::SavePins]);
    assert_eq!(hub.press(Press::Delete, end + 400), [Act::Forget]);
}

#[test]
fn enter_goes_on_when_another_entry_than_the_chosen_one_went() {
    let end = 100 + 30_000;
    let mut hub = hub();
    hub.copied(text("aB3$xK9!qLm2"), None, 1, 100);
    hub.copied(text("newer"), None, 2, 100);
    hub.open(Mode::Clipboard, 200, TODAY);
    hub.tick(end);
    assert_eq!(hub.press(Press::Enter, end), [Act::Paste { content: text("newer"), privacy: Privacy::Standard }]);
    // A row is gone all the same.
    assert_eq!(hub.press(Press::Digit(1), end + 399), []);
    assert_eq!(hub.press(Press::Digit(1), end + 400).len(), 1);
}

#[test]
fn numbers_and_clicks_wait_a_moment_after_a_new_copy() {
    let mut hub = hub();
    hub.open(Mode::Clipboard, 50, TODAY);
    hub.copied(text("first"), None, 1, 100);
    let first = Act::Paste { content: text("first"), privacy: Privacy::Standard };
    assert_eq!(hub.press(Press::Digit(1), 100), [first], "nothing was there that could move");
    hub.copied(text("second"), None, 2, 200);
    // The choice stays on its entry, which is now in the second line.
    hub.copied(text("third"), None, 3, 1000);
    assert!(matches!(hub.preview(), Preview::Text("first")));
    assert_eq!(hub.press(Press::Digit(2), 1399), []);
    let (x, y) = second_line(&mut hub);
    for event in [Event::Down(x, y), Event::Up(x, y), Event::DoubleClick(x, y), Event::Up(x, y)] {
        assert_eq!(hub.mouse(event, 1399), []);
    }
    assert!(matches!(hub.preview(), Preview::Text("first")));
    assert_eq!(hub.press(Press::Enter, 1001), [Act::Paste { content: text("first"), privacy: Privacy::Standard }]);
    hub.mouse(Event::Down(x, y), 1400);
    hub.mouse(Event::Up(x, y), 1400);
    assert!(matches!(hub.preview(), Preview::Text("second")));
    assert_eq!(hub.press(Press::Digit(2), 1400), [Act::Paste { content: text("second"), privacy: Privacy::Standard }]);
}

#[test]
fn keys_wait_a_moment_when_the_chosen_entry_was_one_too_many() {
    let mut hub = hub();
    for n in 0..200 {
        hub.copied(text(&format!("entry {n}")), None, 1, 100);
    }
    hub.open(Mode::Clipboard, 200, TODAY);
    hub.press(Press::Move(Key::End), 200);
    assert!(matches!(hub.preview(), Preview::Text("entry 0")));
    hub.copied(text("one more"), None, 2, 1000);
    assert_eq!(hub.press(Press::Enter, 1399), []);
    assert_eq!(hub.press(Press::Enter, 1400).len(), 1);
}

#[test]
fn what_the_user_does_ends_the_wait() {
    let end = 100 + 30_000;
    let removed = || {
        let mut hub = secret_over_older();
        hub.tick(end);
        hub
    };
    let pasted = [Act::Paste { content: text("older"), privacy: Privacy::Standard }];

    // Moving ends the wait for the chosen entry, not the one for the rows.
    let mut hub = removed();
    hub.press(Press::Move(Key::Down), end);
    assert_eq!(hub.press(Press::Digit(1), end), []);
    assert_eq!(hub.press(Press::Enter, end), pasted);

    let mut hub = removed();
    hub.typed("old", end);
    assert_eq!(hub.press(Press::Enter, end), pasted);
    assert_eq!(hub.press(Press::Digit(1), end), pasted);

    for mode in [Mode::Clipboard, Mode::Search] {
        let mut hub = removed();
        hub.open(mode, end, TODAY);
        if mode == Mode::Search {
            hub.press(Press::F1, end);
        }
        assert_eq!(hub.press(Press::Digit(1), end), pasted, "{mode:?}");
        assert_eq!(hub.press(Press::Enter, end), pasted, "{mode:?}");
    }
}

#[test]
fn numbers_wait_a_moment_after_an_answer_and_enter_does_not() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    // Only offers to search on are there, and what is found comes in above them.
    answer(&mut hub, &asks, vec![item("a", "report.xlsx")], Vec::new());
    assert_eq!(hub.press(Press::Digit(1), 1899), []);
    let (x, y) = second_line(&mut hub);
    assert_eq!(hub.mouse(Event::Down(x, y), 1899), []);
    assert_eq!(hub.mouse(Event::Up(x, y), 1899), []);
    assert_eq!(errand(&hub.press(Press::Enter, 1501)).tool, Program::FastFiles);

    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx")], Vec::new());
    assert_eq!(errand(&hub.press(Press::Digit(1), 1900)).tool, Program::FastFiles);
}

#[test]
fn rows_added_at_the_end_hold_nothing_off() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    let files = asks.iter().find(|ask| ask.source == Source::Files).unwrap();
    hub.answered(Source::Files, files.number, Reply::Items(vec![item("a", "report.xlsx")]), 1500);
    let rows = hub.rows.entries().count();
    let late = 1060 + 1000;
    hub.tick(late);
    assert_eq!(hub.rows.entries().count(), rows + 1, "that the hosts do not answer is said");
    assert_eq!(errand(&hub.press(Press::Digit(1), late)).tool, Program::FastFiles);
}

#[test]
fn numbers_wait_a_moment_when_the_tools_change() {
    let mut hub = open(Mode::Search);
    hub.typed("zzz", 0);
    hub.set_installed(vec![Program::FastPdf, Program::FastNotes], 1000);
    assert_eq!(hub.press(Press::Digit(1), 1399), []);
    assert_eq!(errand(&hub.press(Press::Digit(1), 1400)).tool, Program::FastPdf);
}

/// The settings as they are opened from the search, with what was asked for on the way.
fn settings() -> (Hub, Vec<Act>) {
    let mut hub = hub();
    let acts = hub.open(Mode::Settings, 0, TODAY);
    (hub, acts)
}

fn row_of(hub: &Hub, entry: &Entry) -> Row {
    let at = hub.rows.entries().position(|other| other == entry).expect("the entry is shown");
    hub.rows.row(at)
}

fn setup_row(hub: &Hub) -> Row {
    row_of(hub, &Entry::Setting(Setting::Setup))
}

fn update(name: &'static str, from: Option<&str>, to: &str) -> Update {
    Update { name, from: from.map(Into::into), to: to.into() }
}

#[test]
fn opening_the_settings_looks_for_updates() {
    let (hub, acts) = settings();
    assert!(acts.contains(&Act::LookForUpdates), "{acts:?}");
    assert_eq!(hub.rows.entries().next(), Some(&Entry::Heading("安裝與更新")));
    assert_eq!(hub.rows.entries().nth(1), Some(&Entry::Setting(Setting::Setup)));
    assert_eq!(setup_row(&hub).text, "安裝與更新");
    assert_eq!(setup_row(&hub).trailing, "正在查看…");

    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "設定");
    answer(&mut hub, &asks, Vec::new(), Vec::new());
    assert!(hub.press(Press::Enter, 1600).contains(&Act::LookForUpdates), "also from the search");
    for mode in [Mode::Search, Mode::Clipboard] {
        assert!(!self::hub().open(mode, 0, TODAY).contains(&Act::LookForUpdates));
    }
    assert!(!hub.closed().contains(&Act::LookForUpdates));
}

#[test]
fn the_command_for_updates_shows_them() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "update");
    answer(&mut hub, &asks, Vec::new(), Vec::new());
    assert!(hub.press(Press::Enter, 1600).contains(&Act::LookForUpdates));
    assert_eq!(hub.mode(), Mode::Settings);
    assert_eq!(hub.press(Press::Enter, 1601), [Act::OpenSetup]);
}

#[test]
fn what_was_found_out_about_updates_is_told() {
    let (mut hub, _) = settings();
    let rows = hub.rows.entries().count();
    for (updates, words) in [
        (Updates::Known(Vec::new()), "沒有更新"),
        (Updates::NoFolder, "還沒選資料夾"),
        (Updates::NoSetup, "沒有找到"),
        (Updates::Unasked, "沒有自動查看"),
        (Updates::Unreadable, "讀不到資料夾"),
        (Updates::Failed, "無法查看"),
        (Updates::Late, "查看太久，請直接開啟"),
        (Updates::Unclear(2), "2 個工具的安裝狀態不明"),
        (Updates::Unusable(2), "2 個發佈檔無法使用"),
        (Updates::Looking, "正在查看…"),
    ] {
        hub.set_updates(updates, 100);
        assert_eq!(setup_row(&hub).trailing, words);
        assert_eq!(hub.rows.entries().count(), rows);
    }
    let found = vec![update("FastPdf", Some("1.8.0"), "1.9.0"), update("FastHub", None, "1.9.0")];
    hub.set_updates(Updates::Known(found), 100);
    assert_eq!(setup_row(&hub).trailing, "2 項更新");
    assert_eq!(hub.rows.entries().count(), rows + 2);
    let pdf = row_of(&hub, &Entry::Setting(Setting::Update("FastPdf")));
    assert_eq!((&*pdf.text, &*pdf.detail, &*pdf.trailing), ("FastPdf", "1.8.0 → 1.9.0", "可更新"));
    let own = row_of(&hub, &Entry::Setting(Setting::Update("FastHub")));
    assert_eq!((&*own.detail, &*own.trailing), ("重裝 1.9.0", "需重新安裝"));
    assert_eq!(hub.rows.entries().nth(2), Some(&Entry::Setting(Setting::Update("FastPdf"))));
}

#[test]
fn an_unclear_state_is_put_right_in_fast_setup() {
    let (mut hub, _) = settings();
    hub.set_updates(Updates::Unclear(1), 0);
    assert_eq!(setup_row(&hub).trailing, "1 個工具的安裝狀態不明");
    assert_eq!(setup_row(&hub).detail, "按下開啟 FastSetup 修復");
    assert_eq!(hub.press(Press::Enter, 1000), [Act::OpenSetup], "it is the first row");
}

#[test]
fn enter_on_an_update_opens_fast_setup_once() {
    for chosen in [Setting::Setup, Setting::Update("FastPdf")] {
        let (mut hub, _) = settings();
        hub.set_updates(Updates::Known(vec![update("FastPdf", Some("1.8.0"), "1.9.0")]), 0);
        go_to(&mut hub, |entry| *entry == Entry::Setting(chosen.clone()));
        assert_eq!(hub.hints().first(), Some(&("Enter", "開啟", Press::Enter)));
        assert_eq!(hub.press(Press::Enter, 1000), [Act::OpenSetup]);
        assert_eq!(hub.press(Press::Enter, 1001), [], "an impatient second Enter does nothing");
        assert_eq!(hub.press(Press::Delete, 1002), []);
        assert_eq!(hub.setup_opened(true, 1003), [Act::Close]);
    }
}

#[test]
fn a_fast_setup_that_was_not_asked_is_opened_from_its_row() {
    let (mut hub, _) = settings();
    hub.set_updates(Updates::Unasked, 0);
    assert_eq!(setup_row(&hub).detail, "按下開啟 FastSetup 查看");
    assert_eq!(hub.press(Press::Enter, 1000), [Act::OpenSetup]);
}

#[test]
fn a_fast_setup_that_does_not_start_is_told() {
    let (mut hub, _) = settings();
    assert_eq!(hub.press(Press::Enter, 0), [Act::OpenSetup], "it is the first row");
    assert_eq!(hub.setup_opened(false, 10), []);
    assert_eq!(hub.notice(), Some("無法開啟 FastSetup"));
    assert_eq!(hub.press(Press::Enter, 20), [Act::OpenSetup], "and it can be tried again");
    hub.closed();
    assert_eq!(hub.setup_opened(false, 30), [Act::Tell("無法開啟 FastSetup".into())]);
}

#[test]
fn a_slow_start_of_fast_setup_does_not_close_what_was_opened_since() {
    let (mut hub, _) = settings();
    assert_eq!(hub.press(Press::Enter, 0), [Act::OpenSetup]);
    hub.closed();
    hub.open(Mode::Clipboard, 10, TODAY);
    assert_eq!(hub.setup_opened(true, 20), []);
    assert_eq!(hub.setup_opened(true, 21), [], "nothing is waited for any more");
}

#[test]
fn a_missing_fast_setup_is_told() {
    let (mut hub, _) = settings();
    hub.set_updates(Updates::NoSetup, 0);
    assert_eq!(hub.press(Press::Enter, 1000), []);
    assert_eq!(hub.notice(), Some("找不到 FastSetup。它要放在 FastHub 旁邊的資料夾。"));
}

#[test]
fn the_choice_stays_when_updates_come_in() {
    let (mut hub, _) = settings();
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Records));
    hub.set_updates(Updates::Known(vec![update("FastPdf", None, "1.9.0")]), 1000);
    assert_eq!(hub.press(Press::Enter, 1001), [Act::Save], "still the same setting");
    // The rows have moved under the pointer.
    let view = View::new((1500.0, 900.0));
    view.place(&mut hub);
    hub.set_updates(Updates::Known(Vec::new()), 2000);
    let at = hub.list.row_rect(1).unwrap();
    let (x, y) = (at.x + 5.0, at.y + 5.0);
    assert_eq!(hub.mouse(Event::Down(x, y), 2001), []);
    assert_eq!(hub.mouse(Event::Up(x, y), 2002), []);
}

#[test]
fn updates_that_come_elsewhere_are_kept_out_of_the_way() {
    let mut hub = open(Mode::Search);
    let asks = ask(&mut hub, "report");
    answer(&mut hub, &asks, vec![item("a", "report.xlsx")], Vec::new());
    hub.set_updates(Updates::Known(vec![update("FastPdf", None, "1.9.0")]), 1600);
    assert!(!hub.rows.entries().any(|entry| matches!(entry, Entry::Setting(_))));
    assert_eq!(errand(&hub.press(Press::Enter, 1601)).tool, Program::FastFiles);
}

const KEYS_HEADING: Entry = Entry::Heading("快速鍵，在任何程式都有效");

#[test]
fn portable_settings_reject_invalid_locations_and_keep_the_previous_choice() {
    let mut hub = hub_without_setup();
    hub.open(Mode::Settings, 0, TODAY);
    let file = r"C:\Tools\FastNotes.exe";
    assert_eq!(hub.located(Program::FastNotes, file.into()), [Act::Save]);
    for wrong in [r"\\server\FastNotes.exe", "FastNotes.exe", r"C:\Tools\FastNotes.txt"] {
        assert!(hub.located(Program::FastNotes, wrong.into()).is_empty());
        assert!(hub.notice().is_some());
        assert_eq!(hub.settings().tools["FastNotes"], file);
    }
}

#[test]
fn a_notice_gets_six_seconds_after_a_slow_dialog_but_not_after_every_refresh() {
    let mut hub = open(Mode::Settings);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Tool(Program::FastNotes)));
    assert_eq!(hub.press(Press::Enter, 100), [Act::Locate(Program::FastNotes)]);
    assert!(hub.located(Program::FastNotes, "not-a-path".into()).is_empty());
    hub.notice_shown(10_000);
    assert_eq!(hub.next_time(10_000), Some(16_000));
    hub.notice_shown(15_000);
    hub.tick(15_999);
    assert!(hub.notice().unwrap().contains(".exe"));
    hub.tick(16_000);
    assert_eq!(hub.notice(), None);
}

#[test]
fn without_fast_setup_nothing_is_said_about_installing() {
    let mut hub = hub_without_setup();
    hub.open(Mode::Settings, 0, TODAY);
    for updates in [Updates::NoSetup, Updates::Known(vec![update("FastPdf", None, "1.9.0")])] {
        hub.set_updates(updates, 100);
        assert_eq!(hub.rows.entries().next(), Some(&KEYS_HEADING));
        assert!(!hub.rows.entries().any(|entry| matches!(
            entry,
            Entry::Heading("安裝與更新") | Entry::Setting(Setting::Setup | Setting::Update(_))
        )));
    }

    hub.open(Mode::Search, 200, TODAY);
    let asks = ask(&mut hub, "update");
    answer(&mut hub, &asks, Vec::new(), Vec::new());
    assert!(!hub.rows.entries().any(|entry| matches!(entry, Entry::Line(Line::Command(..)))));
}

#[test]
fn a_fast_setup_found_while_the_settings_are_open_comes_in_above() {
    let mut hub = hub_without_setup();
    hub.open(Mode::Settings, 0, TODAY);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Records));
    hub.set_has_setup(true, 1000);
    assert_eq!(hub.rows.entries().next(), Some(&Entry::Heading("安裝與更新")));
    assert_eq!(hub.rows.entries().nth(1), Some(&Entry::Setting(Setting::Setup)));
    assert_eq!(hub.press(Press::Enter, 1001), [Act::Save], "still the same setting");
}

#[test]
fn enter_waits_a_moment_when_the_row_for_fast_setup_goes() {
    let (mut hub, _) = settings();
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Setup));
    hub.set_has_setup(false, 1000);
    assert_eq!(hub.press(Press::Enter, 1001), []);
    assert_eq!(hub.press(Press::Enter, 1399), []);
    assert_ne!(hub.press(Press::Enter, 1400), []);
}

#[test]
fn enter_waits_a_moment_when_the_chosen_update_goes() {
    let (mut hub, _) = settings();
    hub.set_updates(Updates::Known(vec![update("FastPdf", None, "1.9.0")]), 0);
    go_to(&mut hub, |entry| *entry == Entry::Setting(Setting::Update("FastPdf")));
    hub.set_updates(Updates::Known(Vec::new()), 1000);
    assert_eq!(hub.press(Press::Enter, 1001), []);
    assert_eq!(hub.press(Press::Enter, 1399), []);
    assert_ne!(hub.press(Press::Enter, 1400), []);
}

const START_MENU: Entry = Entry::Setting(Setting::StartMenu);

/// The settings with the row for the start menu chosen, after the look at the start found `is_there`.
fn start_menu(is_there: bool) -> Hub {
    let mut hub = hub();
    assert_eq!(hub.start_menu_is(None, Some(is_there), 0), []);
    hub.open(Mode::Settings, 0, TODAY);
    go_to(&mut hub, |entry| *entry == START_MENU);
    hub
}

#[test]
fn nothing_is_changed_while_the_start_menu_is_looked_at() {
    let (mut hub, _) = settings();
    let at = hub.rows.entries().position(|entry| *entry == Entry::Setting(Setting::Autostart)).unwrap();
    assert_eq!(hub.rows.entries().nth(at + 1), Some(&START_MENU));
    assert_eq!(row_of(&hub, &START_MENU).text, "顯示在開始功能表");
    assert_eq!(row_of(&hub, &START_MENU).trailing, "處理中");
    go_to(&mut hub, |entry| *entry == START_MENU);
    assert_eq!(hub.press(Press::Enter, 1), []);
}

#[test]
fn a_change_of_the_start_menu_is_saved_once() {
    let mut hub = start_menu(true);
    assert_eq!(row_of(&hub, &START_MENU).trailing, "開");
    // The wish is saved first, and only then is the entry changed.
    assert_eq!(hub.press(Press::Enter, 1), [Act::Save, Act::StartMenu(false)]);
    assert!(!hub.settings().start_menu);
    assert_eq!(row_of(&hub, &START_MENU).trailing, "處理中");
    assert_eq!(hub.press(Press::Enter, 2), [], "an impatient second Enter does nothing");
    assert_eq!(hub.start_menu_is(Some(false), Some(false), 3), []);
    assert!(!hub.settings().start_menu);
    assert_eq!(row_of(&hub, &START_MENU).trailing, "關");

    assert_eq!(hub.press(Press::Enter, 4), [Act::Save, Act::StartMenu(true)]);
    assert_eq!(hub.start_menu_is(Some(true), Some(true), 5), []);
    assert!(hub.settings().start_menu);
}

#[test]
fn nothing_is_saved_for_a_wish_that_the_settings_hold_already() {
    // The entry is gone though it is wished.
    let mut hub = start_menu(false);
    assert!(hub.settings().start_menu);
    assert_eq!(hub.press(Press::Enter, 1), [Act::StartMenu(true)]);
    assert_eq!(hub.start_menu_is(Some(true), Some(true), 2), []);
    assert!(hub.settings().start_menu);
}

#[test]
fn a_start_menu_that_cannot_be_changed_is_told() {
    for is_there in [None, Some(true)] {
        let mut hub = start_menu(true);
        assert_eq!(hub.press(Press::Enter, 1), [Act::Save, Act::StartMenu(false)]);
        // The setting from before is put back and saved.
        assert_eq!(hub.start_menu_is(Some(false), is_there, 2), [Act::Save]);
        assert_eq!(hub.notice(), Some("Windows 不允許變更這項設定"));
        assert!(hub.settings().start_menu);
        // When it cannot be told, it shows what it showed before the wish.
        assert_eq!(row_of(&hub, &START_MENU).trailing, "開");
    }
    let mut hub = start_menu(false);
    assert_eq!(hub.press(Press::Enter, 1), [Act::StartMenu(true)]);
    hub.closed();
    let words = "Windows 不允許變更這項設定".into();
    assert_eq!(hub.start_menu_is(Some(true), None, 2), [Act::Tell(words)]);
}

#[test]
fn a_wish_to_show_in_the_start_menu_that_fails_is_taken_back() {
    let mut hub = start_menu(true);
    assert_eq!(hub.press(Press::Enter, 1), [Act::Save, Act::StartMenu(false)]);
    assert_eq!(hub.start_menu_is(Some(false), Some(false), 2), []);
    assert_eq!(hub.press(Press::Enter, 3), [Act::Save, Act::StartMenu(true)]);
    hub.closed();
    let words = "Windows 不允許變更這項設定".into();
    assert_eq!(hub.start_menu_is(Some(true), Some(false), 4), [Act::Save, Act::Tell(words)]);
    assert!(!hub.settings().start_menu);
}

#[test]
fn the_look_at_the_start_menu_says_and_saves_nothing() {
    for is_there in [None, Some(false), Some(true)] {
        let mut hub = open(Mode::Settings);
        assert_eq!(hub.start_menu_is(None, is_there, 1), []);
        assert_eq!(hub.notice(), None);
        assert!(hub.settings().start_menu);
        let words = match is_there {
            Some(true) => "開",
            Some(false) => "關",
            None => "無法確認",
        };
        assert_eq!(row_of(&hub, &START_MENU).trailing, words);
        hub.closed();
        assert_eq!(hub.start_menu_is(None, is_there, 2), []);
    }
}

#[test]
fn a_start_menu_that_could_not_be_looked_at_can_be_tried_again() {
    let mut hub = hub();
    assert_eq!(hub.start_menu_is(None, None, 0), []);
    hub.open(Mode::Settings, 0, TODAY);
    go_to(&mut hub, |entry| *entry == START_MENU);
    assert_eq!(row_of(&hub, &START_MENU).trailing, "無法確認");
    assert_eq!(row_of(&hub, &START_MENU).detail, "按下會加入開始功能表");

    assert_eq!(hub.press(Press::Enter, 1), [Act::StartMenu(true)]);
    assert_eq!(row_of(&hub, &START_MENU).trailing, "處理中");
    assert_eq!(hub.press(Press::Enter, 2), []);
    // Still not told: as before the wish.
    assert_eq!(hub.start_menu_is(Some(true), None, 3), []);
    assert_eq!(hub.notice(), Some("Windows 不允許變更這項設定"));
    assert_eq!(row_of(&hub, &START_MENU).trailing, "無法確認");

    assert_eq!(hub.press(Press::Enter, 4), [Act::StartMenu(true)]);
    assert_eq!(hub.start_menu_is(Some(true), Some(true), 5), []);
    assert_eq!(row_of(&hub, &START_MENU).trailing, "開");
}
