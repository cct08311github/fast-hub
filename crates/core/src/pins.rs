//! Texts the user keeps. They are the only part of the clipboard that is stored; `fasthub-win` encrypts the bytes
//! made here for the Windows account and writes the file.
use zeroize::Zeroizing;

use crate::{
    clipboard::{Content, Item},
    secret::looks_secret,
};

const MOST_PINS: usize = 100;
const MOST_BYTES: usize = 64 << 10;
const FORMAT: &[u8; 4] = b"FHP1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotPinned {
    Secret,
    NotText,
    TooLarge,
    Full,
}

#[derive(Default, PartialEq, Eq)]
pub struct Pins {
    texts: Vec<Zeroizing<String>>,
    // An older version may have allowed pins the current rules would cover. Never delete them automatically.
    covered: Vec<bool>,
}

impl std::fmt::Debug for Pins {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Pins({})", self.texts.len())
    }
}

impl Pins {
    pub fn add(&mut self, item: &Item) -> Result<(), NotPinned> {
        let Content::Text(text) = &item.content else { return Err(NotPinned::NotText) };
        if item.is_secret() {
            Err(NotPinned::Secret)
        } else if text.len() > MOST_BYTES {
            Err(NotPinned::TooLarge)
        } else if self.texts.contains(text) {
            Ok(())
        } else if self.texts.len() == MOST_PINS {
            Err(NotPinned::Full)
        } else {
            self.texts.push(text.clone());
            self.covered.push(false);
            Ok(())
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.texts.len() {
            self.texts.remove(index);
            self.covered.remove(index);
        }
    }

    pub fn is_covered(&self, index: usize) -> bool {
        self.covered.get(index).copied().unwrap_or(true)
    }

    pub fn texts(&self) -> &[Zeroizing<String>] {
        &self.texts
    }

    /// Each text with its length in front, behind the name of the format.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let length = FORMAT.len() + self.texts.iter().map(|text| 4 + text.len()).sum::<usize>();
        let mut bytes = Zeroizing::new(Vec::with_capacity(length));
        bytes.extend_from_slice(FORMAT);
        for text in &self.texts {
            bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }

    /// None when the bytes are damaged in any way.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut rest = bytes.strip_prefix(FORMAT)?;
        let mut texts = Vec::new();
        while !rest.is_empty() {
            let (length, after) = rest.split_first_chunk::<4>()?;
            let (text, after) = after.split_at_checked(u32::from_le_bytes(*length) as usize)?;
            if text.len() > MOST_BYTES || texts.len() == MOST_PINS {
                return None;
            }
            texts.push(Zeroizing::new(std::str::from_utf8(text).ok()?.to_owned()));
            rest = after;
        }
        let covered = texts.iter().map(|text| looks_secret(text)).collect();
        Some(Self { texts, covered })
    }
}
