//! Where everything in the window is, and how it is drawn. In DIPs from the upper left corner of the window.
#![forbid(unsafe_code)]
use fast_ui::{
    icons::{self, Icon},
    input::Event,
    paint::{Font, Measure, Painter, Rect, Text},
    theme::{CORNER, GAP, ROW},
    widgets::Items,
};

use fasthub_core::text::{preview, shown};

use crate::hub::{Hub, Mode, Press, Preview};

const INPUT: f32 = 56.0;
const FOOTER: f32 = 40.0;
/// Free around the list and at the sides.
const EDGE: f32 = 2.0 * GAP;
/// How many rows the clipboard shows, and the settings, which are all seen at once until something is added or there
/// are updates.
const ROWS: usize = 15;
const SETTINGS: usize = 19;
const WIDTH: f32 = 660.0;
/// The pane beside the list of the clipboard.
const PANE: f32 = 320.0;
/// Enough for any pane; the rest is left out.
const MOST_PREVIEW: usize = 1500;
const MOST_FILES: usize = 30;

/// A picture to be drawn in the pane, by whoever can draw pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub id: u64,
    pub rect: Rect,
}

pub struct View {
    /// What the screen has room for.
    room: (f32, f32),
    /// The key hints at the bottom, which are buttons as well.
    hints: Vec<(Rect, Press)>,
    held: Option<Press>,
    hover: Option<Press>,
}

impl View {
    pub fn new(room: (f32, f32)) -> Self {
        Self { room: (room.0.max(0.0), room.1.max(0.0)), hints: Vec::new(), held: None, hover: None }
    }

    pub fn size(&self, hub: &Hub) -> (f32, f32) {
        // The search grows with what is found; the others stay as they are.
        let rows = match hub.mode() {
            Mode::Search => hub.rows.count().clamp(1, ROWS + 1),
            Mode::Clipboard => ROWS,
            Mode::Settings => SETTINGS,
        };
        let height = INPUT + rows as f32 * ROW + 2.0 * EDGE + FOOTER;
        (WIDTH.min(self.room.0) + self.pane_width(hub), height.min(self.room.1))
    }

    /// The pane goes first when the screen is narrow.
    fn pane_width(&self, hub: &Hub) -> f32 {
        let width = PANE.min(self.room.0 - WIDTH);
        if hub.mode() == Mode::Clipboard && width >= PANE / 2.0 {
            width
        } else {
            0.0
        }
    }

    /// Where the text is typed.
    pub fn input(width: f32) -> Rect {
        let left = 2.0 * EDGE + icons::SIZE + 3.0 * GAP;
        Rect::new(left, (INPUT - Font::Title.line()) / 2.0, width - left - 2.0 * EDGE, Font::Title.line())
    }

    pub fn place(&self, hub: &mut Hub) {
        let (width, height) = self.size(hub);
        let width = width - self.pane_width(hub) - 2.0 * EDGE;
        hub.list.set_rect(Rect::new(EDGE, INPUT + EDGE, width, height - INPUT - 2.0 * EDGE - FOOTER));
    }

    /// The hint that was clicked.
    pub fn mouse(&mut self, event: &Event) -> Option<Press> {
        let at = |x, y| self.hints.iter().find(|(rect, _)| rect.contains(x, y)).map(|(_, press)| *press);
        match *event {
            Event::Move(x, y) => self.hover = at(x, y),
            Event::Down(x, y) | Event::DoubleClick(x, y) => self.held = at(x, y),
            Event::Up(x, y) => return self.held.take().filter(|held| at(x, y) == Some(*held)),
            Event::Leave => self.hover = None,
            Event::CaptureLost => self.held = None,
            _ => {}
        }
        None
    }

    /// Draws everything but the text being typed and the picture that is returned.
    pub fn paint(&mut self, hub: &mut Hub, p: &mut Painter) -> Option<Slide> {
        let t = p.theme;
        let (width, height) = self.size(hub);
        p.fill(Rect::new(0.0, 0.0, width, height), 0.0, t.surface);
        let icon = if hub.mode() == Mode::Settings && !hub.takes_text() { Icon::Settings } else { Icon::Search };
        p.icon(Rect::new(2.0 * EDGE, 0.0, icons::SIZE, INPUT), icon, t.text_dim);
        if !hub.takes_text() {
            p.text(Text::new(Self::input(width), hub.placeholder(), Font::Title, t.text));
        }
        p.hairline(0.0, INPUT, width);

        hub.list.paint(p, &hub.rows);

        let pane = self.pane_width(hub);
        let pane = Rect::new(width - pane, INPUT, pane, height - INPUT - FOOTER);
        let slide = if pane.w > 0.0 { Self::pane(hub, pane, p) } else { None };
        self.footer(hub, Rect::new(0.0, height - FOOTER, width, FOOTER), p);
        // An edge of its own, because Windows 10 draws none around such a window.
        p.frame(Rect::new(0.0, 0.0, width, height), 0.0, 1.0, t.line);
        slide
    }

    /// The whole content of the chosen entry, as far as it fits.
    fn pane(hub: &Hub, pane: Rect, p: &mut Painter) -> Option<Slide> {
        let t = p.theme;
        let line = p.line_width(1.0);
        p.fill(Rect::new(pane.x, pane.y, line, pane.h), 0.0, t.line);
        let room = pane.inset(4.0 * GAP);
        let mut slide = None;
        p.clip(room, |p| {
            let mut say = |text: &str, ink| p.text(Text::wrapped(room, text, Font::Body, ink).sensitive());
            match hub.preview() {
                Preview::Nothing => {}
                Preview::Secret => say("看起來像密碼，所以不顯示內容。\n仍可貼上，請先確認要貼到哪裡。", t.text_dim),
                Preview::CoveredPin => {
                    say("看起來像密碼，仍保留在釘選中。\n取消釘選後 30 秒清除。請先確認已有備份。", t.text_dim)
                }
                Preview::Text(text) => {
                    // Cut here already, so that a long text is not looked through at every drawing.
                    let end = text.char_indices().nth(MOST_PREVIEW).map_or(text.len(), |(at, _)| at);
                    say(&preview(&text[..end]), t.text);
                }
                Preview::Files(files) => {
                    let line = Font::Body.line();
                    for (row, file) in files.iter().take(MOST_FILES).enumerate() {
                        let at = Rect::new(room.x, room.y + row as f32 * line, room.w, line);
                        // A name may hold characters that turn it around.
                        p.text(Text::new(at, &shown(file), Font::Body, t.text).sensitive());
                    }
                }
                Preview::Image(id, image) => {
                    // Never larger than it is.
                    let (w, h) = (image.width() as f32, image.height() as f32);
                    let scale = (room.w / w).min(room.h / h).min(1.0);
                    slide = Some(Slide { id, rect: Rect::new(room.x, room.y, w * scale, h * scale) });
                }
            }
        });
        slide
    }

    fn footer(&mut self, hub: &Hub, bar: Rect, p: &mut Painter) {
        let t = p.theme;
        p.fill(bar, 0.0, t.disabled);
        p.hairline(bar.x, bar.y, bar.w);
        self.hints.clear();
        let mut end = bar.right() - 2.0 * EDGE;
        let mut x = bar.x + 2.0 * EDGE;
        let choosing = hub.recording().is_some();
        if let Some(words) = hub.notice().filter(|_| !choosing) {
            let room = Rect::new(x, bar.y, end - x, bar.h);
            // Words of another tool may be in it.
            p.text(Text::new(room, words, Font::Body, t.text).sensitive());
            return;
        }
        let remark = if choosing { "" } else { hub.remark() };
        let width = p.measure(remark, Font::Small, None).0.ceil();
        p.text(Text::new(Rect::new(end - width, bar.y, width, bar.h), remark, Font::Small, t.text_dim));
        end -= width + 3.0 * GAP;
        for (key, words, press) in hub.hints() {
            let cap = p.measure(key, Font::Small, None).0.ceil() + 3.0 * GAP;
            let room = p.measure(words, Font::Small, None).0.ceil();
            let whole = Rect::new(x - GAP, bar.y + 6.0, cap + room + 4.0 * GAP, bar.h - 12.0);
            if whole.right() > end {
                break;
            }
            if self.hover == Some(press) {
                p.fill(whole, CORNER, if self.held == Some(press) { t.pressed } else { t.hover });
            }
            let height = 22.0;
            let box_ = Rect::new(x, bar.y + (bar.h - height) / 2.0, cap, height);
            p.fill(box_, 4.0, t.surface);
            p.frame(box_, 4.0, 1.0, t.line);
            p.text(Text::new(box_, key, Font::Small, t.text).centered());
            let words_at = Rect::new(box_.right() + 1.5 * GAP, bar.y, room, bar.h);
            p.text(Text::new(words_at, words, Font::Small, t.text_dim));
            self.hints.push((whole, press));
            x = whole.right() + 1.5 * GAP;
        }
        if choosing && end > x {
            if let Some(words) = hub.notice() {
                p.text(Text::new(Rect::new(x, bar.y, end - x, bar.h), words, Font::Body, t.text).sensitive());
            }
        }
    }
}

/// How large a picture is drawn, for making it smaller only once.
pub fn pixels(rect: &Rect, scale: f32) -> (usize, usize) {
    let whole = |n: f32| ((n * scale).round() as usize).max(1);
    (whole(rect.w), whole(rect.h))
}

/// So many drawings that failed one after the other are tried again at once. After them it is no use to.
const MOST_LOSSES: u8 = 3;

/// What to do about a drawing that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterLoss {
    /// Ask for another drawing.
    Again,
    /// Give up and say so. Only once for a row of failures.
    Report,
    /// It was told already; whatever draws next tries again.
    Quiet,
}

/// How many drawings in a row were lost.
#[derive(Default)]
pub struct Losses(u8);

impl Losses {
    pub fn lost(&mut self) -> AfterLoss {
        // A window that never draws again must not overflow the count, which would end the program.
        self.0 = self.0.saturating_add(1);
        match self.0 {
            ..=MOST_LOSSES => AfterLoss::Again,
            n if n == MOST_LOSSES + 1 => AfterLoss::Report,
            _ => AfterLoss::Quiet,
        }
    }

    pub fn drawn(&mut self) {
        self.0 = 0;
    }
}

/// For tests and for whoever has no screen: characters of the usual widths.
pub struct Plain;

impl Measure for Plain {
    fn measure(&self, text: &str, font: Font, wrap: Option<f32>) -> (f32, f32) {
        let width: f32 = text.chars().map(|c| if c.is_ascii() { 0.55 } else { 1.0 } * font.size()).sum();
        let lines = wrap.map_or(1.0, |room| (width / room.max(1.0)).ceil().max(1.0));
        (wrap.map_or(width, |room| width.min(room)), lines * font.line())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_that_fail() {
        let mut losses = Losses::default();
        for _ in 0..2 {
            for _ in 0..3 {
                assert_eq!(losses.lost(), AfterLoss::Again);
            }
            assert_eq!(losses.lost(), AfterLoss::Report);
            for _ in 5..=300 {
                assert_eq!(losses.lost(), AfterLoss::Quiet);
            }
            // The second round counts from the start again.
            losses.drawn();
        }
    }
}
