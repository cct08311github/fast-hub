//! Taking a screenshot, without a screen.
use fast_ui::{input::Event, paint::Painter, theme::DARK};
use fasthub::{
    shot::{Do, End, Picker, Tool},
    view::Plain,
};
use fasthub_core::{
    capture::{Point, Rect, Screen, FRAME_COLOR},
    image::Image,
};

const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];

/// Two white screens side by side; the first one is left of 0.
fn picker() -> Picker {
    let screen = |left: i32| Screen {
        area: Rect::new(left, 0, left + 400, 300).unwrap(),
        image: Image::from_screen(400, 300, &[255; 400 * 300 * 4]).unwrap(),
    };
    let window = Rect::new(-50, 20, 90, 120).unwrap();
    Picker::new(vec![screen(-400), screen(0)], vec![window], Point { x: 10, y: 10 }).unwrap()
}

fn mouse(picker: &mut Picker, x: i32, y: i32, event: fn(f32, f32) -> Event) -> Option<Do> {
    let event = event((x + 400) as f32, y as f32);
    picker.mouse(Point { x, y }, &event)
}

fn drag(picker: &mut Picker, from: (i32, i32), to: (i32, i32)) {
    mouse(picker, from.0, from.1, Event::Down);
    mouse(picker, to.0, to.1, Event::Move);
    assert_eq!(mouse(picker, to.0, to.1, Event::Up), None);
}

fn copied(picker: &mut Picker) -> Image {
    let Some(End::Copy(image)) = picker.act(Do::Copy) else { panic!() };
    image
}

fn pixel(image: &Image, x: usize, y: usize) -> &[u8] {
    &image.pixels()[(y * image.width() + x) * 3..][..3]
}

#[test]
fn a_part_over_two_screens() {
    let mut picker = picker();
    drag(&mut picker, (-30, 40), (20, 90));
    let image = copied(&mut picker);
    let area = picker.area().unwrap();
    assert_eq!((image.width(), image.height()), (area.width(), area.height()));
    assert!((area.left()..=area.left() + 1).contains(&-30));
    assert!(image.pixels().iter().all(|byte| *byte == 255));
}

#[test]
fn a_click_takes_the_window_and_elsewhere_the_screen() {
    let mut picker = picker();
    drag(&mut picker, (0, 50), (1, 51));
    assert_eq!(picker.area(), Rect::new(-50, 20, 90, 120));
    assert_eq!(picker.act(Do::Back), None);
    assert!(!picker.is_editing());
    drag(&mut picker, (300, 200), (300, 200));
    assert_eq!(picker.area(), Rect::new(0, 0, 400, 300));
    picker.act(Do::Back);
    assert_eq!(picker.act(Do::Back), Some(End::Nothing));
}

#[test]
fn what_is_covered_is_gone_from_the_picture() {
    let mut picker = picker();
    drag(&mut picker, (100, 100), (200, 200));
    drag(&mut picker, (120, 120), (140, 130));
    let image = copied(&mut picker);
    assert_eq!(pixel(&image, 30, 25), BLACK);
    assert_eq!(pixel(&image, 60, 60), WHITE);
    picker.act(Do::Use(Tool::Frame));
    // Beyond the part: only what is in it counts.
    drag(&mut picker, (150, 150), (390, 290));
    let image = copied(&mut picker);
    assert_eq!(pixel(&image, 50, 70), FRAME_COLOR);
    assert_eq!(pixel(&image, 75, 75), WHITE);
    let before = picker.area();
    picker.act(Do::Nudge { x: 5, y: 0, is_stretching: false });
    assert_eq!(picker.area(), before, "the marks belong to the pixels below them");
    picker.act(Do::Undo);
    picker.act(Do::Undo);
    assert!(copied(&mut picker).pixels().iter().all(|byte| *byte == 255));
    picker.act(Do::Nudge { x: 5, y: 0, is_stretching: false });
    assert_eq!(picker.area().unwrap().left(), before.unwrap().left() + 5);
}

#[test]
fn the_buttons_do_what_they_say() {
    let mut picker = picker();
    drag(&mut picker, (100, 100), (200, 150));
    picker.paint(&mut Painter::new(DARK, 1.0, &Plain), &Plain, 1.0);
    let mut found = Vec::new();
    // These screens are narrower than a single row. Everything must be reachable on this screen.
    for y in [180, 216] {
        for x in 0..400 {
            mouse(&mut picker, x, y, Event::Down);
            found.extend(mouse(&mut picker, x, y, Event::Up));
        }
    }
    found.dedup();
    // There is nothing to undo yet.
    let expected = [Do::Copy, Do::Note, Do::Save, Do::Use(Tool::Cover), Do::Use(Tool::Frame), Do::Back];
    assert_eq!(found, expected);
    assert_eq!(copied(&mut picker).pixels().iter().filter(|byte| **byte != 255).count(), 0, "clicks draw nothing");
}

#[test]
fn a_lost_button_is_let_go() {
    let mut picker = picker();
    mouse(&mut picker, 10, 10, Event::Down);
    mouse(&mut picker, 80, 80, Event::Move);
    picker.capture_lost();
    assert_eq!(mouse(&mut picker, 90, 90, Event::Up), None);
    assert!(!picker.is_editing());
}

#[test]
fn nothing_but_back_counts_while_the_button_is_down() {
    let outputs = [Do::Copy, Do::CopyText, Do::Note, Do::Save, Do::Enter];
    let mut picker = picker();
    mouse(&mut picker, 10, 150, Event::Down);
    for what in outputs {
        assert_eq!(picker.act(what), None);
    }
    mouse(&mut picker, 80, 200, Event::Move);
    assert_eq!(picker.act(Do::Enter), None, "Enter does not take the window under the pointer");
    assert!(!picker.is_editing());
    mouse(&mut picker, 80, 200, Event::Up);
    assert!(picker.is_editing());

    // While a mark is drawn.
    let area = picker.area();
    mouse(&mut picker, 20, 160, Event::Down);
    mouse(&mut picker, 40, 180, Event::Move);
    for what in outputs.into_iter().chain([Do::Undo, Do::Use(Tool::Frame)]) {
        assert_eq!(picker.act(what), None);
    }
    picker.act(Do::Nudge { x: 5, y: 5, is_stretching: false });
    assert_eq!(picker.area(), area);
    mouse(&mut picker, 40, 180, Event::Up);
    let image = copied(&mut picker);
    assert_eq!(pixel(&image, 20, 20), BLACK, "the tool is still the cover");
}

#[test]
fn back_lets_go_of_a_drag_and_closes_nothing() {
    let mut picker = picker();
    mouse(&mut picker, 10, 150, Event::Down);
    mouse(&mut picker, 80, 200, Event::Move);
    assert_eq!(picker.act(Do::Back), None);
    assert_eq!(mouse(&mut picker, 80, 200, Event::Up), None);
    assert!(!picker.is_editing());

    drag(&mut picker, (100, 100), (200, 200));
    mouse(&mut picker, 120, 120, Event::Down);
    mouse(&mut picker, 150, 150, Event::Move);
    assert_eq!(picker.act(Do::Back), None);
    mouse(&mut picker, 150, 150, Event::Up);
    assert!(picker.is_editing());
    assert!(copied(&mut picker).pixels().iter().all(|byte| *byte == 255));
}

/// Every pixel from `first` to `last`, both included, is covered, and no other one.
fn assert_covered(image: &Image, first: (usize, usize), last: (usize, usize)) {
    for y in 0..image.height() {
        for x in 0..image.width() {
            let is_inside = (first.0..=last.0).contains(&x) && (first.1..=last.1).contains(&y);
            assert_eq!(pixel(image, x, y), if is_inside { BLACK } else { WHITE }, "{x} {y}");
        }
    }
}

#[test]
fn a_cover_hides_its_edges_and_corners_and_nothing_beside_them() {
    let corners = [(120, 120), (140, 130), (140, 120), (120, 130)];
    // From each corner to the one across.
    for (from, to) in [(0, 1), (1, 0), (2, 3), (3, 2)] {
        let mut picker = picker();
        drag(&mut picker, (100, 100), (200, 200));
        drag(&mut picker, corners[from], corners[to]);
        assert_covered(&copied(&mut picker), (20, 20), (40, 30));
    }
    // Over both screens.
    let mut picker = picker();
    drag(&mut picker, (-30, 40), (29, 99));
    drag(&mut picker, (9, 70), (-10, 50));
    assert_covered(&copied(&mut picker), (20, 10), (39, 30));
}

#[test]
fn the_text_button_can_be_reached_on_a_narrow_screen() {
    use fast_ui::paint::Shape;
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (100, 100), (200, 150));
    let mut painter = Painter::new(DARK, 1.0, &Plain);
    picker.paint(&mut painter, &Plain, 1.0);
    let mut found = None;
    for shape in painter.finish() {
        if let Shape::Text(text) = shape {
            let at = text.rect();
            assert!(at.x >= 400.0 && at.right() <= 800.0 && at.bottom() <= 300.0);
            if text.text() == "複製文字" {
                found = Some(((at.x + at.w / 2.0) as i32 - 400, (at.y + at.h / 2.0) as i32));
            }
        }
    }
    let (x, y) = found.unwrap();
    mouse(&mut picker, x, y, Event::Down);
    let action = mouse(&mut picker, x, y, Event::Up).unwrap();
    assert_eq!(action, Do::CopyText);
    picker.act(action);
    assert!(jobs.try_recv().is_ok());
}

fn button_center(picker: &mut Picker, label: &str) -> (i32, i32) {
    use fast_ui::paint::Shape;
    let mut painter = Painter::new(DARK, 1.0, &Plain);
    picker.paint(&mut painter, &Plain, 1.0);
    let shapes = painter.finish();
    let at = shapes.iter().find_map(|shape| match shape {
        Shape::Text(t) if t.text() == label => Some(t.rect()),
        _ => None,
    });
    let at = at.unwrap();
    ((at.x + at.w / 2.0) as i32 - 400, (at.y + at.h / 2.0) as i32)
}

#[test]
fn a_failed_output_releases_a_held_button_before_the_toolbar_returns() {
    let mut picker = picker();
    drag(&mut picker, (100, 100), (200, 150));
    let (x, y) = button_center(&mut picker, "送進筆記");
    mouse(&mut picker, x, y, Event::Down);
    assert!(matches!(picker.act(Do::Copy), Some(End::Copy(_))));
    assert!(picker.begin_output(1, "複製中"));
    picker.output_failed(1, "忙碌", false);
    assert_eq!(mouse(&mut picker, x, y, Event::Up), None, "the old press must not send a note");
    mouse(&mut picker, x, y, Event::Down);
    assert!(matches!(picker.act(Do::Save), Some(End::Save(_))));
    assert_eq!(mouse(&mut picker, x, y, Event::Up), None, "cancelling a save must not send a note either");
    mouse(&mut picker, x, y, Event::Down);
    assert_eq!(mouse(&mut picker, x, y, Event::Up), Some(Do::Note));
}

#[test]
fn only_an_unmarked_selection_offers_the_arrow_keys() {
    use fast_ui::paint::Shape;
    let hint = |picker: &mut Picker| {
        let mut painter = Painter::new(DARK, 1.0, &Plain);
        picker.paint(&mut painter, &Plain, 1.0);
        painter
            .finish()
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(t) if t.text().contains('×') => Some(t.text().to_owned()),
                _ => None,
            })
            .unwrap()
    };
    let mut picker = picker();
    drag(&mut picker, (100, 100), (200, 150));
    assert!(hint(&mut picker).contains("方向鍵"));
    drag(&mut picker, (110, 110), (130, 130));
    let marked = hint(&mut picker);
    assert!(!marked.contains("方向鍵") && marked.contains("復原"));
    picker.act(Do::Undo);
    assert!(hint(&mut picker).contains("方向鍵"));
}

#[test]
fn a_text_shortcut_releases_a_held_button_even_if_cancelled_before_mouse_up() {
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (100, 100), (200, 150));
    let (x, y) = button_center(&mut picker, "複製圖片");
    mouse(&mut picker, x, y, Event::Down);
    picker.act(Do::CopyText);
    assert!(picker.is_reading());
    picker.act(Do::Back);
    assert_eq!(mouse(&mut picker, x, y, Event::Up), None, "the old press must not copy the picture");
    jobs.try_recv().unwrap().run(|_, _| panic!("cancelled"));

    // A fresh click still works.
    mouse(&mut picker, x, y, Event::Down);
    assert_eq!(mouse(&mut picker, x, y, Event::Up), Some(Do::Copy));
}

#[test]
fn the_pointer_can_change_screens_during_a_request_without_changing_the_selection() {
    let (send, _jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (100, 100), (200, 150));
    let area = picker.area();
    picker.act(Do::CopyText);
    assert!(picker.is_reading());
    assert_eq!(mouse(&mut picker, -20, 40, Event::Down), None);
    assert_eq!(mouse(&mut picker, -30, 50, Event::Up), None);
    assert_eq!(picker.area(), area);
    picker.act(Do::Back); // cancel
    picker.act(Do::Back); // choose again
    assert_eq!(picker.area(), Rect::new(-50, 20, 90, 120));
}

#[test]
fn one_line_near_the_top_keeps_the_controls_nearby() {
    use fast_ui::paint::Shape;
    for enabled in [false, true] {
        let (send, _jobs) = std::sync::mpsc::sync_channel(1);
        let screen = Screen { area: Rect::new(0, 0, 1920, 1080).unwrap(), image: Image::black(1920, 1080).unwrap() };
        let mut picker = Picker::new(vec![screen], vec![], Point { x: 100, y: 2 }).unwrap();
        if enabled {
            picker = picker.with_ocr(send);
        }
        drag(&mut picker, (100, 2), (380, 20));
        let mut painter = Painter::new(DARK, 1.0, &Plain);
        picker.paint(&mut painter, &Plain, 1.0);
        let shapes = painter.finish();
        let find = |words: &str| {
            shapes.iter().find_map(|shape| match shape {
                Shape::Text(t) if t.text().contains(words) => Some(t.rect()),
                _ => None,
            })
        };
        let label = find("拖曳可遮蓋").unwrap();
        let button = find(if enabled { "複製文字" } else { "複製" }).unwrap();
        assert!(label.bottom() <= button.y && button.bottom() < 120.0, "{label:?} {button:?}");
    }
}

#[test]
fn a_short_screen_at_triple_scale_keeps_the_notice_and_wrapped_actions_visible() {
    use fast_ui::paint::Shape;
    use fasthub::ocr::Error;
    let (send, _jobs) = std::sync::mpsc::sync_channel(1);
    let screen = Screen { area: Rect::new(0, 0, 960, 576).unwrap(), image: Image::black(960, 576).unwrap() };
    let mut picker = Picker::new(vec![screen], vec![], Point { x: 10, y: 10 }).unwrap().with_ocr(send);
    drag(&mut picker, (300, 240), (500, 288));
    let notice = Error::TimedOut.message();
    picker.stop_reading(notice);
    let mut painter = Painter::new(DARK, 3.0, &Plain);
    picker.paint(&mut painter, &Plain, 3.0);
    let shapes = painter.finish();
    let mut buttons = Vec::new();
    let mut label = None;
    for shape in &shapes {
        if let Shape::Text(t) = shape {
            let rect = t.rect();
            assert!(rect.x >= 0.0 && rect.right() <= 320.0 && rect.y >= 0.0 && rect.bottom() <= 192.0, "{rect:?}");
            if t.text() == notice {
                label = Some(rect);
            } else {
                buttons.push((t.text(), rect));
            }
        }
    }
    let label = label.unwrap();
    assert!(buttons.iter().all(|(_, rect)| rect.y >= label.bottom()));
    let (_, button) = buttons.iter().find(|(text, _)| *text == "複製文字").unwrap();
    let (x, y) = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    let point = Point { x: (x * 3.0) as i32, y: (y * 3.0) as i32 };
    picker.mouse(point, &Event::Down(x, y));
    assert_eq!(picker.mouse(point, &Event::Up(x, y)), Some(Do::CopyText));
}

#[test]
fn compact_rows_never_cover_an_ocr_error_or_leave_partly_visible_buttons() {
    use fast_ui::paint::Shape;
    use fasthub::ocr::Error;
    let notice = Error::ClipboardCleared.message();
    for height in [100, 140, 176, 216] {
        let (send, _jobs) = std::sync::mpsc::sync_channel(1);
        let area = Rect::new(0, 0, 384, height * 2).unwrap();
        let image = Image::black(area.width(), area.height()).unwrap();
        let screen = Screen { area, image };
        let mut picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap().with_ocr(send);
        picker.act(Do::Enter);
        picker.stop_reading(notice);
        let mut painter = Painter::new(DARK, 2.0, &Plain);
        picker.paint(&mut painter, &Plain, 2.0);
        let shapes = painter.finish();
        let words: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(t) => Some((t.text(), t.rect())),
                _ => None,
            })
            .collect();
        let (_, label) = words.iter().find(|(text, _)| *text == notice).unwrap();
        assert!(words.iter().any(|(text, _)| *text == "複製圖片"));
        assert!(words.iter().any(|(text, _)| *text == "複製文字"));
        for (text, rect) in &words {
            assert!(rect.x >= 0.0 && rect.right() <= 192.0 && rect.y >= 0.0 && rect.bottom() <= height as f32);
            assert!(*text == notice || rect.y >= label.bottom());
        }
    }
}

#[test]
fn the_selected_tool_mark_fits_between_rows() {
    use fast_ui::paint::Shape;
    let (send, _jobs) = std::sync::mpsc::sync_channel(1);
    // Two buttons per row at 150%, with 復原 directly under 遮蓋.
    let screen = Screen { area: Rect::new(0, 0, 288, 480).unwrap(), image: Image::black(288, 480).unwrap() };
    let mut picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap().with_ocr(send);
    picker.act(Do::Enter);
    let mut painter = Painter::new(DARK, 1.5, &Plain);
    picker.paint(&mut painter, &Plain, 1.5);
    let shapes = painter.finish();
    let mark = shapes.iter().find_map(|s| match s {
        Shape::Fill { rect, color, .. } if *color == DARK.accent && rect.h <= 4.0 => Some(rect),
        _ => None,
    });
    let row = |label: &str| {
        shapes.iter().find_map(|s| match s {
            Shape::Text(t) if t.text() == label => Some(t.rect()),
            _ => None,
        })
    };
    let (mark, tool, below) = (mark.unwrap(), row("遮蓋").unwrap(), row("復原").unwrap());
    assert!(mark.x >= below.x && mark.right() <= below.right());
    assert!(mark.y >= tool.bottom());
    assert!(mark.bottom() <= below.y, "{mark:?} touches the next row {below:?}");
}

#[test]
fn failed_deliveries_keep_the_marks_and_an_uncertain_note_cannot_be_sent_twice() {
    let mut picker = picker();
    drag(&mut picker, (100, 100), (200, 200));
    drag(&mut picker, (120, 120), (140, 130));
    let image = copied(&mut picker);
    assert_eq!(pixel(&image, 30, 25), BLACK);
    assert!(picker.begin_output(1, "複製中"));
    assert!(!picker.begin_output(2, "送出中"));
    for what in [Do::Note, Do::Save, Do::Undo, Do::Enter, Do::Copy] {
        assert_eq!(picker.act(what), None);
    }
    drag(&mut picker, (160, 160), (170, 170));
    picker.output_failed(1, "忙碌", false);
    assert_eq!(picker.act(Do::Note), Some(End::Note(image.clone())));
    assert!(picker.begin_output(2, "送出中"));
    picker.output_failed(1, "舊回覆", false);
    assert_eq!(picker.output(), Some(2));
    assert_eq!(picker.act(Do::Back), Some(End::Nothing));
    picker.output_failed(2, "請先確認", true);
    assert_eq!(picker.act(Do::Note), None);
    assert_eq!(copied(&mut picker), image);
    assert!(picker.begin_output(3, "複製中"));
    picker.output_failed(3, "忙碌", false);
    assert_eq!(picker.act(Do::Note), None);
    assert_eq!(picker.act(Do::Save), Some(End::Save(image)));
    picker.act(Do::Back);
    picker.act(Do::Enter);
    assert!(matches!(picker.act(Do::Note), Some(End::Note(_))));
}

#[test]
fn ordinary_choosing_and_editing_hints_wrap_on_a_narrow_screen() {
    use fast_ui::paint::Shape;
    let area = Rect::new(0, 0, 288, 800).unwrap();
    let screen = Screen { area, image: Image::black(288, 800).unwrap() };
    let mut picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap();
    for words in ["拖曳選範圍", "拖曳可遮蓋"] {
        let mut painter = Painter::new(DARK, 1.5, &Plain);
        picker.paint(&mut painter, &Plain, 1.5);
        assert!(painter.finish().iter().any(
            |s| matches!(s, Shape::Text(t) if t.text().contains(words) && t.wraps() && t.rect().right() <= 192.0)
        ));
        picker.act(Do::Enter);
    }
}

#[test]
fn a_long_copy_notice_wraps_on_a_narrow_screen() {
    use fast_ui::paint::{Font, Shape};
    let screen = Screen { area: Rect::new(0, 0, 288, 480).unwrap(), image: Image::black(288, 480).unwrap() };
    let mut picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap();
    picker.act(Do::Enter);
    let notice = fasthub::ocr::Error::ClipboardCleared.message();
    picker.stop_reading(notice);
    let mut painter = Painter::new(DARK, 1.5, &Plain);
    picker.paint(&mut painter, &Plain, 1.5);
    let shapes = painter.finish();
    let label = shapes.iter().find_map(|s| match s {
        Shape::Text(t) if t.text() == notice => Some(t),
        _ => None,
    });
    let label = label.unwrap();
    assert!(label.wraps() && label.rect().h >= 2.0 * Font::Small.line());
    assert!(label.rect().x >= 0.0 && label.rect().right() <= 192.0);
}

#[test]
fn no_reader_leaves_the_selection_alone() {
    let mut picker = picker();
    drag(&mut picker, (20, 20), (90, 90));
    assert_eq!(Do::shortcut(false, b'T'.into()), None);
    assert_eq!(Do::shortcut(true, b'C'.into()), Some(Do::Copy));
    let key = Do::shortcut(true, b'T'.into()).unwrap();
    assert_eq!(key, Do::CopyText);
    assert_eq!(picker.act_checked(key, || panic!("no timer without a reader")), None);
    assert!(!picker.is_reading());
    assert!(picker.is_editing());
    let mut painter = Painter::new(DARK, 1.0, &Plain);
    picker.paint(&mut painter, &Plain, 1.0);
    assert!(painter.finish().iter().any(|shape| {
        matches!(shape, fast_ui::paint::Shape::Text(t) if t.text().contains("文字辨識尚未啟用"))
    }));
    assert!(!picker.poll_text(|_| panic!("unavailable")));
    let picture = copied(&mut picker);
    assert_eq!(picture.width(), 71);
    assert_eq!(picker.act(Do::Enter), Some(End::Copy(picture)));
}

#[test]
fn a_failed_precondition_leaves_no_job() {
    use fast_ui::paint::Shape;
    use fasthub::ocr::Error;
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (10, 10), (70, 40));
    for error in [Error::NoClipboardState, Error::NoTimer] {
        picker.act_checked(Do::CopyText, || Err(error));
        assert!(jobs.try_recv().is_err());
        assert!(picker.is_editing() && !picker.is_reading());
        let mut painter = Painter::new(DARK, 1.0, &Plain);
        picker.paint(&mut painter, &Plain, 1.0);
        assert!(painter.finish().iter().any(|s| matches!(s, Shape::Text(t) if t.text() == error.message())));
    }
    assert_ne!(Error::NoClipboardState.message(), Error::NoTimer.message());
    picker.act_checked(Do::CopyText, || Ok(()));
    picker.act_checked(Do::CopyText, || panic!("do not replace a running timer"));
    assert!(picker.is_reading());
    picker.stop_reading("逾時");
    jobs.try_recv().unwrap().run(|_, _| panic!("an expired job must not start"));
    assert!(!picker.poll_text(|_| panic!("expired")));
}

#[test]
fn a_busy_or_closed_reader_keeps_the_selection() {
    use fast_ui::paint::Shape;
    use fasthub::ocr::Error;
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (10, 10), (70, 40));
    let area = picker.area();
    picker.act(Do::CopyText);
    picker.act(Do::Back); // The cancelled request still fills the queue.
    let mut check = |error: Error| {
        picker.act(Do::CopyText);
        assert!(!picker.is_reading() && picker.is_editing());
        assert_eq!(picker.area(), area);
        let mut painter = Painter::new(DARK, 1.0, &Plain);
        picker.paint(&mut painter, &Plain, 1.0);
        assert!(painter.finish().iter().any(|s| matches!(s, Shape::Text(t) if t.text() == error.message())));
    };
    check(Error::Busy);
    drop(jobs);
    check(Error::Stopped);
}

#[test]
fn losing_one_reply_does_not_disable_the_reader() {
    use fast_ui::paint::Shape;
    use fasthub::ocr::Error;
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (10, 10), (70, 40));
    picker.act(Do::CopyText);
    drop(jobs.try_recv().unwrap());
    assert!(!picker.poll_text(|_| panic!("no answer")));
    assert!(!picker.is_reading() && picker.is_editing());
    let mut painter = Painter::new(DARK, 1.0, &Plain);
    picker.paint(&mut painter, &Plain, 1.0);
    assert!(painter.finish().iter().any(|s| matches!(s, Shape::Text(t) if t.text() == Error::Io.message())));
    assert_ne!(Error::Stopped.message(), Error::Unavailable.message());
    picker.act(Do::CopyText);
    assert!(jobs.try_recv().is_ok());
    picker.act(Do::Back);
    let image = copied(&mut picker);
    assert_eq!((image.width(), image.height()), (61, 31));
}

#[test]
fn even_an_unmarked_selection_cannot_move_or_stretch_while_reading() {
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (20, 20), (90, 90));
    let area = picker.area();
    picker.act(Do::CopyText);
    let job = jobs.try_recv().unwrap();
    for is_stretching in [false, true] {
        picker.act(Do::Nudge { x: 10, y: 0, is_stretching });
        assert!(picker.is_reading());
        assert_eq!(picker.area(), area);
    }
    picker.act(Do::Back);
    job.run(|_, _| panic!("the request was cancelled"));
    picker.act(Do::Nudge { x: 10, y: 0, is_stretching: false });
    assert_ne!(picker.area(), area);
}

#[test]
fn a_text_request_uses_the_selected_pixels_and_freezes_the_marks() {
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    assert_eq!(picker.act(Do::CopyText), None);
    drag(&mut picker, (-30, 40), (29, 99));
    mouse(&mut picker, 9, 70, Event::Down);
    mouse(&mut picker, -10, 50, Event::Move);
    assert_eq!(picker.act(Do::CopyText), None);
    assert!(jobs.try_recv().is_err());
    mouse(&mut picker, -10, 50, Event::Up);
    let finished = copied(&mut picker);
    assert_eq!(picker.act(Do::CopyText), None);
    let job = jobs.try_recv().unwrap();
    assert!(picker.is_reading());
    for action in [Do::Undo, Do::CopyText, Do::Enter, Do::Save, Do::Copy] {
        assert_eq!(picker.act(action), None);
    }
    assert!(jobs.try_recv().is_err());
    drag(&mut picker, (-30, 40), (29, 99));
    job.run(|request, cancelled| {
        assert!(!cancelled());
        let mut sent = Vec::new();
        let ready = [5, 0, 0, 0, 1, 0, 0, 0, 0];
        let answer = request.exchange(&mut sent, ready.repeat(2).as_slice()).and_then(|r| r.after_exit(Some(0)));
        assert_eq!(&sent[..8], &[60, 0, 0, 0, 60, 0, 0, 0]);
        let read = Image::from_screen(60, 60, &sent[8..]).unwrap();
        assert_covered(&read, (20, 10), (39, 30));
        assert_eq!(read, finished);
        answer
    });
    assert!(!picker.poll_text(|_| panic!("no text is not a copy")));
    assert!(!picker.is_reading());
    assert_eq!(copied(&mut picker), finished);
}

#[test]
fn cancelling_a_request_or_closing_the_overlay_discards_late_results() {
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let mut picker = picker().with_ocr(send);
    drag(&mut picker, (20, 20), (90, 90));
    picker.act(Do::CopyText);
    let first = jobs.try_recv().unwrap();
    assert_eq!(picker.act(Do::Back), None);
    assert!(picker.is_editing() && !picker.is_reading());
    picker.act(Do::CopyText);
    let second = jobs.try_recv().unwrap();
    first.run(|_, _| panic!("a cancelled job cannot start"));
    assert!(!picker.poll_text(|_| panic!("cancelled")));
    drop(second);
    assert!(!picker.poll_text(|_| panic!("disconnected")));
    assert!(!picker.is_reading());
    picker.act(Do::CopyText);
    jobs.try_recv().unwrap().run(|_, cancelled| {
        drop(picker);
        assert!(cancelled());
        Err(fasthub::ocr::Error::Io)
    });
}
