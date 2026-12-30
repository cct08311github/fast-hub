//! Times as they are shown in lists.

/// A time of day on a date, without saying where in the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
}

impl Time {
    /// Reads a time in UTC such as `2026-01-31T08:15:00Z`, the way the tools send it.
    pub fn from_text(text: &str) -> Option<Self> {
        let text = text.strip_suffix('Z')?;
        let (date, time) = text.split_once('T')?;
        let time = match time.split_once('.') {
            None => time,
            Some((clock, fraction)) if !fraction.is_empty() && fraction.bytes().all(|b| b.is_ascii_digit()) => clock,
            Some(_) => return None,
        };
        let numbers = |text: &str, sign: char, first| -> Option<[u16; 3]> {
            let mut parts = text.split(sign);
            let mut number = |width| -> Option<u16> {
                let part = parts.next()?;
                if part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                part.parse().ok()
            };
            let result = [number(first)?, number(2)?, number(2)?];
            parts.next().is_none().then_some(result)
        };
        let [year, month, day] = numbers(date, '-', 4)?;
        let [hour, minute, second] = numbers(time, ':', 2)?;
        let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        let is_real =
            (1601..=9999).contains(&year) && (1..=days).contains(&day) && hour < 24 && minute < 60 && second <= 60;
        is_real.then_some(Self { year, month, day, hour, minute })
    }

    /// Short: the time today, the day this year, the whole date otherwise.
    pub fn label(&self, now: &Self) -> String {
        let Self { year, month, day, hour, minute } = self;
        if (*year, *month, *day) == (now.year, now.month, now.day) {
            format!("今天 {hour:02}:{minute:02}")
        } else if *year == now.year {
            format!("{month}/{day}")
        } else {
            format!("{year}/{month}/{day}")
        }
    }
}

/// How long ago something was copied.
pub fn ago(milliseconds: u64) -> String {
    match milliseconds / 60_000 {
        0 => "剛剛".into(),
        minutes @ 1..=59 => format!("{minutes} 分鐘前"),
        minutes => format!("{} 小時前", minutes / 60),
    }
}
