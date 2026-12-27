//! What the window looks like: colors, fonts, and the rows and buttons that are drawn by hand.
use fast_look::{Palette, DARK, LIGHT};
use fastsetup_core::panel::{Face, Line, Tone};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{COLORREF, RECT, SIZE},
        Graphics::Gdi::{
            CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawFocusRect, DrawTextW, FillRect, GetDC,
            GetStockObject, GetSysColor, GetTextExtentPoint32W, LineTo, MoveToEx, ReleaseDC, RoundRect, SelectObject,
            SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_GRAYTEXT, COLOR_HIGHLIGHT,
            COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, DEFAULT_CHARSET, DT_CALCRECT, DT_CENTER,
            DT_EDITCONTROL, DT_END_ELLIPSIS, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FW_NORMAL,
            FW_SEMIBOLD, HBRUSH, HDC, HFONT, NULL_BRUSH, NULL_PEN, OUT_DEFAULT_PRECIS, PS_SOLID, SYS_COLOR_INDEX,
            TRANSPARENT,
        },
    },
};

/// Height of a row in the list, in DIPs.
pub const ROW: f32 = 48.0;
/// The check box of a row, and the space at both ends of the row and beside the box.
const BOX: f32 = 18.0;
const PAD: f32 = 14.0;
const BETWEEN: f32 = 12.0;

/// Colors as 0xRRGGBB, each by what it is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub back: u32,
    pub pane: u32,
    hover: u32,
    pressed: u32,
    selected: u32,
    /// Text on `selected` when it is not the usual one (high contrast).
    selected_ink: Option<u32>,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    accent_hover: u32,
    accent_pressed: u32,
    accent_ink: u32,
    good: u32,
    warning: u32,
    /// Text that tells of a problem, and the fill of a button that is dangerous. Not the same in high contrast.
    pub problem: u32,
    problem_fill: u32,
    problem_hover: u32,
    problem_pressed: u32,
    problem_ink: u32,
    pub line: u32,
    edge: u32,
}

impl Colors {
    pub fn of(palette: &Palette) -> Self {
        let p = palette;
        Self {
            back: p.back,
            pane: p.pane,
            hover: p.hover,
            pressed: p.pressed,
            selected: p.selected,
            selected_ink: None,
            ink: p.ink,
            muted: p.muted,
            accent: p.accent,
            accent_hover: p.accent_hover,
            accent_pressed: p.accent_pressed,
            accent_ink: p.accent_ink,
            good: p.good,
            warning: p.warning,
            problem: p.problem,
            problem_fill: p.problem,
            problem_hover: p.problem_hover,
            problem_pressed: p.problem_pressed,
            problem_ink: p.problem_ink,
            line: p.line,
            edge: p.edge,
        }
    }

    pub fn light_or_dark(is_dark: bool) -> Self {
        Self::of(if is_dark { &DARK } else { &LIGHT })
    }

    /// The colors the user chose for high contrast.
    pub fn high_contrast() -> Self {
        let get = |index: SYS_COLOR_INDEX| {
            // SAFETY: no pointers. Windows gives 0x00BBGGRR.
            unsafe { GetSysColor(index) }.swap_bytes() >> 8
        };
        let (back, ink) = (get(COLOR_WINDOW), get(COLOR_WINDOWTEXT));
        let (high, high_ink) = (get(COLOR_HIGHLIGHT), get(COLOR_HIGHLIGHTTEXT));
        Self {
            back,
            pane: back,
            hover: back,
            pressed: back,
            selected: high,
            selected_ink: Some(high_ink),
            ink,
            muted: ink,
            accent: high,
            accent_hover: high,
            accent_pressed: high,
            accent_ink: high_ink,
            good: ink,
            warning: ink,
            problem: ink,
            problem_fill: high,
            problem_hover: high,
            problem_pressed: high,
            problem_ink: high_ink,
            line: ink,
            edge: get(COLOR_GRAYTEXT),
        }
    }

    pub fn tone(&self, tone: Tone) -> u32 {
        match tone {
            Tone::Plain => self.ink,
            Tone::Dim => self.muted,
            Tone::Good => self.good,
            Tone::Warning => self.warning,
            Tone::Problem => self.problem,
        }
    }
}

pub fn color(rgb: u32) -> COLORREF {
    COLORREF(rgb.swap_bytes() >> 8)
}

/// Fonts and brushes for one scaling and one set of colors. Given back when it goes.
pub struct Style {
    pub dpi: u32,
    pub colors: Colors,
    pub large: HFONT,
    pub text: HFONT,
    pub strong: HFONT,
    pub small: HFONT,
    pub back: HBRUSH,
}

impl Style {
    pub fn new(dpi: u32, colors: Colors) -> Self {
        // The first of the fonts; for the letters it lacks, GDI takes the linked ones.
        let face = HSTRING::from(fast_look::FONT_MAIN.split(',').next().unwrap_or_default());
        let font = |size: f32, weight: u32| {
            let height = -(size * dpi as f32 / 96.0).round() as i32;
            // SAFETY: the name lives through the call.
            unsafe {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    &face,
                )
            }
        };
        Self {
            dpi,
            colors,
            large: font(fast_look::LARGE, FW_SEMIBOLD.0),
            text: font(fast_look::TEXT, FW_NORMAL.0),
            strong: font(fast_look::TEXT, FW_SEMIBOLD.0),
            small: font(fast_look::SMALL, FW_NORMAL.0),
            // SAFETY: no pointers.
            back: unsafe { CreateSolidBrush(color(colors.back)) },
        }
    }

    pub fn pixels(&self, dips: f32) -> i32 {
        (dips * self.dpi as f32 / 96.0).round() as i32
    }

    /// The size of one line of text.
    pub fn measure(&self, font: HFONT, text: &str) -> SIZE {
        let words: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        // SAFETY: the screen's device context is given back; the text and the size live through the calls.
        unsafe {
            let dc = GetDC(None);
            let before = SelectObject(dc, font.into());
            _ = GetTextExtentPoint32W(dc, &words, &mut size);
            SelectObject(dc, before);
            ReleaseDC(None, dc);
        }
        size
    }

    /// The height that the text takes when it is broken into lines of this width.
    pub fn height_of(&self, font: HFONT, text: &str, width: i32) -> i32 {
        let mut words: Vec<u16> = text.encode_utf16().collect();
        let mut area = RECT { right: width, ..Default::default() };
        // SAFETY: as in `measure`.
        unsafe {
            let dc = GetDC(None);
            let before = SelectObject(dc, font.into());
            DrawTextW(dc, &mut words, &mut area, DT_CALCRECT | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX);
            SelectObject(dc, before);
            ReleaseDC(None, dc);
        }
        area.bottom
    }

    pub fn fill(&self, dc: HDC, area: &RECT, rgb: u32) {
        // SAFETY: the brush is made and deleted here; `area` lives through the call.
        unsafe {
            let brush = CreateSolidBrush(color(rgb));
            FillRect(dc, area, brush);
            _ = DeleteObject(brush.into());
        }
    }

    /// A rectangle with round corners. Without `edge`, it has no outline.
    pub fn rounded(&self, dc: HDC, area: &RECT, fill: Option<u32>, edge: Option<(u32, f32)>, corner: f32) {
        // SAFETY: what is selected is taken out again before it is deleted.
        unsafe {
            let brush = fill.map(|rgb| CreateSolidBrush(color(rgb)));
            let pen = edge.map(|(rgb, width)| CreatePen(PS_SOLID, self.pixels(width).max(1), color(rgb)));
            let old_brush = SelectObject(dc, brush.map_or_else(|| GetStockObject(NULL_BRUSH), Into::into));
            let old_pen = SelectObject(dc, pen.map_or_else(|| GetStockObject(NULL_PEN), Into::into));
            let round = 2 * self.pixels(corner);
            // Without a pen, GDI leaves out the last row and column.
            let more = i32::from(pen.is_none());
            _ = RoundRect(dc, area.left, area.top, area.right + more, area.bottom + more, round, round);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            brush.map(|brush| DeleteObject(brush.into()));
            pen.map(|pen| DeleteObject(pen.into()));
        }
    }

    fn text_in(&self, dc: HDC, area: &mut RECT, text: &str, font: HFONT, rgb: u32, flags: u32) {
        let mut words: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the text and the area live through the call.
        unsafe {
            let before = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, color(rgb));
            let flags = windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(flags) | DT_NOPREFIX;
            DrawTextW(dc, &mut words, area, flags);
            SelectObject(dc, before);
        }
    }

    /// How far from the left edge of a row its name begins. A click left of that is on the box.
    pub fn name_start(&self) -> i32 {
        self.pixels(PAD) + self.pixels(BOX + BETWEEN)
    }

    /// One row of the list: the check box, the name over what it is for, and the state at the right.
    pub fn row(&self, dc: HDC, area: &RECT, line: &Line, look: &RowLook) {
        let colors = &self.colors;
        let back = if look.is_selected {
            colors.selected
        } else if look.is_hot {
            colors.hover
        } else {
            colors.pane
        };
        self.fill(dc, area, back);
        let on_selected = colors.selected_ink.filter(|_| look.is_selected);
        let ink = |usual: u32| on_selected.unwrap_or(usual);
        let middle = (area.top + area.bottom) / 2;
        let left = area.left + self.pixels(PAD);
        if line.can_choose {
            let size = self.pixels(BOX);
            let square = RECT { left, top: middle - size / 2, right: left + size, bottom: middle - size / 2 + size };
            if line.is_chosen {
                let fill = on_selected.unwrap_or(colors.accent);
                self.rounded(dc, &square, Some(fill), None, 4.0);
                let tick = if on_selected.is_some() { colors.selected } else { colors.accent_ink };
                self.tick(dc, &square, tick);
            } else {
                self.rounded(dc, &square, Some(colors.pane), Some((colors.edge, 1.5)), 4.0);
            }
        }
        let start = area.left + self.name_start();
        let end = area.right - self.pixels(PAD);
        // The state gets what it needs, but the names keep theirs. A long one is broken into two lines.
        let names = [(line.product.name(), self.strong), (line.about, self.small)]
            .map(|(text, font)| self.measure(font, text).cx)
            .into_iter()
            .max()
            .unwrap_or_default();
        let names = names.max(self.pixels(132.0));
        let room = (end - start - names - self.pixels(BETWEEN)).max(0);
        let width = self.measure(self.text, &line.state).cx.min(room);
        let split = end - width;
        let top = middle - self.pixels(18.0);
        let single = (DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS).0;
        let right = split - self.pixels(BETWEEN);
        let mut name = RECT { left: start, top, right, bottom: top + self.pixels(19.0) };
        self.text_in(dc, &mut name, line.product.name(), self.strong, ink(colors.ink), single);
        let mut about = RECT { left: start, top: name.bottom, right, bottom: name.bottom + self.pixels(17.0) };
        self.text_in(dc, &mut about, line.about, self.small, ink(colors.muted), single);

        let tone = ink(colors.tone(line.tone));
        let mut state = RECT { left: split, top: area.top, right: end, bottom: area.bottom };
        if self.measure(self.text, &line.state).cx <= width {
            self.text_in(dc, &mut state, &line.state, self.text, tone, single | DT_RIGHT.0);
        } else {
            let height = self.height_of(self.small, &line.state, width).min(self.pixels(36.0));
            state.top = middle - height / 2;
            state.bottom = state.top + height;
            let flags = (DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS | DT_RIGHT).0;
            self.text_in(dc, &mut state, &line.state, self.small, tone, flags);
        }
        // Between the rows.
        let line_at = RECT { left: start, top: area.bottom - 1, right: end, bottom: area.bottom };
        self.fill(dc, &line_at, colors.line);
        if look.has_focus {
            let inset = self.pixels(2.0);
            let frame = RECT {
                left: area.left + inset,
                top: area.top + inset,
                right: area.right - inset,
                bottom: area.bottom - inset,
            };
            let rgb = on_selected.unwrap_or(colors.accent);
            self.rounded(dc, &frame, None, Some((rgb, fast_look::FOCUS)), fast_look::CORNER);
        }
    }

    fn tick(&self, dc: HDC, square: &RECT, rgb: u32) {
        let at = |x: f32, y: f32| {
            let size = (square.right - square.left) as f32;
            (square.left + (x * size).round() as i32, square.top + (y * size).round() as i32)
        };
        // SAFETY: the pen is taken out again before it is deleted.
        unsafe {
            let pen = CreatePen(PS_SOLID, self.pixels(2.0), color(rgb));
            let before = SelectObject(dc, pen.into());
            let (x, y) = at(0.23, 0.52);
            _ = MoveToEx(dc, x, y, None);
            for (x, y) in [at(0.42, 0.70), at(0.76, 0.32)] {
                _ = LineTo(dc, x, y);
            }
            SelectObject(dc, before);
            _ = DeleteObject(pen.into());
        }
    }

    pub fn button(&self, dc: HDC, area: &RECT, face: &Face, look: &ButtonLook) {
        let colors = &self.colors;
        self.fill(dc, area, colors.back);
        let pick = |usual: u32, hot: u32, pressed: u32| {
            if look.is_pressed {
                pressed
            } else if look.is_hot {
                hot
            } else {
                usual
            }
        };
        let (fill, edge, ink) = if !face.is_enabled {
            (colors.back, Some(colors.line), colors.edge)
        } else if face.is_danger {
            let fill = pick(colors.problem_fill, colors.problem_hover, colors.problem_pressed);
            (fill, None, colors.problem_ink)
        } else if look.is_main {
            let fill = pick(colors.accent, colors.accent_hover, colors.accent_pressed);
            (fill, None, colors.accent_ink)
        } else {
            (pick(colors.pane, colors.hover, colors.pressed), Some(colors.edge), colors.ink)
        };
        self.rounded(dc, area, Some(fill), edge.map(|rgb| (rgb, 1.0)), fast_look::CORNER);
        let mut inside = *area;
        let flags = (DT_SINGLELINE | DT_VCENTER | DT_CENTER).0;
        self.text_in(dc, &mut inside, &face.words, self.text, ink, flags);
        if look.has_focus {
            let inset = self.pixels(3.0);
            let frame = RECT {
                left: area.left + inset,
                top: area.top + inset,
                right: area.right - inset,
                bottom: area.bottom - inset,
            };
            // SAFETY: `frame` lives through the call.
            unsafe {
                SetTextColor(dc, color(ink));
                _ = DrawFocusRect(dc, &frame);
            }
        }
    }
}

impl Drop for Style {
    fn drop(&mut self) {
        // SAFETY: made in `new` and used by nothing once the window has the new ones.
        unsafe {
            for font in [self.large, self.text, self.strong, self.small] {
                _ = DeleteObject(font.into());
            }
            _ = DeleteObject(self.back.into());
        }
    }
}

#[derive(Default)]
pub struct RowLook {
    pub is_selected: bool,
    pub is_hot: bool,
    pub has_focus: bool,
}

#[derive(Default)]
pub struct ButtonLook {
    pub is_main: bool,
    pub is_hot: bool,
    pub is_pressed: bool,
    pub has_focus: bool,
}

/// The window class of the controls of Windows that can be dark: the scroll bar of the list.
pub const DARK_CONTROLS: windows::core::PCWSTR = w!("DarkMode_Explorer");
