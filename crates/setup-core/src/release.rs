//! A release: one signed list of files, and the archive that holds them.
//!
//! ```text
//! fast-release-1
//! <signature: 128 hexadecimal digits>
//! {"product":"FastPdf","version":"1.8.0","archive":{…},"files":[…]}
//! ```
//!
//! The signature (ECDSA P-256 with SHA-256, r and s of 32 bytes each) covers the first line and everything behind
//! the second one. It is checked before anything else is read.
use std::{
    collections::HashSet,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use flate2::read::DeflateDecoder;
use ring::{digest, signature};
use serde::Deserialize;

use crate::Refusal;

const FIRST_LINE: &[u8] = b"fast-release-1\n";
pub const MOST_RELEASE_BYTES: u64 = 1 << 20;
pub const MOST_ARCHIVE_BYTES: u64 = 1 << 30;
const MOST_FILES: usize = 5_000;
const MOST_BYTES_UNPACKED: u64 = 4 << 30;

/// A public key: 4, then x and y of 32 bytes each.
pub type Key = [u8; 65];

/// The programs FastSetup knows. A name from outside only ever selects one of them and never becomes a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub enum Product {
    FastSetup,
    FastHub,
    FastPdf,
    FastEdit,
    FastFiles,
    FastRemote,
    FastNotes,
    FastVault,
}

impl Product {
    pub const ALL: [Self; 8] = [
        Self::FastSetup,
        Self::FastHub,
        Self::FastPdf,
        Self::FastEdit,
        Self::FastFiles,
        Self::FastRemote,
        Self::FastNotes,
        Self::FastVault,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::FastSetup => "FastSetup",
            Self::FastHub => "FastHub",
            Self::FastPdf => "FastPdf",
            Self::FastEdit => "FastEdit",
            Self::FastFiles => "FastFiles",
            Self::FastRemote => "FastRemote",
            Self::FastNotes => "FastNotes",
            Self::FastVault => "FastVault",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|product| product.name() == name)
    }
}

impl TryFrom<String> for Product {
    type Error = &'static str;
    fn try_from(name: String) -> Result<Self, Self::Error> {
        Self::from_name(&name).ok_or("not a known program")
    }
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Three whole numbers, compared as numbers: 1.10.0 is newer than 1.9.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct Version(u32, u32, u32);

impl TryFrom<String> for Version {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        let number = |part: &str| {
            let is_plain = (1..=6).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
            let is_padded = part.len() > 1 && part.starts_with('0');
            part.parse().ok().filter(|_| is_plain && !is_padded)
        };
        let parts: Option<Vec<u32>> = text.split('.').map(number).collect();
        match parts.as_deref() {
            Some(&[a, b, c]) => Ok(Self(a, b, c)),
            _ => Err("a version is three whole numbers"),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The signed list. What this version does not know is refused, because it may be a rule that has to be kept.
#[derive(Debug)]
pub struct Release {
    pub product: Product,
    pub version: Version,
    list: List,
    /// As it was read, to be kept.
    pub(crate) bytes: Vec<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    product: Product,
    version: Version,
    archive: Archive,
    files: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    size: u64,
    sha256: Fingerprint,
}

/// A file, and where its packed bytes (deflate) lie in the archive. So the archive is an ordinary ZIP file that can
/// be opened by hand, but FastSetup never has to understand that format.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    size: u64,
    sha256: Fingerprint,
    offset: u64,
    packed: u64,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
struct Fingerprint(Vec<u8>);

impl TryFrom<String> for Fingerprint {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        from_hex(text.as_bytes()).filter(|bytes| bytes.len() == 32).map(Self).ok_or("not a SHA-256 fingerprint")
    }
}

impl Release {
    /// Reads a list that anyone may have made: the signature first, then the rest.
    pub fn read(bytes: Vec<u8>, keys: &[Key]) -> Result<Self, Refusal> {
        let (signature, list) = split(&bytes).ok_or(Refusal::Signature)?;
        let signed = [FIRST_LINE, list].concat();
        let is_from = |key: &Key| {
            signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, key)
                .verify(&signed, &signature)
                .is_ok()
        };
        if !keys.iter().any(is_from) {
            return Err(Refusal::Signature);
        }
        let release = Self::read_own(bytes)?;
        // Only new releases must have the program. A previous incomplete list must still allow a repair.
        if release.list.program().is_none() {
            return Err(Refusal::Unreadable);
        }
        Ok(release)
    }

    /// Reads a list from the folder that only administrators can write. The signature was checked when it was put
    /// there, and it must stay readable after the keys have changed.
    pub(crate) fn read_own(bytes: Vec<u8>) -> Result<Self, Refusal> {
        let (_, list) = split(&bytes).ok_or(Refusal::Unreadable)?;
        let list: List = serde_json::from_slice(list).map_err(|_| Refusal::Unreadable)?;
        if !list.is_sound() {
            return Err(Refusal::Unreadable);
        }
        Ok(Self { product: list.product, version: list.version, list, bytes })
    }

    /// The signed list as it was read, so that what was shown is what is handed over.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether the folder of the program holds what is listed: every file with its size, and the program file also
    /// with its fingerprint. The others are not read, which would take long.
    pub(crate) fn is_in(&self, folder: &Path) -> io::Result<bool> {
        let Some(program) = self.list.program() else { return Ok(false) };
        let is_absent =
            |error: &io::Error| matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory);
        for entry in &self.list.files {
            // A link is not what was installed, so it is not followed. Only whether the last part of the path is a link
            // is seen: the folders above can be changed by administrators only, and the result only serves to show.
            match fs::symlink_metadata(entry.place(folder)) {
                Ok(about) if about.is_file() && about.len() == entry.size => {}
                Err(error) if !is_absent(&error) => return Err(error),
                _ => return Ok(false),
            }
        }
        match File::open(program.place(folder)) {
            Ok(file) => {
                let read = copy(&mut file.take(program.size + 1), &mut io::sink())?;
                Ok(read == (program.size, program.sha256.0.clone()))
            }
            Err(error) if is_absent(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Whether both list the same. The signatures may differ, because every signing gives another one.
    pub(crate) fn is_same_list(&self, other: &Self) -> bool {
        let list = |release: &Self| split(&release.bytes).map(|(_, list)| list.to_vec());
        list(self) == list(other)
    }

    /// Unpacks into a new folder. Every byte is compared with the signed fingerprints and is on the disk afterwards.
    pub fn unpack(&self, archive: &mut File, to: &Path) -> Result<(), Refusal> {
        self.check_archive(archive)?;
        for entry in &self.list.files {
            let path = entry.place(to);
            fs::create_dir_all(path.parent().unwrap_or(to))?;
            archive.seek(SeekFrom::Start(entry.offset))?;
            let mut unpacked = DeflateDecoder::new(Read::by_ref(archive).take(entry.packed));
            let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
            // One byte more than announced is read, to notice when there is more.
            let copied = copy(&mut Read::by_ref(&mut unpacked).take(entry.size + 1), &mut file)?;
            if copied != (entry.size, entry.sha256.0.clone()) || unpacked.total_in() != entry.packed {
                return Err(Refusal::Content);
            }
            file.sync_all()?;
        }
        Ok(())
    }

    fn check_archive(&self, archive: &mut File) -> Result<(), Refusal> {
        archive.seek(SeekFrom::Start(0))?;
        let limit = self.list.archive.size + 1;
        let copied = copy(&mut Read::by_ref(archive).take(limit), &mut std::io::sink())?;
        if copied == (self.list.archive.size, self.list.archive.sha256.0.clone()) {
            Ok(())
        } else {
            Err(Refusal::Content)
        }
    }
}

impl Entry {
    /// Where the file lies in the folder of the program.
    fn place(&self, folder: &Path) -> PathBuf {
        self.path.split('/').fold(folder.to_owned(), |path, part| path.join(part))
    }
}

impl List {
    fn program(&self) -> Option<&Entry> {
        let name = format!("{}.exe", self.product);
        self.files.iter().find(|entry| entry.path == name)
    }

    /// Rules that hold even for signed lists, so that a mistake while releasing does no harm.
    fn is_sound(&self) -> bool {
        let mut names = HashSet::new();
        let total = self.files.iter().try_fold(0u64, |sum, entry| sum.checked_add(entry.size));
        // One behind the other, so no byte of the archive belongs to two files.
        let end = self
            .files
            .iter()
            .try_fold(0u64, |end, entry| entry.offset.checked_add(entry.packed).filter(|_| entry.offset >= end));
        // FastSetup replaces its single file while it is running, see `place`.
        let is_single = self.files.len() == 1 && self.files[0].path == "FastSetup.exe";
        (1..=MOST_FILES).contains(&self.files.len())
            && self.archive.size <= MOST_ARCHIVE_BYTES
            && total.is_some_and(|total| total <= MOST_BYTES_UNPACKED)
            && end.is_some_and(|end| end <= self.archive.size)
            && self.files.iter().all(|entry| is_path(&entry.path))
            // Windows does not tell upper from lower case.
            && self.files.iter().all(|entry| names.insert(entry.path.to_ascii_lowercase()))
            && (self.product != Product::FastSetup || is_single)
    }
}

#[test]
fn only_the_program_of_this_product_at_the_top_level_counts() {
    for product in Product::ALL {
        let name = format!("{product}.exe");
        let entry = Entry { path: name.clone(), size: 1, offset: 0, packed: 1, sha256: Fingerprint(vec![0; 32]) };
        let mut list = List {
            product,
            version: Version(1, 0, 0),
            archive: Archive { size: 1, sha256: Fingerprint(vec![0; 32]) },
            files: vec![entry],
        };
        assert!(list.is_sound() && list.program().is_some());
        for path in [format!("bin/{name}"), name.to_ascii_lowercase(), "Other.exe".to_owned()] {
            list.files[0].path = path;
            assert!(list.program().is_none());
            // The existing note is still readable, except for FastSetup's stricter single-file rule.
            assert_eq!(list.is_sound(), product != Product::FastSetup);
        }
    }
}

/// `parts/of/a.path` of plain characters. No part begins or ends with a dot, and none is a device of Windows.
fn is_path(path: &str) -> bool {
    const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    path.len() <= 200
        && path.split('/').all(|part| {
            let name = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            let is_numbered = name.len() == 4 && (name.starts_with("COM") || name.starts_with("LPT"));
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !DEVICES.contains(&name.as_str())
                && !is_numbered
        })
}

/// The signature and what stands behind it.
fn split(bytes: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let (signature, rest) = bytes.strip_prefix(FIRST_LINE)?.split_at_checked(128)?;
    Some((from_hex(signature)?, rest.strip_prefix(b"\n")?))
}

/// Lower-case hexadecimal digits only, so there is one way to write each value.
fn from_hex(text: &[u8]) -> Option<Vec<u8>> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let (pairs, []) = text.as_chunks::<2>() else { return None };
    pairs.iter().map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?)).collect()
}

/// How many bytes were copied, and their SHA-256 fingerprint.
fn copy(from: &mut dyn Read, to: &mut dyn Write) -> std::io::Result<(u64, Vec<u8>)> {
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut count = 0;
    let mut part = vec![0; 1 << 16];
    loop {
        let length = from.read(&mut part)?;
        if length == 0 {
            return Ok((count, hash.finish().as_ref().to_vec()));
        }
        hash.update(&part[..length]);
        to.write_all(&part[..length])?;
        count += length as u64;
    }
}
