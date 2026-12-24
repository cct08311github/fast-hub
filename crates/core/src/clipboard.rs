//! What is remembered of the clipboard, and for how long. Only in memory; what is dropped is overwritten first.
use std::collections::VecDeque;

use zeroize::Zeroizing;

use crate::{image::Image, secret::looks_secret, text::shown, Millis};

const MOST_ITEMS: usize = 200;
const MOST_BYTES: usize = 256 << 20;
const KEEP: Millis = 8 * 60 * 60 * 1000;
const KEEP_SECRET: Millis = 30 * 1000;

pub const MOST_TEXT_BYTES: usize = 4 << 20;
pub const MOST_IMAGE_BYTES: usize = 64 << 20;
pub const MOST_FILES: usize = 10_000;

/// Programs whose copies are never remembered, besides those the user adds. Passwords and what comes from another
/// computer. The program is that of the window that owns the clipboard: it may be unknown, and it can be feigned.
const NEVER_FROM: [&str; 6] =
    ["fastvault.exe", "fastremote.exe", "mstsc.exe", "msrdc.exe", "keepass.exe", "keepassxc.exe"];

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(Zeroizing<String>),
    Files(Vec<String>),
    Image(Image),
}

impl Content {
    /// Reads `CF_UNICODETEXT`. The memory may be larger than the text, and its end is not believed to be marked.
    pub fn from_text(memory: &[u8]) -> Self {
        let units: Zeroizing<Vec<u16>> = Zeroizing::new(units(memory).take_while(|unit| *unit != 0).collect());
        Self::Text(Zeroizing::new(String::from_utf16_lossy(&units)))
    }

    /// Reads `CF_HDROP`: 20 bytes in front, then names that each end with zero, then one more zero.
    pub fn from_drop(memory: &[u8]) -> Option<Self> {
        let start = u32::from_le_bytes(memory.get(..4)?.try_into().ok()?) as usize;
        let is_wide = memory.get(16..20)? != [0; 4];
        let mut rest = units(memory.get(start..)?).take(2 * MOST_TEXT_BYTES).peekable();
        let mut files = Vec::new();
        while is_wide && files.len() <= MOST_FILES && rest.peek().is_some_and(|unit| *unit != 0) {
            let name: Vec<u16> = rest.by_ref().take_while(|unit| *unit != 0).collect();
            files.push(String::from_utf16(&name).ok()?);
        }
        Some(Self::Files(files))
    }

    /// The bytes to put on the clipboard as `CF_UNICODETEXT`, `CF_HDROP` or `CF_DIB`.
    pub fn to_memory(&self) -> Zeroizing<Vec<u8>> {
        let wide = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        match self {
            Self::Text(text) => Zeroizing::new(wide(text)),
            Self::Files(files) => {
                let mut memory = Zeroizing::new(vec![0; 20]);
                memory[0] = 20;
                memory[16] = 1;
                files.iter().for_each(|file| memory.extend(wide(file)));
                memory.extend([0, 0]);
                memory
            }
            Self::Image(image) => image.to_dib(),
        }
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

fn units(memory: &[u8]) -> impl Iterator<Item = u16> + '_ {
    memory.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair))
}

#[derive(Debug)]
pub struct Item {
    pub id: u64,
    pub content: Content,
    pub program: Option<String>,
    /// Looks like a password: shown covered, kept for 30 seconds, never pinned.
    pub is_secret: bool,
    copied_at: Millis,
}

impl Item {
    pub fn expires_at(&self) -> Millis {
        self.copied_at + if self.is_secret { KEEP_SECRET } else { KEEP }
    }

    /// What the list shows. A covered entry does not even tell its length.
    pub fn preview(&self) -> String {
        match &self.content {
            _ if self.is_secret => "••••••••".into(),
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
#[derive(Debug, Default)]
pub struct History {
    items: VecDeque<Item>,
    last_id: u64,
}

impl History {
    /// Remembers a copy and returns its id. The same content again moves to the top and starts anew.
    pub fn add(&mut self, content: Content, program: Option<String>, now: Millis) -> Result<u64, Skipped> {
        content.check()?;
        self.expire(now);
        self.items.retain(|item| item.content != content);
        self.last_id += 1;
        let is_secret = matches!(&content, Content::Text(text) if looks_secret(text));
        self.items.push_front(Item { id: self.last_id, content, program, is_secret, copied_at: now });
        while self.items.len() > MOST_ITEMS || self.bytes() > MOST_BYTES {
            self.items.pop_back();
        }
        Ok(self.last_id)
    }

    pub fn expire(&mut self, now: Millis) {
        self.items.retain(|item| now < item.expires_at());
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
        let text = text.to_lowercase();
        self.items.iter().filter(move |item| {
            text.is_empty()
                || !item.is_secret
                    && match &item.content {
                        Content::Text(content) => Zeroizing::new(content.to_lowercase()).contains(&text),
                        Content::Files(files) => files.iter().any(|file| file.to_lowercase().contains(&text)),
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
        self.items.retain(|item| !item.is_secret);
    }

    fn bytes(&self) -> usize {
        self.items.iter().map(|item| item.content.bytes()).sum()
    }
}
