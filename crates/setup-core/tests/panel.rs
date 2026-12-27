//! What the window shows and does, without a window.
use std::{io, path::PathBuf};

use fastsetup_core::{
    panel::{clean, Act, Button, Ended, Panel, Stage, Tone},
    Found, Installed, Kind, Look, Offer, Product, Refusal, Release, Version,
};

mod common;
use common::*;

use Product::{FastEdit as EDIT, FastHub as HUB, FastSetup as SETUP, FastVault as VAULT};

fn version(text: &str) -> Version {
    Version::try_from(text.to_owned()).unwrap()
}

fn is(text: &str) -> Option<Installed> {
    Some(Installed::Version(version(text)))
}

const NO: Option<Installed> = Some(Installed::No);
const UNCLEAR: Option<Installed> = Some(Installed::Unclear);

fn found(product: Product, text: &str) -> Found {
    let signer = Signer::new();
    let exe = format!("{product}.exe");
    let (list, _) = pack(product.name(), text, &[(&exe, "x")]);
    let release = Release::read(signer.sign(&list.to_string()), &[signer.key()]).unwrap();
    Found { release, archive: PathBuf::from("x.zip") }
}

fn offer(product: Product, installed: Option<Installed>, offered: &str, kind: Kind) -> Offer {
    let release = (!offered.is_empty()).then(|| found(product, offered));
    Offer { product, installed, release, kind }
}

fn look(offers: Vec<Offer>) -> Look {
    Look { offers, unusable: Vec::new(), trouble: None }
}

/// Nothing installed.
fn first() -> Look {
    look(vec![
        offer(SETUP, NO, "1.0.0", Kind::New),
        offer(HUB, NO, "1.0.0", Kind::New),
        offer(PDF, NO, "1.9.0", Kind::New),
    ])
}

fn mixed() -> Look {
    look(vec![
        offer(SETUP, NO, "1.0.0", Kind::New),
        offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair),
        offer(PDF, is("1.8.0"), "1.9.0", Kind::Update),
        offer(EDIT, UNCLEAR, "1.0.0", Kind::Finish),
        offer(VAULT, NO, "1.0.0", Kind::New),
    ])
}

fn ready(look: &Look, running: &[Product]) -> Panel {
    let mut panel = Panel::new(r"C:\Program Files\Fast".to_owned());
    panel.set_folder(Some(r"D:\releases".to_owned()));
    panel.looked(look, running);
    panel
}

fn chosen(panel: &Panel) -> Vec<Product> {
    panel.lines().iter().filter(|line| line.is_chosen).map(|line| line.product).collect()
}

fn main_words(panel: &Panel) -> (String, bool) {
    let face = panel.face(Button::Main);
    (face.words, face.is_enabled)
}

fn row(panel: &Panel, product: Product) -> usize {
    panel.lines().iter().position(|line| line.product == product).unwrap()
}

#[test]
fn a_first_installation_takes_everything() {
    let panel = ready(&first(), &[]);
    assert_eq!(chosen(&panel), [SETUP, HUB, PDF]);
    assert_eq!(main_words(&panel), ("安裝 3 項".to_owned(), true));
    assert_eq!(panel.status(), ("勾選要安裝的工具。", Tone::Plain));
    assert_eq!(panel.folder(), Some(r"D:\releases"));
}

#[test]
fn later_only_what_is_to_be_updated_and_fast_setup() {
    let panel = ready(&mixed(), &[]);
    assert_eq!(chosen(&panel), [SETUP, PDF, EDIT]);
    assert_eq!(panel.status(), ("有 1 項可以更新。", Tone::Plain));
    let states: Vec<_> = panel.lines().iter().map(|line| (line.state.as_str(), line.tone, line.can_choose)).collect();
    assert_eq!(
        states,
        [
            ("可安裝 1.0.0", Tone::Plain, true),
            ("已是最新 1.0.0", Tone::Dim, true),
            ("1.8.0 → 1.9.0", Tone::Good, true),
            ("沒有裝好，可重裝 1.0.0", Tone::Warning, true),
            ("可安裝 1.0.0", Tone::Plain, true),
        ]
    );
    assert_eq!(panel.lines()[row(&panel, PDF)].about, "閱讀與編輯 PDF");
}

#[test]
fn lines_that_cannot_be_chosen() {
    let older = |installed: &str, offered: &str| {
        Kind::Refused(Refusal::Older { installed: version(installed), offered: version(offered) })
    };
    let look = look(vec![
        offer(SETUP, is("1.0.0"), "", Kind::Alone),
        offer(HUB, UNCLEAR, "", Kind::Alone),
        offer(PDF, is("1.9.0"), "1.8.0", older("1.9.0", "1.8.0")),
        offer(EDIT, NO, "1.8.0", older("1.9.0", "1.8.0")),
        offer(Product::FastFiles, NO, "1.0.0", Kind::NoArchive),
        offer(VAULT, None, "", Kind::Refused(Refusal::StateDamaged(VAULT))),
    ]);
    let mut panel = ready(&look, &[]);
    let states: Vec<_> = panel.lines().iter().map(|line| (line.state.clone(), line.tone)).collect();
    let damaged = Refusal::StateDamaged(VAULT).to_string();
    let removed = Refusal::Older { installed: version("1.9.0"), offered: version("1.8.0") }.to_string();
    let expected = [
        ("已安裝 1.0.0", Tone::Dim),
        ("沒有裝好", Tone::Warning),
        ("已安裝 1.9.0，資料夾裡是較舊的 1.8.0", Tone::Dim),
        (&removed, Tone::Warning),
        ("缺少壓縮檔", Tone::Warning),
        (&damaged, Tone::Warning),
    ];
    assert_eq!(states, expected.map(|(state, tone)| (state.to_owned(), tone)));
    for index in 0..10 {
        panel.toggle(index);
    }
    assert!(panel.lines().iter().all(|line| !line.can_choose && !line.is_chosen));
    assert_eq!(main_words(&panel), ("安裝".to_owned(), false));
    assert!(panel.press(Button::Main).is_empty());
    // What cannot be told is not taken as not installed.
    panel.select(Some(row(&panel, VAULT)));
    assert!(panel.face(Button::Remove).is_enabled);
}

#[test]
fn choices_stay_after_looking_again() {
    let mut panel = ready(&mixed(), &[]);
    panel.toggle(row(&panel, PDF));
    panel.toggle(row(&panel, HUB));
    panel.toggle(row(&panel, EDIT));
    assert_eq!(chosen(&panel), [SETUP, HUB]);
    assert_eq!(panel.press(Button::Again), [Act::Look]);
    panel.looked(&mixed(), &[]);
    assert_eq!(chosen(&panel), [SETUP, HUB]);

    // Another version of one, another kind of the other: the default again.
    let mut changed = mixed();
    changed.offers[1] = offer(HUB, is("0.9.0"), "1.0.0", Kind::Update);
    changed.offers[2] = offer(PDF, is("1.8.0"), "2.0.0", Kind::Update);
    panel.press(Button::Again);
    panel.looked(&changed, &[]);
    assert_eq!(chosen(&panel), [SETUP, HUB, PDF]);
}

#[test]
fn an_installation_from_start_to_end() {
    let mut panel = ready(&mixed(), &[]);
    panel.toggle(row(&panel, HUB));
    assert_eq!(panel.press(Button::Main), [Act::Install(vec![SETUP, HUB, PDF, EDIT])]);
    assert!(panel.press(Button::Main).is_empty(), "never twice");
    assert_eq!(panel.stage(), Stage::Copying);
    for button in [Button::Folder, Button::Again, Button::Remove, Button::Main] {
        assert!(!panel.face(button).is_enabled, "{button:?}");
        assert!(panel.press(button).is_empty());
    }
    panel.toggle(row(&panel, VAULT));
    assert!(!chosen(&panel).contains(&VAULT));
    panel.copying(PDF, 1, 2);
    assert_eq!(panel.status().0, "正在複製 FastPdf（1／2）…");
    assert!(panel.face(Button::Cancel).is_shown && panel.may_close());
    panel.raising();
    assert_eq!(panel.status().0, "正在安裝。Windows 詢問時請選「是」。");
    assert!(!panel.may_close() && !panel.face(Button::Close).is_enabled && !panel.face(Button::Cancel).is_shown);
    assert!(panel.escape().is_empty() && panel.press(Button::Close).is_empty());

    let ended = Ended { is_done: true, text: "FastPdf　已安裝\r\nFastHub　已安裝\n".to_owned() };
    assert_eq!(panel.ended(ended), [Act::Look]);
    assert_eq!(panel.stage(), Stage::Looking);
    let after =
        look(vec![offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair), offer(PDF, is("1.9.0"), "1.9.0", Kind::Repair)]);
    panel.looked(&after, &[]);
    assert_eq!(panel.status(), ("已安裝 FastSetup、FastHub、FastPdf、FastEdit。", Tone::Good));
    // The repair that was asked for is done, so it is not chosen any more.
    assert_eq!(chosen(&panel), []);
    assert_eq!(main_words(&panel), ("開啟 FastHub".to_owned(), true));
    assert_eq!(panel.press(Button::Main), [Act::Open(HUB)]);
    assert!(panel.press(Button::Main).is_empty(), "never twice");

    // The next thing the user does ends the report.
    panel.toggle(0);
    assert_eq!(panel.status(), ("已安裝的工具都是最新的。", Tone::Plain));
}

#[test]
fn the_report_stays_when_not_everything_was_done() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    let text = "FastPdf　已安裝\r\nFastEdit　簽章\u{202e}不符\n".to_owned();
    panel.ended(Ended { is_done: false, text });
    panel.looked(&mixed(), &[]);
    assert_eq!(panel.status(), ("FastPdf　已安裝\nFastEdit　簽章\u{fffd}不符", Tone::Warning));
}

#[test]
fn a_removal_that_was_done_says_so_in_one_sentence() {
    let mut panel = ready(&mixed(), &[]);
    panel.select(Some(row(&panel, PDF)));
    panel.press(Button::Remove);
    panel.press(Button::Main);
    assert_eq!(panel.ended(Ended { is_done: true, text: "FastPdf　已移除\n".to_owned() }), [Act::Look]);
    panel.looked(&mixed(), &[]);
    assert_eq!(panel.status(), ("已移除 FastPdf。", Tone::Good));
}

#[test]
fn at_most_eight_lines_of_a_report() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    panel.ended(Ended { is_done: false, text: "a\n".repeat(20) });
    panel.looked(&mixed(), &[]);
    assert_eq!(panel.status(), (["a"; 8].join("\n").as_str(), Tone::Warning));
}

#[test]
fn fast_hub_is_opened_only_when_it_is_installed_and_not_running() {
    let repair = || look(vec![offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair)]);
    assert_eq!(main_words(&ready(&repair(), &[])), ("開啟 FastHub".to_owned(), true));
    assert_eq!(main_words(&ready(&repair(), &[HUB])), ("安裝".to_owned(), false));
    let unclear = look(vec![offer(HUB, UNCLEAR, "", Kind::Alone)]);
    assert_eq!(main_words(&ready(&unclear, &[])), ("安裝".to_owned(), false));
}

#[test]
fn escape_and_closing_in_every_stage() {
    let mut panel = Panel::new("root".to_owned());
    assert_eq!(panel.stage(), Stage::Looking);
    assert!(panel.may_close() && panel.escape() == [Act::Close]);
    for button in [Button::Again, Button::Remove, Button::Main] {
        assert!(!panel.face(button).is_enabled, "{button:?}");
    }
    panel.looked(&mixed(), &[]);
    assert!(panel.may_close() && panel.escape() == [Act::Close]);

    panel.select(Some(row(&panel, PDF)));
    panel.press(Button::Remove);
    assert!(panel.may_close());
    assert!(panel.escape().is_empty());
    assert_eq!(panel.stage(), Stage::Ready);

    panel.press(Button::Main);
    assert!(panel.may_close());
    assert_eq!(panel.escape(), [Act::StopCopying]);
    assert!(panel.escape().is_empty() && panel.press(Button::Cancel).is_empty(), "stopped once");
    panel.copying(PDF, 2, 2);
    assert_eq!(panel.status().0, "正在取消…");
    panel.raising();
    assert!(!panel.may_close() && panel.escape().is_empty());
}

#[test]
fn removal_needs_a_second_press() {
    let mut panel = ready(&mixed(), &[]);
    assert!(!panel.face(Button::Remove).is_enabled, "nothing selected");
    panel.select(Some(row(&panel, VAULT)));
    assert!(!panel.face(Button::Remove).is_enabled, "not installed");
    panel.select(Some(row(&panel, PDF)));
    assert!(panel.press(Button::Remove).is_empty());
    assert_eq!(panel.stage(), Stage::AskingToRemove(PDF));
    assert_eq!(panel.status().0, "要移除 FastPdf 嗎？只刪除程式，設定與資料會留著。");
    let face = panel.face(Button::Main);
    assert!(face.words == "移除 FastPdf" && face.is_danger && face.is_enabled);
    assert!(panel.face(Button::Cancel).is_shown);
    assert!(panel.press(Button::Remove).is_empty());

    // Selecting another line drops the question.
    panel.select(Some(row(&panel, HUB)));
    assert_eq!(panel.stage(), Stage::Ready);
    panel.select(Some(row(&panel, PDF)));
    panel.press(Button::Remove);
    assert!(panel.press(Button::Cancel).is_empty());
    assert_eq!(panel.stage(), Stage::Ready);

    panel.press(Button::Remove);
    assert_eq!(panel.press(Button::Main), [Act::Remove(PDF)]);
    assert!(panel.press(Button::Main).is_empty());
    assert!(!panel.may_close());
    assert_eq!(panel.status().0, "正在移除 FastPdf。Windows 詢問時請選「是」。");
    panel.raising();
    assert_eq!(panel.status().0, "正在移除 FastPdf。Windows 詢問時請選「是」。");
}

#[test]
fn fast_setup_does_not_remove_itself() {
    let mut panel = ready(&look(vec![offer(SETUP, is("1.0.0"), "1.0.0", Kind::Repair)]), &[]);
    panel.select(Some(0));
    assert!(panel.press(Button::Remove).is_empty());
    assert_eq!(panel.stage(), Stage::Ready);
    assert_eq!(
        panel.status().0,
        r"FastSetup 不能移除自己。要完全移除時，先移除其他工具，再以系統管理員身分刪除 C:\Program Files\Fast 資料夾。"
    );
}

#[test]
fn running_programs_are_named() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    panel.blocked(vec![PDF]);
    assert_eq!(panel.stage(), Stage::Ready);
    assert_eq!(panel.status(), ("請先存檔並關閉 FastPdf，再試一次。", Tone::Warning));
    let line = &panel.lines()[row(&panel, PDF)];
    assert_eq!((line.state.as_str(), line.tone), ("執行中，請先關閉", Tone::Warning));
    panel.press(Button::Main);
    assert_eq!(panel.lines()[row(&panel, PDF)].state, "1.8.0 → 1.9.0");
    panel.blocked(vec![HUB, PDF]);
    assert_eq!(
        panel.status().0,
        "請先存檔並關閉 FastHub、FastPdf，再試一次。\n在工作列右下角的 FastHub 圖示按右鍵，選「結束 FastHub」。"
    );
}

#[test]
fn a_fast_hub_that_blocked_is_not_offered_to_be_opened() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    panel.blocked(vec![HUB]);
    for product in chosen(&panel) {
        panel.choose(product, false);
    }
    assert_eq!(main_words(&panel), ("安裝".to_owned(), false));
    // The next look says anew what runs.
    panel.press(Button::Again);
    panel.looked(&mixed(), &[]);
    assert_eq!(main_words(&panel), ("開啟 FastHub".to_owned(), true));
}

#[test]
fn a_newer_installation_counts_as_current() {
    let newer = || {
        let older = Kind::Refused(Refusal::Older { installed: version("2.0.0"), offered: version("1.9.0") });
        offer(PDF, is("2.0.0"), "1.9.0", older)
    };
    let current = "已安裝的工具都是最新的。";
    assert_eq!(ready(&look(vec![newer()]), &[]).status().0, current);
    let with_current = look(vec![newer(), offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair)]);
    assert_eq!(ready(&with_current, &[]).status().0, current);
    // A tool that is not installed does not change what is said about the installed ones.
    let with_new =
        look(vec![newer(), offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair), offer(EDIT, NO, "1.0.0", Kind::New)]);
    let panel = ready(&with_new, &[]);
    assert_eq!(panel.status().0, current);
    assert!(!panel.lines()[row(&panel, PDF)].can_choose);
}

#[test]
fn what_the_status_says() {
    let mut panel = Panel::new("root".to_owned());
    assert_eq!(panel.status().0, "正在查看…");
    panel.looked(&look(Vec::new()), &[]);
    assert_eq!(panel.status().0, "請選擇放安裝檔的資料夾。");
    assert_eq!(panel.press(Button::Folder), [Act::ChooseFolder]);
    panel.set_folder(Some("D:\\a\u{202e}b".to_owned()));
    assert_eq!(panel.folder(), Some("D:\\a\u{fffd}b"));
    assert_eq!(panel.stage(), Stage::Looking);
    panel.looked(&look(Vec::new()), &[]);
    assert_eq!(panel.status(), ("這個資料夾裡沒有安裝檔（.fastsig 與 .zip）。", Tone::Warning));

    let mut unusable = mixed();
    unusable.unusable =
        vec![("x\u{202e}gpj.fastsig".to_owned(), Refusal::Signature), ("y.fastsig".to_owned(), Refusal::Unreadable)];
    let panel = ready(&unusable, &[]);
    let expected = format!("有 1 項可以更新。\n2 個發佈檔不能使用：x\u{fffd}gpj.fastsig，{}", Refusal::Signature);
    assert_eq!(panel.status(), (expected.as_str(), Tone::Warning));

    // Something that is not installed properly is not "all up to date".
    let odd = look(vec![offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair), offer(PDF, UNCLEAR, "", Kind::Alone)]);
    assert_eq!(ready(&odd, &[]).status().0, "勾選要安裝的工具。");
}

#[test]
fn a_folder_that_cannot_be_read_hides_nothing_installed() {
    let mut panel = ready(&mixed(), &[]);
    panel.toggle(row(&panel, PDF));
    panel.press(Button::Again);
    let mut troubled = look(vec![offer(HUB, is("1.0.0"), "", Kind::Alone), offer(PDF, is("1.8.0"), "", Kind::Alone)]);
    troubled.trouble = Some(io::Error::other("gone\u{7}"));
    panel.looked(&troubled, &[]);
    assert_eq!(panel.status(), ("無法讀取資料夾：gone\u{fffd}", Tone::Problem));
    assert_eq!(chosen(&panel), []);
    panel.select(Some(row(&panel, PDF)));
    assert_eq!(panel.status().1, Tone::Problem);
    panel.press(Button::Remove);
    assert_eq!(panel.press(Button::Main), [Act::Remove(PDF)]);
    // What the user chose is still there when the folder is back.
    panel.ended(Ended { is_done: false, text: String::new() });
    panel.looked(&mixed(), &[]);
    assert_eq!(chosen(&panel), [SETUP, EDIT]);
}

#[test]
fn a_late_look_changes_nothing() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    panel.looked(&first(), &[]);
    assert_eq!(panel.stage(), Stage::Copying);
    assert_eq!(panel.lines().len(), 5);
}

#[test]
fn nothing_invisible_is_shown() {
    let bad = [
        '\0',
        '\n',
        '\t',
        '\u{7f}',
        '\u{9f}',
        '\u{200b}',
        '\u{200f}',
        '\u{202a}',
        '\u{202e}',
        '\u{2060}',
        '\u{206f}',
        '\u{feff}',
        '\u{61c}',
        '\u{ad}',
        '\u{180e}',
        '\u{2028}',
        '\u{2029}',
        '\u{e0000}',
        '\u{e0041}',
        '\u{e007f}',
        '\u{34f}',
        '\u{115f}',
        '\u{1160}',
        '\u{2800}',
        '\u{3164}',
        '\u{ffa0}',
        '\u{fff9}',
        '\u{fffb}',
    ];
    for character in bad {
        assert_eq!(clean(&format!("a{character}b")), "a\u{fffd}b", "{character:?}");
    }
    assert_eq!(clean("安裝 FastPdf　1.0"), "安裝 FastPdf 1.0");
}

#[test]
fn a_run_of_blanks_is_one_space() {
    assert_eq!(clean("a.pdf \u{3000}\u{a0}\u{2003}   .exe"), "a.pdf .exe");
    assert_eq!(clean(" a "), " a ");
}

#[test]
fn a_selector_is_seen_only_behind_what_it_shapes() {
    for selector in ['\u{fe00}', '\u{fe0f}', '\u{e0100}', '\u{e01ef}'] {
        assert_eq!(clean(&format!("葛{selector}")), format!("葛{selector}"), "{selector:?}");
        for before in ["", " ", "\u{200b}", "葛\u{fe00}"] {
            let shown = clean(&format!("{before}{selector}"));
            assert_eq!(shown.chars().last(), Some('\u{fffd}'), "{before:?} {selector:?}");
        }
    }
}

#[test]
fn a_long_file_name_loses_its_middle() {
    let said = |name: &str| {
        let mut look = mixed();
        look.unusable = vec![(name.to_owned(), Refusal::Signature)];
        ready(&look, &[]).status().0.to_owned()
    };
    let whole = format!("{}.fastsig", "a".repeat(52));
    assert!(said(&whole).contains(&format!("：{whole}，")), "60 characters stay");
    let long = format!("{}{}.exe.fastsig", "名".repeat(100), "z".repeat(10));
    let cut = format!("{}…{}.exe.fastsig", "名".repeat(39), "z".repeat(8));
    assert!(said(&long).contains(&format!("：{cut}，")), "{}", said(&long));
}

#[test]
fn a_report_line_keeps_its_length_and_the_blank_after_the_name() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    let why = "長".repeat(100);
    panel.ended(Ended { is_done: false, text: format!("FastPdf　{why}  \u{3000}完\u{2800}\n沒有   回報\n") });
    panel.looked(&mixed(), &[]);
    assert_eq!(panel.status().0, format!("FastPdf　{why} 完\u{fffd}\n沒有 回報"));
}

#[test]
fn a_folder_can_be_chosen_while_looking() {
    let mut panel = Panel::new("root".to_owned());
    assert!(panel.set_folder(Some(r"\\server\releases".to_owned())));
    assert!(panel.face(Button::Folder).is_enabled);
    assert_eq!(panel.press(Button::Folder), [Act::ChooseFolder]);
    assert_eq!(panel.stage(), Stage::Looking);
    assert!(panel.may_close() && panel.face(Button::Close).is_enabled);
    assert!(panel.set_folder(Some(r"D:\releases".to_owned())));
    assert_eq!(panel.stage(), Stage::Looking);
    panel.looked(&first(), &[]);
    assert_eq!(panel.stage(), Stage::Ready);
}

#[test]
fn a_report_stays_when_the_folder_is_asked_for_and_not_chosen() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    panel.ended(Ended { is_done: false, text: "沒有回報".to_owned() });
    assert_eq!(panel.press(Button::Folder), [Act::ChooseFolder]);
    panel.looked(&mixed(), &[]);
    assert_eq!(panel.status().0, "沒有回報");
}

#[test]
fn no_folder_is_taken_while_installing() {
    let mut panel = ready(&mixed(), &[]);
    panel.press(Button::Main);
    assert!(!panel.set_folder(Some(r"E:\other".to_owned())));
    panel.raising();
    assert!(!panel.set_folder(None));
    assert_eq!(panel.folder(), Some(r"D:\releases"));
}

#[test]
fn a_question_after_a_cancelled_copy_can_be_taken_back() {
    // Cancelled in time, cancelled too late, and blocked by a running program after it was cancelled.
    for way in ["in time", "too late", "blocked"] {
        let mut panel = ready(&mixed(), &[]);
        panel.press(Button::Main);
        assert_eq!(panel.press(Button::Cancel), [Act::StopCopying]);
        assert!(!panel.face(Button::Cancel).is_enabled);
        match way {
            "blocked" => panel.blocked(vec![PDF]),
            _ => {
                if way == "too late" {
                    panel.raising();
                }
                panel.ended(Ended { is_done: false, text: "已取消。".to_owned() });
                panel.looked(&mixed(), &[]);
            }
        }
        panel.select(Some(row(&panel, PDF)));
        for is_escape in [true, false] {
            panel.press(Button::Remove);
            assert!(panel.face(Button::Cancel).is_enabled, "{way}");
            let acts = if is_escape { panel.escape() } else { panel.press(Button::Cancel) };
            assert!(acts.is_empty(), "{way}");
            assert_eq!(panel.stage(), Stage::Ready, "{way}");
        }
    }
}

fn status_after(panel: &mut Panel, look: &Look) -> String {
    panel.looked(look, &[]);
    panel.status().0.to_owned()
}

#[test]
fn a_report_stays_while_another_row_is_selected_during_the_look() {
    let mut panel = ready(&mixed(), &[]);
    panel.select(Some(row(&panel, PDF)));
    panel.press(Button::Main);
    panel.ended(Ended { is_done: false, text: "沒有完成：壞了".to_owned() });
    panel.select(Some(row(&panel, HUB)));
    assert_eq!(status_after(&mut panel, &mixed()), "沒有完成：壞了");
    panel.select(Some(row(&panel, PDF)));
    assert_ne!(panel.status().0, "沒有完成：壞了");
}

#[test]
fn nothing_to_choose_is_said() {
    let panel = ready(&look(vec![offer(PDF, NO, "1.9.0", Kind::NoArchive)]), &[]);
    assert_eq!(panel.status().0, "沒有可以安裝的項目，原因列在各工具的狀態。");
}

#[test]
fn what_was_done_of_a_failed_run_is_not_chosen_again() {
    let mut panel = ready(&mixed(), &[]);
    panel.choose(HUB, true);
    panel.choose(SETUP, true);
    let asked = chosen(&panel);
    assert!(asked.contains(&HUB) && asked.contains(&PDF));
    // Cancelled, or without a report: everything stays.
    panel.press(Button::Main);
    panel.ended(Ended { is_done: false, text: "已取消，沒有變更任何東西。".to_owned() });
    panel.looked(&mixed(), &[]);
    assert_eq!(chosen(&panel), asked);
    // The repair was done, the update was not.
    panel.press(Button::Main);
    panel.ended(Ended { is_done: false, text: format!("{HUB}\u{3000}已安裝\n{PDF}\u{3000}檔案不對\n") });
    panel.looked(&mixed(), &[]);
    let kept: Vec<Product> = asked.into_iter().filter(|product| *product != HUB).collect();
    assert_eq!(chosen(&panel), kept);
}

/// Four programs, none installed.
fn four() -> Look {
    let mut four = first();
    four.offers.push(offer(EDIT, NO, "1.0.0", Kind::New));
    four
}

#[test]
fn what_a_first_installation_did_not_do_stays_chosen() {
    let after = || {
        look(vec![
            offer(SETUP, is("1.0.0"), "1.0.0", Kind::Repair),
            offer(HUB, is("1.0.0"), "1.0.0", Kind::Repair),
            offer(PDF, NO, "1.9.0", Kind::New),
            offer(EDIT, NO, "1.0.0", Kind::New),
        ])
    };
    let mut panel = ready(&four(), &[]);
    assert_eq!(panel.press(Button::Main), [Act::Install(vec![SETUP, HUB, PDF, EDIT])]);
    // As `raised.rs` of FastSetup writes it.
    let report = format!(
        "{SETUP}\u{3000}已安裝\n{HUB}\u{3000}已安裝\n{PDF}\u{3000}{}\n{EDIT}\u{3000}{}\n",
        Refusal::Content,
        Refusal::InUse(EDIT)
    );
    panel.ended(Ended { is_done: false, text: report });
    panel.looked(&after(), &[]);
    assert_eq!(chosen(&panel), [PDF, EDIT]);
    // Cancelled, and then blocked by a running program.
    panel.press(Button::Main);
    panel.ended(Ended { is_done: false, text: "已取消，沒有變更任何東西。".to_owned() });
    panel.looked(&after(), &[]);
    assert_eq!(chosen(&panel), [PDF, EDIT]);
    panel.press(Button::Main);
    panel.blocked(vec![PDF]);
    panel.press(Button::Again);
    panel.looked(&after(), &[]);
    assert_eq!(chosen(&panel), [PDF, EDIT]);
}

#[test]
fn what_the_user_unticked_is_not_ticked_again() {
    let mut panel = ready(&four(), &[]);
    panel.toggle(row(&panel, EDIT));
    assert_eq!(panel.press(Button::Main), [Act::Install(vec![SETUP, HUB, PDF])]);
    panel.ended(Ended { is_done: false, text: format!("{SETUP}\u{3000}已安裝\n") });
    let mut after = four();
    after.offers[0] = offer(SETUP, is("1.0.0"), "1.0.0", Kind::Repair);
    panel.looked(&after, &[]);
    assert_eq!(chosen(&panel), [HUB, PDF]);
}

#[test]
fn removing_the_only_tool_does_not_tick_everything() {
    let mut before = first();
    before.offers[2] = offer(PDF, is("1.9.0"), "1.9.0", Kind::Repair);
    let mut panel = ready(&before, &[]);
    assert_eq!(chosen(&panel), [SETUP]);
    panel.select(Some(row(&panel, PDF)));
    panel.press(Button::Remove);
    assert_eq!(panel.press(Button::Main), [Act::Remove(PDF)]);
    panel.ended(Ended { is_done: true, text: format!("{PDF}\u{3000}已移除\n") });
    panel.looked(&first(), &[]);
    assert_eq!(chosen(&panel), [SETUP]);
    panel.press(Button::Again);
    panel.looked(&first(), &[]);
    assert_eq!(chosen(&panel), [SETUP]);
}

#[test]
fn a_wished_state_does_not_flip_back_and_follows_the_program() {
    let mut panel = ready(&mixed(), &[]);
    panel.choose(VAULT, true);
    panel.choose(VAULT, true);
    assert!(panel.lines()[row(&panel, VAULT)].is_chosen);
    // The order of the rows has changed.
    let mut turned = mixed();
    turned.offers.reverse();
    panel.press(Button::Again);
    panel.looked(&turned, &[]);
    panel.choose(VAULT, false);
    panel.choose(VAULT, false);
    assert!(!panel.lines()[row(&panel, VAULT)].is_chosen);
    assert!(panel.lines()[row(&panel, PDF)].is_chosen);
    // One that cannot be chosen is left alone, and so is what is said.
    let mut current = ready(&look(vec![offer(PDF, is("1.9.0"), "", Kind::Alone)]), &[]);
    current.choose(PDF, true);
    current.choose(VAULT, true);
    assert!(chosen(&current).is_empty());
}
