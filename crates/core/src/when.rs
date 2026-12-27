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
        let numbers = |text: &str, sign| -> Option<[u16; 3]> {
            let is_plain = |part: &&str| (2..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
            let parts: Vec<u16> =
                text.split(sign).map(|part| Some(part).filter(is_plain)?.parse().ok()).collect::<Option<_>>()?;
            parts.try_into().ok()
        };
        let [year, month, day] = numbers(date, '-')?;
        let [hour, minute, second] = numbers(time.split('.').next()?, ':')?;
        let is_real = (1601..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && hour < 24
            && minute < 60
            && second <= 60;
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
