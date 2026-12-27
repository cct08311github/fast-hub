//! Choosing a part of the screen and covering what nobody should see. All positions are real pixels of the whole
//! desktop, so screens with different scaling need no conversion. A screen left of the main one has negative ones.
use crate::image::Image;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// From `left`, `top` up to but not including `right`, `bottom`. Never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Far more than any desktop, and small enough that no sum overflows.
const FARTHEST: i32 = 1 << 24;

impl Rect {
    /// None when it is empty or absurdly far away.
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Option<Self> {
        let is_near = [left, top, right, bottom].iter().all(|n| (-FARTHEST..=FARTHEST).contains(n));
        (is_near && left < right && top < bottom).then_some(Self { left, top, right, bottom })
    }

    /// The part between two pixels, both of them included, whichever way the mouse went.
    pub fn between(a: Point, b: Point) -> Option<Self> {
        let past = |n: i32| n.checked_add(1);
        Self::new(a.x.min(b.x), a.y.min(b.y), past(a.x.max(b.x))?, past(a.y.max(b.y))?)
    }

    /// The pixels touched by a part of a picture that is shown `scale` times as large. It always grows to whole
    /// pixels, so covering something never leaves a strip at the edge.
    pub fn touched(left: f64, top: f64, right: f64, bottom: f64, scale: f64) -> Option<Self> {
        if !(scale.is_finite() && scale > 0.0) {
            return None;
        }
        // `as` turns NaN into 0 and stops at the largest number, so nothing here can overflow.
        let near = |n: f64| (n as i32).clamp(-FARTHEST, FARTHEST);
        let down = |n: f64| near((n / scale).floor());
        let up = |n: f64| near((n / scale).ceil());
        Self::new(down(left.min(right)), down(top.min(bottom)), up(left.max(right)), up(top.max(bottom)))
    }

    pub fn left(&self) -> i32 {
        self.left
    }

    pub fn top(&self) -> i32 {
        self.top
    }

    pub fn width(&self) -> usize {
        (self.right - self.left) as usize
    }

    pub fn height(&self) -> usize {
        (self.bottom - self.top) as usize
    }

    pub fn contains(&self, at: Point) -> bool {
        (self.left..self.right).contains(&at.x) && (self.top..self.bottom).contains(&at.y)
    }

    pub fn common(&self, other: &Self) -> Option<Self> {
        Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    /// The smallest part that holds all of them.
    pub fn around(all: &[Self]) -> Option<Self> {
        Self::new(
            all.iter().map(|r| r.left).min()?,
            all.iter().map(|r| r.top).min()?,
            all.iter().map(|r| r.right).max()?,
            all.iter().map(|r| r.bottom).max()?,
        )
    }

    /// Moved with the arrow keys. Stops at the edge and keeps its size.
    pub fn moved(&self, x: i32, y: i32, inside: &Self) -> Self {
        // An area larger than `inside` stays where it is.
        let step = |by: i32, low: i32, high: i32| if low > high { 0 } else { by.clamp(low, high) };
        let x = step(x, inside.left - self.left, inside.right - self.right);
        let y = step(y, inside.top - self.top, inside.bottom - self.bottom);
        Self { left: self.left + x, top: self.top + y, right: self.right + x, bottom: self.bottom + y }
    }

    /// The right and lower edge moved with the arrow keys. At least one pixel stays.
    pub fn stretched(&self, x: i32, y: i32, inside: &Self) -> Self {
        Self {
            right: self.right.saturating_add(x).min(inside.right).max(self.left + 1),
            bottom: self.bottom.saturating_add(y).min(inside.bottom).max(self.top + 1),
            ..*self
        }
    }
}

/// The visible part of the topmost window at a point, for a click without dragging. `windows` go from top to bottom.
pub fn window_at(windows: &[Rect], at: Point, desktop: &Rect) -> Option<Rect> {
    windows.iter().find(|window| window.contains(at))?.common(desktop)
}

/// One screen and what it showed.
pub struct Screen {
    pub area: Rect,
    pub image: Image,
}

/// Cuts a part out of all screens. Where there is no screen it stays black.
pub fn cut(screens: &[Screen], area: &Rect) -> Option<Image> {
    let mut image = Image::black(area.width(), area.height())?;
    for screen in screens {
        let is_whole = screen.image.width() == screen.area.width() && screen.image.height() == screen.area.height();
        let Some(part) = screen.area.common(area).filter(|_| is_whole) else { continue };
        for y in part.top..part.bottom {
            let from =
                screen.image.row((y - screen.area.top) as usize, (part.left - screen.area.left) as usize, part.width());
            image
                .row_mut((y - area.top) as usize, (part.left - area.left) as usize, part.width())
                .copy_from_slice(from);
        }
    }
    Some(image)
}

/// A screenshot while it is being worked on. Only `result` gives a picture away, and in that one the covered pixels
/// are gone.
pub struct Shot {
    image: Image,
    covers: Vec<Rect>,
}

impl Shot {
    pub fn new(image: Image) -> Self {
        Self { image, covers: Vec::new() }
    }

    /// The picture without covers, only for drawing it on the screen.
    pub fn original(&self) -> &Image {
        &self.image
    }

    pub fn covers(&self) -> &[Rect] {
        &self.covers
    }

    /// Positions count from the upper left corner of the picture. False when nothing of the picture is touched.
    pub fn cover(&mut self, area: Rect) -> bool {
        let whole = Rect::new(0, 0, self.image.width() as i32, self.image.height() as i32);
        let part = whole.and_then(|whole| whole.common(&area));
        self.covers.extend(part);
        part.is_some()
    }

    pub fn uncover_last(&mut self) {
        self.covers.pop();
    }

    /// The picture with every covered pixel overwritten in black.
    pub fn result(&self) -> Image {
        let mut image = self.image.clone();
        for area in &self.covers {
            for y in area.top..area.bottom {
                image.row_mut(y as usize, area.left as usize, area.width()).fill(0);
            }
        }
        image
    }
}
