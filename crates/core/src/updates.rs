//! What `FastSetup updates` says, one line of JSON. It comes from another program, so it is not trusted: it is only
//! taken as a whole, and anything that is not as described leaves nothing but the word that it failed.
use fast_protocol::Program;
use serde_json::Value;

use crate::settings::TOOLS;

/// The longest report that is looked at, in bytes.
pub const MOST_TEXT: usize = 64 * 1024;
/// Every program once: those that are opened from here, FastHub and FastSetup.
const MOST: usize = TOOLS.len() + 2;
/// The most that is told of as unclear or unusable.
const MOST_COUNT: u64 = 999;

/// What is known of updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Updates {
    /// Not looked yet.
    #[default]
    Unknown,
    Looking,
    NoSetup,
    /// FastSetup is there but is not run by itself, because this FastHub is not the installed one. Never read from a
    /// report.
    Unasked,
    NoFolder,
    Unreadable,
    Failed,
    /// FastSetup did not say in the time it has.
    Late,
    Known(Vec<Update>),
    /// Nothing to update, but so many programs are there whose state is unclear.
    Unclear(u16),
    /// Nothing to update, but so many releases in the folder cannot be used.
    Unusable(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub name: &'static str,
    /// None when what is there is unclear and is installed once more.
    pub from: Option<String>,
    pub to: String,
}

impl Updates {
    pub fn from_text(text: &str) -> Self {
        read(text).unwrap_or(Self::Failed)
    }
}

fn read(text: &str) -> Option<Updates> {
    if text.len() > MOST_TEXT {
        return None;
    }
    let report: Value = serde_json::from_str(text).ok()?;
    if report.get("format")?.as_u64()? != 1 {
        return None;
    }
    match (report.get("problem"), report.get("updates")) {
        (Some(problem), None) => match problem.as_str()? {
            "no-folder" => Some(Updates::NoFolder),
            "unreadable" => Some(Updates::Unreadable),
            _ => None,
        },
        (None, Some(list)) => {
            let list = list.as_array().filter(|list| list.len() <= MOST)?;
            let updates: Vec<Update> = list.iter().map(read_update).collect::<Option<_>>()?;
            let is_twice = |(at, update): (usize, &Update)| updates[..at].iter().any(|other| other.name == update.name);
            if updates.iter().enumerate().any(is_twice) {
                return None;
            }
            // None inside: not told. None outside: not as described.
            let count = |name| match report.get(name) {
                None => Some(None),
                Some(count) => count.as_u64().filter(|count| (1..=MOST_COUNT).contains(count)).map(|n| Some(n as u16)),
            };
            let (unclear, unusable) = (count("unclear")?, count("unusable")?);
            Some(match (unclear, unusable) {
                (Some(count), _) if updates.is_empty() => Updates::Unclear(count),
                (None, Some(count)) if updates.is_empty() => Updates::Unusable(count),
                _ => Updates::Known(updates),
            })
        }
        _ => None,
    }
}

fn read_update(update: &Value) -> Option<Update> {
    let product = update.get("product")?.as_str()?;
    let others = [Program::FastHub.name(), "FastSetup"];
    let name = TOOLS.iter().map(|tool| tool.name()).chain(others).find(|name| *name == product)?;
    let (from, from_number) = match update.get("from")? {
        Value::Null => (None, None),
        from => {
            let (text, number) = read_version(from)?;
            (Some(text), Some(number))
        }
    };
    let (to, to_number) = read_version(update.get("to")?)?;
    from_number.is_none_or(|from| from < to_number).then_some(Update { name, from, to })
}

/// Three numbers of one to six digits without leading zeros, as FastSetup takes them, so that nothing else can be
/// shown as a version. With the text come the numbers, to tell which is older.
fn read_version(version: &Value) -> Option<(String, [u32; 3])> {
    let text = version.as_str()?;
    let number = |part: &str| {
        let is_plain = (1..=6).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit());
        let is_padded = part.len() > 1 && part.starts_with('0');
        part.parse().ok().filter(|_| is_plain && !is_padded)
    };
    let numbers: Vec<u32> = text.split('.').map(number).collect::<Option<_>>()?;
    Some((text.into(), numbers.try_into().ok()?))
}
