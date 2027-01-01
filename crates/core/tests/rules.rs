//! Rules that are easier to say in code than in a table.
use fast_protocol::{Answer, Code};
use fasthub_core::{
    capture::{cut, window_at, Mark, Point, Rect, Screen, Shot, FRAME_COLOR},
    clipboard::{Content, History, Offer, Skipped, MOST_TEXT_BYTES},
    image::Image,
    is_above,
    pins::{NotPinned, Pins},
    search::{Reply, Search, Source},
    settings::{Hotkey, Settings},
    when::{ago, Time},
};
use serde_json::json;
use zeroize::Zeroizing;

const HOUR: u64 = 3_600_000;

fn text(text: &str) -> Content {
    Content::Text(Zeroizing::new(text.into()))
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect::new(left, top, right, bottom).unwrap()
}

/// A picture whose pixels tell their column and row.
fn numbered(width: usize, height: usize) -> Image {
    let rows: Vec<u8> = (0..height).flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, 7, 255])).collect();
    Image::from_screen(width, height, &rows).unwrap()
}

fn pixel(image: &Image, x: usize, y: usize) -> [u8; 3] {
    image.pixels()[(y * image.width() + x) * 3..][..3].try_into().unwrap()
}

#[test]
fn marks_and_programs_keep_a_copy_out() {
    let offer = Offer::default();
    assert_eq!(offer.check(&[]), Ok(()));
    assert_eq!(Offer { is_excluded: true, ..offer.clone() }.check(&[]), Err(Skipped::Marked));
    let history = |mark: &[u8]| Offer { history_mark: Some(mark.into()), ..Offer::default() }.check(&[]);
    assert_eq!(history(&[1, 0, 0, 0]), Ok(()));
    for mark in [&[0, 0, 0, 0][..], &[], &[1], &[2, 0, 0, 0], &[1, 0, 0, 0, 0]] {
        assert_eq!(history(mark), Err(Skipped::Marked), "{mark:?}");
    }
    let from = |program: &str| Offer { program: Some(program.into()), ..Offer::default() };
    assert_eq!(from("FastVault.exe").check(&[]), Err(Skipped::Program));
    assert_eq!(from("RdpClip.EXE").check(&[]), Err(Skipped::Program));
    assert_eq!(from("excel.exe").check(&[]), Ok(()));
    assert_eq!(from("Bank.EXE").check(&["bank.exe".into()]), Err(Skipped::Program));
}

#[test]
fn entries_expire() {
    let mut history = History::default();
    history.add(text("會議"), None, 0).unwrap();
    let secret = history.add(text("P@ssw0rd"), None, 0).unwrap();
    assert!(!history.get(secret).unwrap().preview().contains("P@"));
    assert_eq!(history.next_expiry(), Some(30_000));
    history.expire(29_999);
    assert_eq!(history.items().count(), 2);
    history.expire(30_000);
    assert_eq!(history.items().count(), 1);
    history.expire(8 * HOUR);
    assert_eq!(history.items().count(), 0);
    assert_eq!(history.next_expiry(), None);
}

#[test]
fn the_same_again_moves_up_and_starts_anew() {
    let mut history = History::default();
    history.add(text("a"), None, 0).unwrap();
    history.add(text("b"), None, 0).unwrap();
    history.add(text("a"), None, HOUR).unwrap();
    assert_eq!(history.items().map(|item| item.preview()).collect::<Vec<_>>(), ["a", "b"]);
    history.expire(8 * HOUR);
    assert_eq!(history.items().map(|item| item.preview()).collect::<Vec<_>>(), ["a"]);
}

#[test]
fn history_stays_small() {
    let mut history = History::default();
    for n in 0..300 {
        history.add(text(&format!("entry {n}")), None, 0).unwrap();
    }
    assert_eq!(history.items().count(), 200);
    assert_eq!(history.items().next().unwrap().preview(), "entry 299");
    // Seven pictures of 48 MB are more than 256 MB.
    for n in 1..=7 {
        history
            .add(Content::Image(Image::black(16_000_000 + n, 1).or(Image::black(4000 + n, 4000)).unwrap()), None, 0)
            .unwrap();
    }
    assert_eq!(history.items().count(), 5);
    assert_eq!(history.add(text(&"x".repeat(MOST_TEXT_BYTES + 1)), None, 0), Err(Skipped::TooLarge));
    assert_eq!(history.add(text(""), None, 0), Err(Skipped::Empty));
    assert_eq!(history.add(Content::Files(vec![].into()), None, 0), Err(Skipped::Empty));
    history.clear();
    assert_eq!(history.items().count(), 0);
}

#[test]
fn covered_entries_are_not_found_by_their_text() {
    let mut history = History::default();
    history.add(text("P@ssw0rd"), None, 0).unwrap();
    history.add(text("Monthly report"), None, 0).unwrap();
    history.add(Content::Files(vec![r"C:\Work\Plan.docx".into(), r"C:\Work\b".into()].into()), None, 0).unwrap();
    assert_eq!(history.find("p@ss").count(), 0);
    assert_eq!(history.find("MONTH").count(), 1);
    assert_eq!(history.find("plan").next().unwrap().preview(), "Plan.docx 等 2 個項目");
    assert_eq!(history.find("").count(), 3);
    history.clear_secrets();
    assert_eq!(history.items().count(), 2);
}

#[test]
fn a_text_made_to_be_slow_is_not() {
    let started = std::time::Instant::now();
    for part in ["token", "token=", "password: ", "://a:", "eyJ.", "密碼："] {
        History::default().add(text(&part.repeat(MOST_TEXT_BYTES / part.len())), None, 0).unwrap();
    }
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn clipboard_memory_is_not_believed() {
    for content in [text("月結 \u{1F4C4}"), text(""), Content::Files(vec![r"C:\a".into(), r"\\s\t\中".into()].into())]
    {
        let memory = content.to_memory();
        let read = |memory: &[u8]| match &content {
            Content::Text(_) => Some(Content::from_text(memory)),
            _ => Content::from_drop(memory),
        };
        assert_eq!(read(&memory).as_ref(), Some(&content));
        assert_eq!(read(&[&memory[..], b"rest\0\0"].concat()).as_ref(), Some(&content));
        for end in 0..memory.len() {
            let _ = read(&memory[..end]);
        }
    }
    let mut far = Content::Files(vec!["a".into()].into()).to_memory();
    far[3] = 0xFF;
    assert_eq!(Content::from_drop(&far), None);
}

#[test]
fn pins() {
    let mut history = History::default();
    let mut pin = |content| {
        let id = history.add(content, None, 0).unwrap();
        let mut pins = Pins::default();
        pins.add(history.get(id).unwrap()).map(|()| pins)
    };
    assert_eq!(pin(text("P@ssw0rd")), Err(NotPinned::Secret));
    assert_eq!(pin(text(&"x".repeat(70_000))), Err(NotPinned::TooLarge));
    assert_eq!(pin(Content::Files(vec!["a".into()].into())), Err(NotPinned::NotText));
    let pins = pin(text("您好，附件請查收。")).unwrap();
    let bytes = pins.to_bytes();
    assert_eq!(Pins::from_bytes(&bytes), Some(pins));
    let example = pin(text(r#"{"password":"******","user":"bob"}"#)).unwrap();
    let reopened = Pins::from_bytes(&example.to_bytes()).unwrap();
    assert_eq!(reopened, example);
    assert!(!reopened.is_covered(0));
    // Cut off anywhere but between two entries, the file is refused as a whole.
    for end in 0..bytes.len() {
        assert_eq!(Pins::from_bytes(&bytes[..end]).is_some(), end == 4, "{end}");
    }
    assert_eq!(Pins::from_bytes(b"FHP1\xff\xff\xff\xffabc"), None);
    assert_eq!(Pins::from_bytes(b"FHP1\x01\0\0\0\xff"), None);
}

#[test]
fn dib_and_back() {
    for width in 1..6 {
        let image = numbered(width, 3);
        assert_eq!(Image::from_dib(&image.to_dib()).unwrap(), image);
    }
    // 32 bits, top to bottom, with masks behind the header.
    let mut dib = numbered(1, 1).to_dib().to_vec();
    dib.truncate(40);
    dib[8..12].copy_from_slice(&(-1i32).to_le_bytes());
    dib[14] = 32;
    dib[16] = 3;
    dib.extend([0, 0, 0xFF, 0, 0, 0xFF, 0, 0, 0xFF, 0, 0, 0]);
    dib.extend([1, 2, 3, 0]);
    assert_eq!(Image::from_dib(&dib).unwrap().pixels(), [1, 2, 3]);
}

#[test]
fn damaged_dibs_are_refused_without_a_crash() {
    let good = numbered(5, 4).to_dib();
    for end in 0..good.len() {
        assert!(Image::from_dib(&good[..end]).is_none());
    }
    // Every byte of the header replaced by every value.
    for at in 0..40 {
        for value in 0..=255 {
            let mut dib = good.to_vec();
            dib[at] = value;
            let _ = Image::from_dib(&dib);
        }
    }
    for (at, value) in [(4, i32::MIN), (4, -1), (4, i32::MAX), (8, i32::MIN), (8, 0), (32, -1)] {
        let mut dib = good.to_vec();
        dib[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(Image::from_dib(&dib).is_none(), "{at} {value}");
    }
}

#[test]
fn areas() {
    let desktop = Rect::around(&[rect(0, 0, 1920, 1080), rect(-3840, -200, 0, 1960)]).unwrap();
    assert_eq!(desktop, rect(-3840, -200, 1920, 1960));
    let dragged = Rect::between(Point { x: 10, y: 20 }, Point { x: -5, y: 3 }).unwrap();
    assert_eq!((dragged.left(), dragged.top(), dragged.width(), dragged.height()), (-5, 3, 16, 18));
    assert_eq!(Rect::between(Point { x: i32::MAX, y: 0 }, Point { x: 0, y: 0 }), None);
    assert_eq!(dragged.moved(-100_000, 1, &desktop), rect(-3840, 4, -3824, 22));
    assert_eq!(dragged.stretched(-100, i32::MAX, &desktop), rect(-5, 3, -4, 1960));
    let windows = [rect(0, 0, 100, 100), rect(-10, -10, 3000, 500)];
    assert_eq!(window_at(&windows, Point { x: 5, y: 5 }, &desktop), Some(windows[0]));
    assert_eq!(window_at(&windows, Point { x: 500, y: 5 }, &desktop), Some(rect(-10, -10, 1920, 500)));
    assert_eq!(window_at(&windows, Point { x: 5, y: 900 }, &desktop), None);
}

#[test]
fn cutting_across_screens() {
    let screens = [
        Screen { area: rect(0, 0, 20, 10), image: numbered(20, 10) },
        Screen { area: rect(-10, 5, 0, 15), image: numbered(10, 10) },
    ];
    let image = cut(&screens, &rect(-3, 4, 2, 12)).unwrap();
    assert_eq!((image.width(), image.height()), (5, 8));
    assert_eq!(pixel(&image, 0, 0), [0, 0, 0], "no screen here");
    assert_eq!(pixel(&image, 0, 1), [7, 0, 7]);
    assert_eq!(pixel(&image, 3, 0), [0, 4, 7]);
    assert_eq!(pixel(&image, 4, 7), [0, 0, 0]);
}

#[test]
fn covered_pixels_are_gone() {
    let mut shot = Shot::new(numbered(20, 10));
    // Shown one and a half times as large; the edges fall inside pixels 2 and 5.
    let area = Rect::touched(8.8, 3.1, 3.1, 7.4, 1.5).unwrap();
    assert_eq!(area, rect(2, 2, 6, 5));
    assert!(shot.add(Mark::Cover(area)));
    assert!(shot.add(Mark::Cover(Rect::touched(-1e30, 13.5, 1e30, 1e30, 1.5).unwrap())));
    assert!(!shot.add(Mark::Cover(rect(20, 0, 30, 10))));
    let result = shot.result();
    for y in 0..10 {
        for x in 0..20 {
            let is_covered = (2..6).contains(&x) && (2..5).contains(&y) || y == 9;
            let expected = if is_covered { [0, 0, 0] } else { [x as u8, y as u8, 7] };
            assert_eq!(pixel(&result, x, y), expected, "{x} {y}");
        }
    }
    // A frame leaves its inside as it was, also where that is covered.
    assert!(shot.add(Mark::Frame(rect(0, 0, 10, 10))));
    let framed = shot.result();
    assert_eq!([(0, 5), (1, 5), (9, 5), (5, 0)].map(|(x, y)| pixel(&framed, x, y)), [FRAME_COLOR; 4]);
    assert_eq!((pixel(&framed, 3, 3), pixel(&framed, 6, 6)), ([0; 3], [6, 6, 7]));
    assert!(shot.undo() && shot.undo());
    assert_eq!(pixel(&shot.result(), 0, 9), [0, 9, 7]);
    assert_eq!(Rect::touched(0.0, 0.0, 1.0, 1.0, 0.0), None);
}

#[test]
fn answers_are_not_believed() {
    let read = |source, items: serde_json::Value| {
        let result = json!({ "items": items }).as_object().unwrap().clone();
        Reply::from_answer(source, &Answer::with(result))
    };
    let item = |id: &str, name: &str, kind: &str| json!({"id": id, "name": name, "kind": kind, "folder": "2026"});
    let Reply::Items(items) = read(Source::Files, json!([item("7", "a\u{202E}b", "folder")])) else { panic!() };
    assert_eq!(
        (items[0].name.as_str(), items[0].is_folder, items[0].folder.as_deref()),
        ("a\u{FFFD}b", true, Some("2026"))
    );

    let good = item("7", "a", "file");
    for bad in [
        json!({}),
        json!([good, {}]),
        json!([item("", "a", "file")]),
        json!([item("a b", "a", "file")]),
        json!([item(&"x".repeat(129), "a", "file")]),
        json!([item("7", " ", "file")]),
        json!([item("7", "a", "host")]),
        json!([item("7", "a", "password")]),
        json!([{"id": "7", "name": "a", "kind": "file", "folder": 1}]),
        json!([good, item("7", "b", "file")]),
        json!((0..21).map(|id| item(&id.to_string(), "a", "file")).collect::<Vec<_>>()),
    ] {
        assert_eq!(read(Source::Files, bad.clone()), Reply::Failed, "{bad}");
    }
    assert_eq!(read(Source::Hosts, json!([good])), Reply::Failed);
    assert_eq!(Reply::from_answer(Source::Files, &Code::ACTION.into()), Reply::Off);
    assert_eq!(Reply::from_answer(Source::Files, &Code::BUSY.into()), Reply::Failed);
    assert_eq!(Reply::from_answer(Source::Files, &Code::TAKEN.into()), Reply::Failed);
}

#[test]
fn the_search_box_knows_when_to_wake_up() {
    let mut search = Search::new(8, Vec::new());
    assert_eq!(search.next_time(0), None);
    search.set_text("a", 100);
    assert_eq!(search.next_time(100), Some(160));
    let asks = search.asks(160);
    assert_eq!(search.next_time(160), Some(1160));
    for ask in asks {
        search.answer(ask.source, ask.number, Reply::Failed);
    }
    assert_eq!(search.next_time(200), None);
}

#[test]
fn keys_for_all_programs() {
    let hotkey = |text: &str| Hotkey::from_text(text);
    assert_eq!(hotkey("Ctrl+Alt+Space"), Some(Hotkey::SEARCH));
    assert_eq!(Hotkey::SEARCH.label(), "Ctrl+Alt+空白鍵");
    assert!(Hotkey::SEARCH.taken_from().is_none());
    for text in ["Ctrl+Shift+F12", "Alt+Shift+2", "Ctrl+Alt+Shift+Z", "PrintScreen", "Ctrl+PrintScreen"] {
        assert_eq!(hotkey(text).map(|hotkey| hotkey.to_text()).as_deref(), Some(text));
    }
    // One held key alone belongs to the other programs: copying, menus, switching the input method.
    for text in
        ["Ctrl+C", "Alt+Space", "Ctrl+Space", "F5", "", "Ctrl+Alt+", "Alt+Ctrl+A", "Ctrl+Alt+空白鍵", "Ctrl+Alt+a"]
    {
        assert_eq!(hotkey(text), None, "{text}");
    }
    assert!(hotkey("Ctrl+Alt+V").unwrap().taken_from().unwrap().contains("Excel"));
}

#[test]
fn a_full_exclusion_list_stays_intact() {
    let mut settings = Settings::default();
    for index in 0..100 {
        assert!(!settings.exclusions_full());
        assert!(settings.add_program(&format!("example{index}.exe")));
    }
    assert!(settings.exclusions_full());
    let full = settings.to_text();
    assert!(!settings.add_program("one-more.exe"));
    assert_eq!(settings.to_text(), full);
    assert_eq!(Settings::from_text(&full), Some(settings));
}

#[test]
fn settings_are_read_whole_or_not_at_all() {
    let mut settings = Settings { clipboard: Hotkey::from_text("Ctrl+Alt+C"), records: false, ..Settings::default() };
    assert!(settings.add_program(" Bank.exe "));
    for name in ["bank.EXE", "", ".exe", "a", r"C:\a.exe", "a/b.exe", "con.exe", "a.exe:b.exe"] {
        assert!(!settings.add_program(name), "{name}");
    }
    settings.tools.insert("FastPdf", r"D:\工具\FastPdf.exe".into());
    let text = settings.to_text();
    assert_eq!(Settings::from_text(&text), Some(settings));
    assert_eq!(Settings::from_text(&Settings::default().to_text()), Some(Settings::default()));
    // A file from before there was the entry in the start menu.
    let older: String = text.lines().filter(|line| !line.contains("start_menu")).collect();
    assert!(Settings::from_text(&older).is_some_and(|read| read.start_menu));
    let without = Settings { start_menu: false, ..Settings::default() };
    assert_eq!(Settings::from_text(&without.to_text()), Some(without));
    for (good, bad) in [
        ("Ctrl+Alt+C", "Ctrl+C"),
        ("Bank.exe", "Bank"),
        ("FastPdf\"", "Other\""),
        ("D:", "D"),
        ("FastPdf.exe", "FastPdf.bat"),
        (r"D:\\", r"\\\\server\\share\\"),
        ("false", "0"),
        ("\"start_menu\": true", "\"start_menu\": 1"),
        ("never_from", "never"),
        ("{", "["),
    ] {
        assert!(text.contains(good), "{good}");
        assert_eq!(Settings::from_text(&text.replace(good, bad)), None, "{bad}");
    }
}

#[test]
fn times() {
    let time = |text: &str| Time::from_text(text);
    let now = time("2026-12-27T09:05:00Z").unwrap();
    let label = |text: &str| time(text).unwrap().label(&now);
    assert_eq!(label("2026-12-27T08:04:59.123Z"), "今天 08:04");
    assert_eq!(label("2026-01-02T08:04:59Z"), "1/2");
    assert_eq!(label("2025-12-27T08:04:59Z"), "2025/12/27");
    assert_eq!(label("2000-02-29T23:59:59.1Z"), "2000/2/29");
    assert_eq!(label("2028-02-29T08:04:59Z"), "2028/2/29");
    for bad in [
        "",
        "Z",
        "2026-12-27",
        "2026-13-27T08:04:59Z",
        "2026-12-27T24:04:59Z",
        "+026-12-27T08:04:59Z",
        "2026-02-29T08:04:59Z",
        "1900-02-29T08:04:59Z",
        "2026-11-31T08:04:59Z",
        "2026-012-27T08:04:59Z",
        "2026-12-27T008:04:59Z",
        "2026-12-27T08:04:59.Z",
        "2026-12-27T08:04:59.abcZ",
        "2026-12-27T08:04:59.1.2Z",
    ] {
        assert_eq!(time(bad), None, "{bad}");
    }
    assert_eq!([59_999, 60_000, 3_599_999, 7_200_000].map(ago), ["剛剛", "1 分鐘前", "59 分鐘前", "2 小時前"]);
}

#[test]
fn a_picture_is_handed_over_as_it_is() {
    for (width, height) in [(1, 1), (7, 3), (300, 2)] {
        let image = numbered(width, height);
        let message = image.to_message();
        assert_eq!((message.width, message.height), (width as u64, height as u64));
        assert_eq!(message.bytes().as_deref(), Some(image.pixels()));
    }
}

#[test]
fn a_smaller_picture_is_the_average() {
    let image = numbered(5, 4);
    let whole = image.shrunk(5, 4).unwrap();
    assert_eq!(whole.len(), 80);
    assert_eq!(whole[(3 * 5 + 4) * 4..][..4], [4, 3, 7, 255]);
    // The left half has two columns, the right one three.
    assert_eq!(image.shrunk(2, 1).unwrap()[..], [0, 1, 7, 255, 3, 1, 7, 255]);
    assert!(image.shrunk(6, 4).is_none() && image.shrunk(0, 4).is_none());
}

#[test]
fn a_large_bright_picture_is_averaged() {
    // Twenty million bright pixels add up to more than 32 bits hold.
    let image = Image::from_screen(5000, 4000, &vec![255; 5000 * 4000 * 4]).unwrap();
    assert_eq!(image.shrunk(1, 1).unwrap()[..], [255; 4]);
}

#[test]
fn history_tells_when_entries_went() {
    let mut history = History::default();
    history.add(text("P@ssw0rd"), None, 0).unwrap();
    assert!(!history.expire(29_999) && !history.take_dropped());
    history.add(text("a"), None, 30_000).unwrap();
    assert!(history.take_dropped() && !history.take_dropped());
    history.add(text("a"), None, 30_001).unwrap();
    assert!(!history.take_dropped(), "only moved to the top");
    assert!(history.expire(30_001 + 8 * HOUR));
}

#[test]
fn nothing_copied_is_in_the_output_of_a_test() {
    let mut history = History::default();
    let id = history.add(text("private words"), None, 0).unwrap();
    let item = history.get(id).unwrap();
    let mut pins = Pins::default();
    pins.add(item).unwrap();
    let said = format!("{:?} {item:?} {history:?} {pins:?}", item.content);
    assert!(!said.contains("private") && said.starts_with("Text "), "{said}");
}

#[test]
fn a_program_has_more_rights_when_its_level_is_higher_or_unknown() {
    let (medium, high) = (0x2000, 0x3000);
    assert!(is_above(Some(high), Some(medium)));
    assert!(!is_above(Some(medium), Some(medium)));
    assert!(!is_above(Some(medium), Some(high)));
    assert!(is_above(None, Some(medium)));
    assert!(is_above(Some(medium), None));
}
