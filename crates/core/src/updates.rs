//! What `FastSetup updates` says, one line of JSON. It comes from another program, so it is not trusted: it is only
//! taken as a whole, and anything that is not as described leaves nothing but the word that it failed.
use fast_protocol::Program;
use serde_json::Value;

use crate::settings::TOOLS;

/// The longest report that is looked at, in bytes.
pub const MOST_TEXT: usize = 64 * 1024;
/// Every program once: those that are opened from here, FastHub and FastSetup.
const MOST: usize = TOOLS.len() + 2;

/// What is known of updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Updates {
    /// Not looked yet.
    #[default]
    Unknown,
    Looking,
    NoSetup,
    NoFolder,
    Unreadable,
    Failed,
    Known(Vec<Update>),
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
            (!updates.iter().enumerate().any(is_twice)).then_some(Updates::Known(updates))
        }
        _ => None,
    }
}

fn read_update(update: &Value) -> Option<Update> {
    let product = update.get("product")?.as_str()?;
    let others = [Program::FastHub.name(), "FastSetup"];
    let name = TOOLS.iter().map(|tool| tool.name()).chain(others).find(|name| *name == product)?;
    let from = match update.get("from")? {
        Value::Null => None,
        from => Some(read_version(from)?),
    };
    Some(Update { name, from, to: read_version(update.get("to")?)? })
}

/// Three numbers of one to six digits, so that nothing else can be shown as a version.
fn read_version(version: &Value) -> Option<String> {
    let text = version.as_str()?;
    let is_number = |part: &str| (1..=6).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit());
    let parts: Vec<_> = text.split('.').collect();
    (parts.len() == 3 && parts.into_iter().all(is_number)).then(|| text.into())
}
