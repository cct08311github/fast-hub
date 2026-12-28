//! A picture as plain pixels, and the only picture format that is taken from the clipboard: an uncompressed DIB.
use zeroize::Zeroizing;

/// 100 million pixels: twelve screens of 3840 × 2160.
pub const MOST_PIXELS: usize = 100_000_000;
const LONGEST_SIDE: usize = 1 << 20;

/// Pixels from top to bottom without gaps, three bytes each: blue, green, red.
/// The same order as `image` in the format the tools talk in.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    width: usize,
    height: usize,
    pixels: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Image({} × {})", self.width, self.height)
    }
}

impl Image {
    /// A black picture. None when it is empty or too large.
    pub fn black(width: usize, height: usize) -> Option<Self> {
        let is_sane = width <= LONGEST_SIDE && height <= LONGEST_SIDE;
        let count = width.checked_mul(height).filter(|count| is_sane && (1..=MOST_PIXELS).contains(count))?;
        Some(Self { width, height, pixels: Zeroizing::new(vec![0; count * 3]) })
    }

    /// From rows of four bytes for each pixel, the way Windows hands out the screen.
    pub fn from_screen(width: usize, height: usize, rows: &[u8]) -> Option<Self> {
        let mut image = Self::black(width, height)?;
        if rows.len() != width * height * 4 {
            return None;
        }
        for (to, from) in image.pixels.chunks_exact_mut(3).zip(rows.chunks_exact(4)) {
            to.copy_from_slice(&from[..3]);
        }
        Some(image)
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The pixels from column `x` up to `x + width` of a row. They must lie inside.
    pub(crate) fn row_mut(&mut self, y: usize, x: usize, width: usize) -> &mut [u8] {
        let start = (y * self.width + x) * 3;
        &mut self.pixels[start..start + width * 3]
    }

    pub(crate) fn row(&self, y: usize, x: usize, width: usize) -> &[u8] {
        let start = (y * self.width + x) * 3;
        &self.pixels[start..start + width * 3]
    }

    /// Reads `CF_DIB`. It comes from another program, so nothing in it is believed: only 24 and 32 bits without
    /// compression are taken, and all rows must be there.
    pub fn from_dib(dib: &[u8]) -> Option<Self> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(dib.get(at..at + 2)?.try_into().ok()?));
        let u32_at = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
        let header = u32_at(0)? as usize;
        let width = usize::try_from(u32_at(4)? as i32).ok()?;
        let height = u32_at(8)? as i32;
        let bits = usize::from(u16_at(14)?);
        let compression = u32_at(16)?;
        if ![40, 108, 124].contains(&header) || u16_at(12)? != 1 || ![24, 32].contains(&bits) {
            return None;
        }
        let masks = match compression {
            0 => 0,
            // The masks stand behind the short header and inside the long ones, at the same place.
            3 if [u32_at(40)?, u32_at(44)?, u32_at(48)?] == [0xFF_0000, 0xFF00, 0xFF] => {
                if header == 40 {
                    12
                } else {
                    0
                }
            }
            _ => return None,
        };
        let palette = (u32_at(32)? as usize).checked_mul(4)?;
        let rows = dib.get((header + masks).checked_add(palette)?..)?;

        // Before the picture is made: a few bytes that announce a huge one must cost nothing.
        let stride = width.checked_mul(bits)?.div_ceil(32) * 4;
        if rows.len() < stride.checked_mul(height.unsigned_abs() as usize)? {
            return None;
        }
        let mut image = Self::black(width, height.unsigned_abs() as usize)?;
        for (y, row) in rows.chunks_exact(stride).take(image.height).enumerate() {
            let y = if height < 0 { y } else { image.height - 1 - y };
            for (to, from) in image.row_mut(y, 0, width).chunks_exact_mut(3).zip(row.chunks_exact(bits / 8)) {
                to.copy_from_slice(&from[..3]);
            }
        }
        Some(image)
    }

    /// `CF_DIB` with 24 bits, from bottom to top as every program expects it.
    pub fn to_dib(&self) -> Zeroizing<Vec<u8>> {
        let stride = (self.width * 24).div_ceil(32) * 4;
        let mut dib = Zeroizing::new(Vec::with_capacity(40 + stride * self.height));
        let long = |n: usize| (n as u32).to_le_bytes();
        dib.extend_from_slice(&long(40));
        dib.extend_from_slice(&long(self.width));
        dib.extend_from_slice(&long(self.height));
        dib.extend_from_slice(&[1, 0, 24, 0]);
        dib.extend_from_slice(&long(0));
        dib.extend_from_slice(&long(stride * self.height));
        dib.extend_from_slice(&[0; 16]);
        for y in (0..self.height).rev() {
            dib.extend_from_slice(self.row(y, 0, self.width));
            let full = dib.len().next_multiple_of(4);
            dib.resize(full, 0);
        }
        dib
    }

    /// Made smaller for showing it, in rows of four bytes for each pixel. Every pixel is the average of those it
    /// stands for. None when it would be empty or larger than it is.
    pub fn shrunk(&self, width: usize, height: usize) -> Option<Zeroizing<Vec<u8>>> {
        if !(1..=self.width).contains(&width) || !(1..=self.height).contains(&height) {
            return None;
        }
        let part = |at: usize, of: usize, all: usize| at * all / of..(at + 1) * all / of;
        let mut rows = Zeroizing::new(Vec::with_capacity(width * height * 4));
        for y in 0..height {
            for x in 0..width {
                let (xs, ys) = (part(x, width, self.width), part(y, height, self.height));
                // Of 64 bits: a few million bright pixels are more than 32 bits hold.
                let count = (xs.len() * ys.len()) as u64;
                let mut sums = [0u64; 3];
                for y in ys {
                    for pixel in self.row(y, xs.start, xs.len()).chunks_exact(3) {
                        sums.iter_mut().zip(pixel).for_each(|(sum, value)| *sum += u64::from(*value));
                    }
                }
                rows.extend(sums.map(|sum| (sum / count) as u8));
                rows.push(0xFF);
            }
        }
        Some(rows)
    }

    /// The same picture for `capture`, the way the tools hand one over.
    pub fn to_message(&self) -> fast_protocol::Image {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digit = |bits: u32| char::from(DIGITS[(bits & 63) as usize]);
        let mut pixels = String::with_capacity(self.pixels.len() / 3 * 4);
        for pixel in self.pixels.chunks_exact(3) {
            let bits = u32::from_be_bytes([0, pixel[0], pixel[1], pixel[2]]);
            pixels.extend([digit(bits >> 18), digit(bits >> 12), digit(bits >> 6), digit(bits)]);
        }
        fast_protocol::Image { width: self.width as u64, height: self.height as u64, pixels }
    }
}
