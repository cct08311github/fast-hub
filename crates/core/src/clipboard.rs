//! What is remembered of the clipboard, and for how long. Only in memory; what is dropped is overwritten first.
use std::collections::VecDeque;

use zeroize::Zeroizing;

use crate::{
    image::Image,
    secret::looks_secret,
    text::{lower, shown},
    Millis,
};

const MOST_ITEMS: usize = 200;
const MOST_BYTES: usize = 256 << 20;
const KEEP: Millis = 8 * 60 * 60 * 1000;
const KEEP_SECRET: Millis = 30 * 1000;

pub const MOST_TEXT_BYTES: usize = 4 << 20;
pub const MOST_IMAGE_BYTES: usize = 64 << 20;
pub const MOST_FILES: usize = 10_000;

/// Programs whose copies are never remembered, besides those the user adds. Passwords and what comes from another
/// computer. The program is that of the window that owns the clipboard: it may be unknown, and it can be feigned.
const NEVER_FROM: [&str; 7] =
    ["fastvault.exe", "fastremote.exe", "mstsc.exe", "msrdc.exe", "rdpclip.exe", "keepass.exe", "keepassxc.exe"];

/// What is known about a copy before its content is read.
#[derive(Clone, Debug, Default)]
pub struct Offer {
    /// One of the formats that ask not to be recorded is there.
    pub is_excluded: bool,
    /// The bytes of `CanIncludeInClipboardHistory`, when that format is there.
    pub history_mark: Option<Vec<u8>>,
    /// The file name of the program that copied, when it could be found.
    pub program: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    /// The program that copied asked for it.
    Marked,
    /// The program is on the list of those that are not recorded.
    Program,
    TooLarge,
    Empty,
}

impl Offer {
    /// Whether the content may be read at all. `also_not` are the programs the user has added.
    pub fn check(&self, also_not: &[String]) -> Result<(), Skipped> {
        // A mark that is not exactly 1 counts as "do not".
        if self.is_excluded || self.history_mark.as_deref().is_some_and(|mark| mark != 1u32.to_le_bytes()) {
            return Err(Skipped::Marked);
        }
        let is_never = |program: &str| {
            let same = |name: &str| name.to_lowercase() == program.to_lowercase();
            NEVER_FROM.iter().any(|name| same(name)) || also_not.iter().any(|name| same(name))
        };
        match &self.program {
            Some(program) if is_never(program) => Err(Skipped::Program),
            _ => Ok(()),
        }
    }
}

/// A conditional copy may be tried again only when the clipboard could not be opened at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyResult {
    Copied,
    Busy,
    /// The sequence changed or the caller withdrew permission before the clear. The caller knows which.
    Changed,
    /// Nothing was cleared. Keep only the system code, if there is one.
    Failed(Option<i32>),
    /// Cleared, then cancelled or failed. If cleanup also failed, markers may remain, never the new text.
    Cleared(Option<i32>),
}

#[derive(Clone, PartialEq, Eq)]
pub enum Content {
    Text(Zeroizing<String>),
    Files(Zeroizing<Vec<String>>),
    Image(Image),
}

/// Only the kind, so that what was copied never gets into a log or the output of a test.
impl std::fmt::Debug for Content {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text",
            Self::Files(_) => "Files",
            Self::Image(_) => "Image",
        })
    }
}

impl Content {
    /// Reads `CF_UNICODETEXT`. The memory may be larger than the text, and its end is not believed to be marked.
    pub fn from_text(memory: &[u8]) -> Self {
        Self::Text(Zeroizing::new(decode(units(memory).take_while(|unit| *unit != 0))))
    }

    /// Reads `CF_HDROP`: 20 bytes in front, then names that each end with zero, then one more zero.
    pub fn from_drop(memory: &[u8]) -> Option<Self> {
        let start = u32::from_le_bytes(memory.get(..4)?.try_into().ok()?) as usize;
        let is_wide = memory.get(16..20)? != [0; 4];
        let mut rest = memory.get(start..)?;
        let mut files = Zeroizing::new(Vec::new());
        while is_wide && files.len() <= MOST_FILES && units(rest).next().is_some_and(|unit| unit != 0) {
            let name = units(rest).take_while(|unit| *unit != 0);
            rest = rest.get(2 * (name.clone().count() + 1)..).unwrap_or_default();
            // A name that is not proper Unicode could not be found again.
            if char::decode_utf16(name.clone()).any(|c| c.is_err()) {
                return None;
            }
            files.push(decode(name));
        }
        Some(Self::Files(files))
    }

    /// The bytes to put on the clipboard as `CF_UNICODETEXT`, `CF_HDROP` or `CF_DIB`.
    pub fn to_memory(&self) -> Zeroizing<Vec<u8>> {
        let (header, texts): (&[u8], &[String]) = match self {
            Self::Text(text) => (&[], std::slice::from_ref(text)),
            Self::Files(files) => (&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0], files),
            Self::Image(image) => return image.to_dib(),
        };
        let end: &[u8] = if header.is_empty() { &[] } else { &[0, 0] };
        let units = || texts.iter().flat_map(|text| text.encode_utf16().chain([0]));
        // Made in its full size, because memory that grows leaves copies behind.
        let mut memory = Zeroizing::new(Vec::with_capacity(header.len() + 2 * units().count() + end.len()));
        memory.extend_from_slice(header);
        units().for_each(|unit| memory.extend_from_slice(&unit.to_le_bytes()));
        memory.extend_from_slice(end);
        memory
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Files(files) => files.iter().map(String::len).sum(),
            Self::Image(image) => image.pixels().len(),
        }
    }

    fn check(&self) -> Result<(), Skipped> {
        let (is_empty, most_bytes) = match self {
            Self::Text(text) => (text.is_empty(), MOST_TEXT_BYTES),
            Self::Files(files) if files.len() > MOST_FILES => return Err(Skipped::TooLarge),
            Self::Files(files) => (files.is_empty(), MOST_TEXT_BYTES),
            Self::Image(_) => (false, MOST_IMAGE_BYTES),
        };
        if is_empty {
            Err(Skipped::Empty)
        } else if self.bytes() > most_bytes {
            Err(Skipped::TooLarge)
        } else {
            Ok(())
        }
    }
}

/// The text, made in its full size, because a text that grows leaves copies behind.
fn decode(units: impl Iterator<Item = u16> + Clone) -> String {
    let chars = || char::decode_utf16(units.clone()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER));
    let mut text = String::with_capacity(chars().map(char::len_utf8).sum());
    chars().for_each(|c| text.push(c));
    text
}

fn units(memory: &[u8]) -> impl Iterator<Item = u16> + Clone + '_ {
    memory.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair))
}

/// Restrictions for the next time this item is put on the Windows clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    Standard,
    /// May be kept here, but must not sync to another computer.
    LocalOnly,
    /// Also keep out of clipboard history. Covered, kept for 30 seconds, never pinned.
    Secret,
}

pub struct Item {
    pub id: u64,
    pub content: Content,
    pub program: Option<String>,
    pub privacy: Privacy,
    copied_at: Millis,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Self { id, content, privacy, .. } = self;
        f.debug_struct("Item").field("id", id).field("kind", content).field("privacy", privacy).finish_non_exhaustive()
    }
}

impl Item {
    pub fn is_secret(&self) -> bool {
        self.privacy == Privacy::Secret
    }

    pub fn copied_at(&self) -> Millis {
        self.copied_at
    }

    pub fn expires_at(&self) -> Millis {
        self.copied_at + if self.is_secret() { KEEP_SECRET } else { KEEP }
    }

    /// What the list shows. A covered entry does not even tell its length.
    pub fn preview(&self) -> String {
        match &self.content {
            _ if self.is_secret() => "••••••••".into(),
            Content::Text(text) => shown(text),
            Content::Files(files) => {
                let first = shown(files[0].rsplit(['\\', '/']).next().unwrap_or_default());
                if files.len() == 1 {
                    first
                } else {
                    format!("{first} 等 {} 個項目", files.len())
                }
            }
            Content::Image(image) => format!("圖片 {} × {}", image.width(), image.height()),
        }
    }
}

/// The newest entry comes first.
#[derive(Default)]
pub struct History {
    items: VecDeque<Item>,
    last_id: u64,
    /// Whether entries have gone while another was added, and nobody has asked since.
    has_dropped: bool,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "History({} items)", self.items.len())
    }
}

impl History {
    /// Remembers a copy and returns its id. The same content again moves to the top and starts anew.
    pub fn add(&mut self, content: Content, program: Option<String>, now: Millis) -> Result<u64, Skipped> {
        self.add_from(content, program, false, now)
    }

    pub fn add_from(
        &mut self,
        content: Content,
        program: Option<String>,
        mut local_only: bool,
        now: Millis,
    ) -> Result<u64, Skipped> {
        content.check()?;
        self.has_dropped |= self.expire(now);
        self.items.retain(|item| {
            let same = item.content == content;
            // A duplicate moves to the front without losing a previous restriction.
            local_only |= same && item.privacy == Privacy::LocalOnly;
            !same
        });
        self.last_id += 1;
        let privacy = match &content {
            Content::Text(text) if looks_secret(text) => Privacy::Secret,
            _ if local_only => Privacy::LocalOnly,
            _ => Privacy::Standard,
        };
        self.items.push_front(Item { id: self.last_id, content, program, privacy, copied_at: now });
        while self.items.len() > MOST_ITEMS || self.bytes() > MOST_BYTES {
            self.items.pop_back();
            self.has_dropped = true;
        }
        Ok(self.last_id)
    }

    /// Whether `add` has let entries go, too old or too many, since this was last asked. The same content moving to
    /// the top does not count.
    pub fn take_dropped(&mut self) -> bool {
        std::mem::take(&mut self.has_dropped)
    }

    /// Whether something was too old and is gone now.
    pub fn expire(&mut self, now: Millis) -> bool {
        let before = self.items.len();
        self.items.retain(|item| now < item.expires_at());
        self.items.len() != before
    }

    /// When `expire` has to be called next.
    pub fn next_expiry(&self) -> Option<Millis> {
        self.items.iter().map(Item::expires_at).min()
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter()
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Entries that contain the text, in upper or lower case. Covered entries are not searched, because finding one
    /// would tell what is in it.
    pub fn find<'a>(&'a self, text: &str) -> impl Iterator<Item = &'a Item> {
        let text = lower(text);
        self.items.iter().filter(move |item| {
            text.is_empty()
                || !item.is_secret()
                    && match &item.content {
                        Content::Text(content) => lower(content).contains(text.as_str()),
                        Content::Files(files) => files.iter().any(|file| lower(file).contains(text.as_str())),
                        Content::Image(_) => false,
                    }
        })
    }

    pub fn remove(&mut self, id: u64) {
        self.items.retain(|item| item.id != id);
    }

    /// For "lock everything".
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// For locking Windows.
    pub fn clear_secrets(&mut self) {
        self.items.retain(|item| !item.is_secret());
    }

    fn bytes(&self) -> usize {
        self.items.iter().map(|item| item.content.bytes()).sum()
    }
}
