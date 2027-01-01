//! Taking a screenshot: choosing the part, covering and framing. Positions are real pixels of the whole desktop.
#![forbid(unsafe_code)]
use std::sync::mpsc::SyncSender;

use fast_ui::{
    icons::Icon,
    input::Event,
    paint::{Font, Measure, Painter, Rect as Dips, Text},
    theme::{CONTROL, CORNER, GAP},
    widgets::{Button, ButtonKind},
};
use fasthub_core::{
    capture::{cut, window_at, Mark, Point, Rect, Screen, Shot, FRAME_COLOR},
    clipboard::{Content, CopyResult},
    image::Image,
};

use crate::ocr::{Error, Job, Pending};

/// Less than this is a click and not a drag.
const DRAG: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Cover,
    Frame,
}

/// What the buttons and keys do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Use(Tool),
    Undo,
    Copy,
    CopyText,
    Note,
    Save,
    /// Back to choosing, and from there out.
    Back,
    /// Moves the part, or its lower right corner.
    Nudge {
        x: i32,
        y: i32,
        is_stretching: bool,
    },
    /// Takes the window or screen under the pointer, or copies.
    Enter,
}

impl Do {
    /// Letter keys while choosing or editing a screenshot. These are never global shortcuts.
    pub fn shortcut(ctrl: bool, code: u16) -> Option<Self> {
        Some(match (ctrl, u8::try_from(code).ok()?) {
            (true, b'C') => Self::Copy,
            (true, b'T') => Self::CopyText,
            (true, b'N') => Self::Note,
            (true, b'S') => Self::Save,
            (true, b'Z') => Self::Undo,
            (false, b'C') => Self::Use(Tool::Cover),
            (false, b'F') => Self::Use(Tool::Frame),
            _ => return None,
        })
    }
}

/// What is to be done with the finished picture.
#[derive(Debug, PartialEq)]
pub enum End {
    Copy(Image),
    Note(Image),
    Save(Image),
    Nothing,
}

struct Edit {
    area: Rect,
    shot: Shot,
    tool: Tool,
    buttons: Vec<(Do, Button)>,
    /// Where the buttons are.
    bar: Dips,
    reading: Option<Pending>,
    output: Option<u64>,
    note_uncertain: bool,
    notice: Option<&'static str>,
}

impl Edit {
    /// A shortcut can hide the toolbar between a press and its release.
    fn release_buttons(&mut self) {
        for (_, button) in &mut self.buttons {
            button.event(&Event::CaptureLost);
            button.event(&Event::Leave);
        }
    }
}

pub struct Picker {
    screens: Vec<Screen>,
    windows: Vec<Rect>,
    desktop: Rect,
    pointer: Point,
    /// Where the button went down.
    from: Option<Point>,
    edit: Option<Edit>,
    jobs: Option<SyncSender<Job>>,
}

impl Picker {
    /// `windows` go from top to bottom, as they were when the screens were taken.
    pub fn new(screens: Vec<Screen>, windows: Vec<Rect>, pointer: Point) -> Option<Self> {
        let areas: Vec<Rect> = screens.iter().map(|screen| screen.area).collect();
        let desktop = Rect::around(&areas)?;
        Some(Self { screens, windows, desktop, pointer, from: None, edit: None, jobs: None })
    }

    /// Supply only a worker for an approved, isolated reader. Without one there is no button.
    pub fn with_ocr(mut self, jobs: SyncSender<Job>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    pub fn is_reading(&self) -> bool {
        self.edit.as_ref().is_some_and(|edit| edit.reading.is_some())
    }

    /// The same static status for the visible label and the window caption. Never the recognized text.
    pub(crate) fn text_status(&self) -> Option<&'static str> {
        let edit = self.edit.as_ref()?;
        if edit.reading.is_some() {
            Some("正在辨識文字，按 Esc 取消")
        } else if self.from.is_none() {
            edit.notice
        } else {
            None
        }
    }

    /// Keep the unchanged, marked picture until its destination confirms that it has taken it.
    pub fn begin_output(&mut self, id: u64, notice: &'static str) -> bool {
        let Some(edit) = self.edit.as_mut() else { return false };
        if self.from.is_some() || edit.reading.is_some() || edit.output.is_some() {
            return false;
        }
        edit.release_buttons();
        edit.output = Some(id);
        edit.notice = Some(notice);
        true
    }

    pub fn output(&self) -> Option<u64> {
        self.edit.as_ref()?.output
    }

    /// Do not offer another send of this selection if the first one might already be in the inbox.
    pub fn output_failed(&mut self, id: u64, notice: &'static str, note_uncertain: bool) {
        if let Some(edit) = self.edit.as_mut().filter(|edit| edit.output == Some(id)) {
            edit.output = None;
            edit.note_uncertain |= note_uncertain;
            edit.notice = Some(notice);
        }
    }

    pub fn stop_reading(&mut self, notice: &'static str) {
        if let Some(edit) = self.edit.as_mut() {
            edit.reading = None;
            edit.notice = Some(notice);
        }
    }

    /// True only for a successful copy. The selection stays frozen while the clipboard is busy.
    pub fn poll_text(&mut self, copy: impl FnOnce(&Content) -> CopyResult) -> bool {
        let Some(edit) = self.edit.as_mut() else { return false };
        let Some(result) = edit.reading.as_mut().and_then(|pending| pending.poll(copy)) else { return false };
        edit.reading = None;
        edit.notice = result.err().map(Error::message);
        result.is_ok()
    }

    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    pub fn desktop(&self) -> Rect {
        self.desktop
    }

    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    /// The part that is or would be taken.
    pub fn area(&self) -> Option<Rect> {
        match (&self.edit, self.dragged()) {
            (Some(edit), _) => Some(edit.area),
            (None, Some(area)) => Some(area),
            (None, None) => self.under_pointer(),
        }
    }

    /// What a click takes: the window, or else the screen.
    fn under_pointer(&self) -> Option<Rect> {
        let screen = || self.screens.iter().map(|screen| screen.area).find(|area| area.contains(self.pointer));
        window_at(&self.windows, self.pointer, &self.desktop).or_else(screen)
    }

    /// The part between button down and the pointer, once it is more than a click.
    fn dragged(&self) -> Option<Rect> {
        let from = self.from?;
        let is_far = |a: i32, b: i32| a.abs_diff(b) >= DRAG;
        let is_drag = is_far(from.x, self.pointer.x) || is_far(from.y, self.pointer.y);
        Rect::between(from, self.pointer).filter(|_| is_drag)?.common(&self.desktop)
    }

    /// The mouse. `at` is where it is on the desktop, and `event` the same in the units of `paint`.
    pub fn mouse(&mut self, at: Point, event: &Event) -> Option<Do> {
        self.pointer = at;
        if self.is_reading() || self.output().is_some() {
            return None;
        }
        if let Some(edit) = &mut self.edit {
            let mut clicked = None;
            for (what, button) in &mut edit.buttons {
                if button.event(event) {
                    clicked = Some(*what);
                }
            }
            if clicked.is_some() {
                self.from = None;
                return clicked;
            }
        }
        match event {
            Event::Down(x, y) | Event::DoubleClick(x, y) => {
                let is_on_bar = self.edit.as_ref().is_some_and(|edit| edit.bar.contains(*x, *y));
                self.from = (!is_on_bar).then_some(at);
            }
            Event::Up(..) if self.from.is_some() => {
                let dragged = self.dragged();
                self.from = None;
                match (&mut self.edit, dragged) {
                    (Some(edit), Some(area)) => {
                        edit.notice = None;
                        let area = inside(&area, &edit.area);
                        area.map(|area| edit.shot.add(edit.tool.mark(area)));
                    }
                    (Some(_), None) => {}
                    (None, Some(area)) => self.take(area),
                    (None, None) => {
                        self.under_pointer().into_iter().for_each(|area| self.take(area));
                    }
                }
            }
            _ => {}
        }
        None
    }

    /// The mouse went to another program while the button was down.
    pub fn capture_lost(&mut self) {
        self.from = None;
        for (_, button) in self.edit.iter_mut().flat_map(|edit| &mut edit.buttons) {
            button.event(&Event::CaptureLost);
        }
    }

    fn take(&mut self, area: Rect) {
        let Some(image) = cut(&self.screens, &area) else { return };
        let words = |what, words: &str| (what, Button::new(words, ButtonKind::Normal));
        let copy = if self.jobs.is_some() { "複製圖片" } else { "複製" };
        let mut buttons = vec![(Do::Copy, Button::new(copy, ButtonKind::Primary))];
        if self.jobs.is_some() {
            buttons.push(words(Do::CopyText, "複製文字"));
        }
        buttons.extend([
            words(Do::Note, "送進筆記"),
            words(Do::Save, "另存圖片"),
            words(Do::Use(Tool::Cover), "遮蓋"),
            words(Do::Use(Tool::Frame), "紅框"),
            words(Do::Undo, "復原"),
            (Do::Back, Button::icon_only(Icon::Close, "重選")),
        ]);
        self.edit = Some(Edit {
            area,
            shot: Shot::new(image),
            tool: Tool::Cover,
            buttons,
            bar: Dips::default(),
            reading: None,
            output: None,
            note_uncertain: false,
            notice: None,
        });
    }

    pub fn act(&mut self, what: Do) -> Option<End> {
        self.act_checked(what, || Ok(()))
    }

    /// Before a worker can see any pixels the window must be ready to receive a reply or cancel the request.
    pub fn act_checked(&mut self, what: Do, prepare_text: impl FnOnce() -> Result<(), Error>) -> Option<End> {
        // While the button is down, the picture is not finished. Back lets go of what is being dragged.
        if self.from.is_some() {
            if what == Do::Back {
                self.from = None;
            }
            return None;
        }
        if what == Do::Enter && self.edit.is_none() {
            let area = self.under_pointer()?;
            self.take(area);
            return None;
        }
        let Some(edit) = &mut self.edit else { return (what == Do::Back).then_some(End::Nothing) };
        if edit.output.is_some() {
            // Leaving does not cancel a delivery which may have reached the other program.
            return (what == Do::Back).then_some(End::Nothing);
        }
        if edit.reading.is_some() {
            if what == Do::Back {
                self.stop_reading(Error::Cancelled.message());
            }
            return None;
        }
        edit.notice = None;
        match what {
            Do::Use(tool) => edit.tool = tool,
            Do::Undo => drop(edit.shot.undo()),
            Do::Copy | Do::Enter => return Some(End::Copy(edit.shot.result())),
            Do::CopyText => {
                edit.release_buttons();
                let started = match &self.jobs {
                    None => Err(Error::Unavailable),
                    Some(jobs) => prepare_text().and_then(|()| Pending::submit(jobs, &edit.shot)),
                };
                match started {
                    Ok(pending) => edit.reading = Some(pending),
                    Err(error) => edit.notice = Some(error.message()),
                }
            }
            Do::Note if edit.note_uncertain => edit.notice = Some("可能已送達，請先存檔再到筆記確認"),
            Do::Note => return Some(End::Note(edit.shot.result())),
            Do::Save => {
                edit.release_buttons();
                return Some(End::Save(edit.shot.result()));
            }
            Do::Back => self.edit = None,
            // What is already drawn belongs to the pixels below it, so the part stays then.
            Do::Nudge { .. } if !edit.shot.marks().is_empty() => {}
            Do::Nudge { x, y, is_stretching } => {
                let area = match is_stretching {
                    true => edit.area.stretched(x, y, &self.desktop),
                    false => edit.area.moved(x, y, &self.desktop),
                };
                if let Some(image) = cut(&self.screens, &area) {
                    (edit.area, edit.shot) = (area, Shot::new(image));
                }
            }
        }
        None
    }

    /// Draws everything above the picture of the screens. `scale` is pixels for each unit; the upper left corner of
    /// the desktop is at 0, 0. Outside of `area` the caller has made the picture darker.
    pub fn paint(&mut self, p: &mut Painter, ruler: &dyn Measure, scale: f32) {
        let t = p.theme;
        let desktop = self.desktop;
        let dips = |r: &Rect| {
            let to = |n: i32| n as f32 / scale;
            let (x, y) = (to(r.left() - desktop.left()), to(r.top() - desktop.top()));
            Dips::new(x, y, r.width() as f32 / scale, r.height() as f32 / scale)
        };
        let Some(area) = self.area() else { return };
        let at = dips(&area);
        let dragged = self.dragged();
        if let Some(edit) = &self.edit {
            let line = edit.shot.line() as f32 / scale;
            let [b, g, r] = FRAME_COLOR;
            // Marks count from the corner of the part.
            let on_screen = |part: &Rect| {
                let (x, y) = (part.left() as f32 / scale, part.top() as f32 / scale);
                Dips::new(at.x + x, at.y + y, part.width() as f32 / scale, part.height() as f32 / scale)
            };
            // While it is drawn, a mark is shown as it will be.
            let next = dragged.and_then(|dragged| inside(&dragged, &edit.area)).map(|area| edit.tool.mark(area));
            for mark in edit.shot.marks().iter().copied().chain(next) {
                match mark {
                    Mark::Cover(part) => p.fill(on_screen(&part), 0.0, 0),
                    Mark::Frame(part) => p.frame(on_screen(&part), 0.0, line, u32::from_le_bytes([b, g, r, 0])),
                }
            }
        }
        p.frame(at.inset(-1.0), 0.0, 1.0, t.accent);

        let screen = self.screens.iter().map(|screen| screen.area).find(|screen| screen.contains(self.pointer));
        let screen = dips(&screen.unwrap_or(desktop));
        let size = format!("{} × {}", area.width(), area.height());
        let status = self.text_status();
        let words = match status {
            Some(words) => words.to_owned(),
            None if self.edit.as_ref().is_some_and(|edit| !edit.shot.marks().is_empty()) => {
                format!("{size}　拖曳可遮蓋或加框，復原所有標記後可微調範圍")
            }
            None if self.is_editing() => format!("{size}　拖曳可遮蓋或加框，方向鍵微調範圍"),
            None if self.from.is_some() => size,
            None => format!("{size}　拖曳選範圍，按一下選視窗，Esc 離開"),
        };
        let width = p.measure(&words, Font::Small, None).0.ceil() + 4.0 * GAP;
        let wrap = width > screen.w;
        let height = if wrap {
            p.measure(&words, Font::Small, Some((screen.w - 2.0 * GAP).max(1.0))).1.ceil()
        } else {
            Font::Small.line()
        };
        let mut label = beside(&at, width.min(screen.w), height + 2.0 * GAP, &screen, true);
        self.paint_bar(p, ruler, &at, &screen, &mut label);
        // On a screen too short for even the controls, never draw a hint over a clickable action.
        if label.h == 0.0 {
            return;
        }
        p.fill(label, CORNER, t.tip);
        let text = if wrap {
            Text::wrapped(label.inset(GAP), &words, Font::Small, t.on_tip)
        } else {
            Text::new(label, &words, Font::Small, t.on_tip)
        };
        p.text(text.centered());
    }

    fn paint_bar(&mut self, p: &mut Painter, ruler: &dyn Measure, at: &Dips, screen: &Dips, label: &mut Dips) {
        // While something is drawn, the bar must not be in the way.
        let is_drawing = self.dragged().is_some();
        let Some(edit) = self.edit.as_mut() else { return };
        if is_drawing || edit.reading.is_some() || edit.output.is_some() {
            edit.bar = Dips::default();
            return;
        }
        let t = p.theme;
        // Make room for both copy actions even on a narrow display or at high scaling.
        let pad = 2.0 * GAP;
        let (mut x, mut row, mut whole) = (pad, 0.0, 0.0f32);
        for (_, button) in &mut edit.buttons {
            let width = button.width(ruler).min((screen.w - 2.0 * pad).max(0.0));
            if x > pad && x + width + pad > screen.w {
                x = pad;
                row += 1.0;
            }
            // Store the row until we know how much vertical space each can take.
            button.rect = Dips::new(x, row, width, CONTROL);
            whole = whole.max(x + width + pad);
            x += width + GAP;
        }
        let rows = row + 1.0;
        // Keep the mark below a selected tool and at least one line of text in every visible row.
        let minimum = Font::Body.line() + pad;
        let mut room = screen.h - pad - label.h - GAP;
        if room < rows * minimum && edit.notice.is_none() {
            label.h = 0.0;
            room = screen.h - pad;
        }
        let step = (room / rows).floor().clamp(minimum, CONTROL + pad);
        let visible = (room / step).floor().clamp(0.0, rows);
        if visible == 0.0 || screen.w < CONTROL + 2.0 * pad {
            edit.bar = Dips::default();
            for (_, button) in &mut edit.buttons {
                button.rect = Dips::default();
            }
            return;
        }
        let mut bar = beside(at, whole, pad + visible * step, screen, false);
        // Keep the controls near a short selection. Only move the hint up if the bar hits the bottom.
        if label.h > 0.0 && bar.y < label.bottom() + GAP {
            bar.y = (label.bottom() + GAP).min(screen.bottom() - bar.h).max(screen.y);
            label.y = label.y.min(bar.y - GAP - label.h).max(screen.y);
        }
        edit.bar = bar;
        p.fill(bar, CORNER, t.surface);
        p.frame(bar, CORNER, 1.0, t.border);
        for (what, button) in &mut edit.buttons {
            // On an exceptionally small desktop, leave only whole rows clickable. Shortcuts still work.
            if button.rect.y >= visible {
                button.rect = Dips::default();
                continue;
            }
            button.rect.x += bar.x;
            button.rect.y = bar.y + pad + button.rect.y * step;
            button.rect.h = step - pad;
            button.set_disabled(
                (*what == Do::Undo && edit.shot.marks().is_empty()) || (*what == Do::Note && edit.note_uncertain),
            );
            button.paint(p);
            if *what == Do::Use(edit.tool) {
                let at = button.rect;
                p.mark(Dips::new(at.x + pad, at.bottom() + GAP - 1.0, at.w - 2.0 * pad, 3.0), 1.5, t.accent);
            }
        }
    }
}

impl Tool {
    fn mark(self, area: Rect) -> Mark {
        match self {
            Self::Cover => Mark::Cover(area),
            Self::Frame => Mark::Frame(area),
        }
    }
}

/// A part of the desktop as a part of the picture that was cut out at `area`.
fn inside(part: &Rect, area: &Rect) -> Option<Rect> {
    let part = part.common(area)?;
    let (left, top) = (part.left() - area.left(), part.top() - area.top());
    Rect::new(left, top, left + part.width() as i32, top + part.height() as i32)
}

/// Above or below something, wherever there is room on the screen; inside it when there is none.
fn beside(at: &Dips, width: f32, height: f32, screen: &Dips, is_above: bool) -> Dips {
    let above = at.y - height - 2.0 * GAP;
    let below = at.bottom() + 2.0 * GAP;
    let fits_above = above >= screen.y;
    let fits_below = below + height <= screen.bottom();
    let y = match is_above {
        true if fits_above => above,
        true => at.y.max(screen.y) + 2.0 * GAP,
        false if fits_below => below,
        // Not above, because there is the size.
        false => at.bottom().min(screen.bottom()) - height - 2.0 * GAP,
    };
    let x = at.x.min(screen.right() - width).max(screen.x);
    let y = y.min(screen.bottom() - height).max(screen.y);
    Dips::new(x, y, width, height)
}
