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
    // These screens are narrower than the bar, which then goes on to the right.
    for x in 0..600 {
        mouse(&mut picker, x, 180, Event::Down);
        found.extend(mouse(&mut picker, x, 180, Event::Up));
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
