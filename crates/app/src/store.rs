//! Reading the settings, and replacing a file of the user. Only files, so it is tried without Windows.
#![forbid(unsafe_code)]
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use fasthub_core::settings::Settings;

/// Far more than the settings ever take.
const MOST_BYTES: u64 = 1 << 20;

pub struct Loaded {
    pub settings: Settings,
    /// A clean profile with neither previous settings nor pins. A show request alone must leave it empty.
    pub first_use: bool,
    /// Previous settings could not be read.
    pub are_lost: bool,
    /// Writing them down destroys nothing that is still needed.
    pub may_be_saved: bool,
    /// What went wrong, for the log.
    pub problems: Vec<io::Error>,
}

/// Reads `settings.json`. A damaged file is kept under another name with `set_aside`, and new settings that record
/// nothing are written in its place with `write`.
pub fn read_settings(
    folder: &Path,
    set_aside: impl Fn(&Path) -> io::Result<()>,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> Loaded {
    let file = folder.join("settings.json");
    let off = || Settings { records: false, start_menu: false, ..Settings::default() };
    let mut problems = Vec::new();
    let mut first_use = false;
    let (are_lost, may_be_saved) = match read_at_most(&file, MOST_BYTES) {
        Ok(bytes) => {
            let text = bytes.as_deref().and_then(|bytes| std::str::from_utf8(bytes).ok());
            if let Some(settings) = text.and_then(Settings::from_text) {
                return Loaded { settings, first_use: false, are_lost: false, may_be_saved: true, problems };
            }
            problems.push(io::ErrorKind::InvalidData.into());
            match set_aside(&file) {
                Ok(()) => {
                    // Whether the user had switched off the entry in the start menu is not known either, so none is made.
                    problems.extend(write(&file, off().to_text().as_bytes()).err());
                    (true, true)
                }
                Err(error) => {
                    problems.push(error);
                    (true, false)
                }
            }
        }
        // Gone although there were some: what they said is not known.
        Err(error) if error.kind() == io::ErrorKind::NotFound => match has_saved_data(folder) {
            Ok(previous) => {
                first_use = !previous;
                (previous, true)
            }
            Err(error) => {
                problems.push(error);
                (true, false)
            }
        },
        // It may be whole, and only in use by another program.
        Err(error) => {
            problems.push(error);
            (true, false)
        }
    };
    let settings = if are_lost { off() } else { Settings::default() };
    Loaded { settings, first_use, are_lost, may_be_saved, problems }
}

/// None when the file is larger.
fn read_at_most(path: &Path, most: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= most).then_some(bytes))
}

/// Local mutexes cover one session. This handle protects a shared profile across sessions until the process exits.
#[cfg(windows)]
pub fn lock_profile(folder: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    fs::create_dir_all(folder)?;
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(folder.join("profile.lock"))
}

/// No personal data, just enough to distinguish a missing settings file from a clean first use.
pub fn mark_settings(folder: &Path) -> io::Result<()> {
    let marker = folder.join("settings.used");
    match File::create_new(&marker) {
        Ok(file) => file.sync_all(),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && marker.is_file() => Ok(()),
        Err(error) => Err(error),
    }
}

/// Before the first pin, make a normal restart distinguishable from a lost settings file.
/// Never overwrite a file which appeared since startup. A partial initial save will be treated as damaged.
pub fn save_first_settings(folder: &Path, settings: &Settings) -> io::Result<()> {
    mark_settings(folder)?;
    let mut file = File::create_new(folder.join("settings.json"))?;
    file.write_all(settings.to_text().as_bytes())?;
    file.sync_all()
}

fn has_saved_data(folder: &Path) -> io::Result<bool> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
        if matches!(name.as_str(), "pins.dat" | "pins.new" | "settings.new" | "settings.used" | "settings.json")
            || name.starts_with("settings.new-")
            || name.starts_with("pins.new-")
            || name.starts_with("settings.damaged-")
            || name.starts_with("pins.damaged-")
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Writes a file in a folder of the user. The old one stays as it was unless the new one is there whole, and no other
/// file is touched.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let (new, mut file) = create_beside(folder)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let done = written.and_then(|()| fs::rename(&new, path));
    if done.is_err() {
        // What could not be done is what is told.
        _ = fs::remove_file(&new);
    }
    done
}

/// A new file under a name that nothing has yet.
fn create_beside(folder: &Path) -> io::Result<(PathBuf, File)> {
    let mut number = 0u32;
    loop {
        let path = folder.join(format!("fasthub-{}-{number}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            file => return Ok((path, file?)),
        }
    }
}
