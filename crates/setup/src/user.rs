//! The part with the rights of the user: finds releases, hands them over and reports the result. What it finds out
//! is only for showing; the raised part checks everything again. Nothing is printed here, but what goes wrong is noted.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};

use fastsetup_core::{Kind, Look, Place, Product, Refusal, MOST_ARCHIVE_BYTES};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ};

use crate::{keys, raised, tidy, win};

/// Said when the user was raised through UAC: an administrator would make the copies in a folder that the user
/// controls.
pub const RAISED_BY_UAC: &str = "請不要用系統管理員身分執行；需要權限時 FastSetup 會自己詢問。";
const CANCELLED: &str = "已取消，沒有變更任何東西。";
/// How much is copied before `stop` is looked at again.
const PART: usize = 1 << 20;
/// Handed folders that were changed longer ago are left over from a run that was cut off.
const LEFT_OVER: Duration = Duration::from_secs(24 * 60 * 60);
/// The most that the file with the remembered folder may have.
const MOST_SETTING_BYTES: u64 = 32 * 1024;

/// An error that is in the log, with the place of the `?` that it came through.
pub struct Noted(pub io::Error);

pub type Result<T> = std::result::Result<T, Noted>;

impl From<io::Error> for Noted {
    #[track_caller]
    fn from(error: io::Error) -> Self {
        note_error(&error);
        Self(error)
    }
}

#[track_caller]
pub fn note_error(error: &io::Error) {
    // What FastSetup says in its own words, such as that nobody agreed to raise it, is no error of the program.
    if error.kind() != io::ErrorKind::Other {
        fast_log::error("Setup", error);
    }
}

/// For a refusal that is only shown and goes no further: notes it when it is an error of files or of the state.
#[track_caller]
fn note(refusal: &Refusal) {
    match refusal {
        Refusal::Files(error) => note_error(error),
        Refusal::StateDamaged(_) => fast_log::error("Setup", "StateDamaged"),
        Refusal::Signature
        | Refusal::Unreadable
        | Refusal::OtherProduct
        | Refusal::Content
        | Refusal::Older { .. }
        | Refusal::SameVersionDiffers
        | Refusal::InUse(_)
        | Refusal::NotInstalled(_)
        | Refusal::IsFastSetup => {}
    }
}

/// What the folder offers, next to what is installed.
pub fn look(folder: Option<&Path>) -> Result<Look> {
    let place = Place::new(win::programs_folder()?);
    Ok(fastsetup_core::look(&place, folder, &keys()))
}

/// For the command line, where a folder that cannot be listed is an error.
pub fn look_into(folder: &Path) -> Result<Look> {
    let mut look = look(Some(folder))?;
    match look.trouble.take() {
        Some(error) => Err(error.into()),
        None => Ok(look),
    }
}

/// Notes what a look could not do: the folder, releases that cannot be used, and with `has_offers` also what is
/// wrong with what is offered or installed.
pub fn note_troubles(look: &Look, has_offers: bool) {
    if let Some(error) = &look.trouble {
        note_error(error);
    }
    look.unusable.iter().for_each(|(_, refusal)| note(refusal));
    if has_offers {
        for offer in &look.offers {
            if let Kind::Refused(refusal) = &offer.kind {
                note(refusal);
            }
        }
    }
}

/// How far an installation is.
pub enum Progress {
    /// The files of the `.1`th program of `.2` are being copied.
    Copying(Product, usize, usize),
    /// From now on nothing can be stopped.
    Raising,
}

/// How a run of the raised part ended, and what is to be shown about it.
pub struct Ended {
    pub code: u32,
    /// Whether the text is the report of the raised part, and not that there is none.
    pub is_reported: bool,
    pub text: String,
}

impl Ended {
    /// Everything that was asked for was done, and the raised part said so.
    pub fn is_done(&self) -> bool {
        self.code == 0 && self.is_reported
    }
}

/// Raised, network drives may be missing and the user may be another one. So the files are copied here first. Setting
/// `stop` cancels, as long as nothing was raised: whoever finds it unset when setting it has cancelled in time.
pub fn install(
    look: &Look,
    products: &[Product],
    owner: isize,
    tell: &dyn Fn(Progress),
    stop: &AtomicBool,
) -> Result<Ended> {
    // Refused also when Windows does not tell.
    if !matches!(win::is_raised_by_uac(), Ok(false)) {
        return Err(io::Error::other(RAISED_BY_UAC).into());
    }
    let folder = win::user_folder()?.join("Fast");
    fs::create_dir_all(&folder)?;
    clear_left_over(&folder, SystemTime::now());
    let handed = folder.join(format!("Setup-{}", std::process::id()));
    // One that an earlier installation of this run could not delete.
    match fs::remove_dir_all(&handed) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => note_error(&error),
        _ => {}
    }
    // Made new, so that nothing that was there before is written into.
    fs::create_dir(&handed)?;
    let result = hand_over(look, products, &handed, owner, tell, stop);
    if let Err(error) = fs::remove_dir_all(&handed) {
        note_error(&error);
    }
    result
}

/// Deletes the handed folders that earlier runs left, as far as it can. Only real folders of exactly that name
/// directly in `folder`, which must itself be no link, so that nothing elsewhere is reached.
fn clear_left_over(folder: &Path, now: SystemTime) {
    if !is_real_folder(folder) {
        return;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let digits = name.to_str().and_then(|name| name.strip_prefix("Setup-"));
        let is_handed = digits.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        let path = entry.path();
        if !is_handed || !is_real_folder(&path) {
            continue;
        }
        let changed = entry.metadata().and_then(|about| about.modified()).ok();
        let age = changed.and_then(|changed| now.duration_since(changed).ok());
        if age.is_some_and(|age| age > LEFT_OVER) {
            // Does not follow links that lie inside.
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// A folder that is neither a link nor redirected in another way.
fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|about| about.is_dir() && about.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}

fn hand_over(
    look: &Look,
    products: &[Product],
    handed: &Path,
    owner: isize,
    tell: &dyn Fn(Progress),
    stop: &AtomicBool,
) -> Result<Ended> {
    // Without junctions, which the raised part refuses.
    let handed = win::real_path(handed)?;
    for (at, product) in products.iter().enumerate() {
        let offer = look.offers.iter().find(|offer| offer.product == *product);
        let found = offer
            .and_then(|offer| offer.release.as_ref())
            .ok_or_else(|| io::Error::other(format!("資料夾裡沒有可用的 {product}。")))?;
        tell(Progress::Copying(*product, at + 1, products.len()));
        // What was shown is what is handed over: the signed list is not read again.
        File::create_new(handed.join(format!("{product}.fastsig")))?.write_all(found.release.bytes())?;
        // The raised part checks the archive against the signed list.
        let from = File::open(&found.archive)?;
        let mut to = File::create_new(handed.join(format!("{product}.zip")))?;
        copy_until(from, &mut to, MOST_ARCHIVE_BYTES, stop)?;
    }
    let handed = handed.to_str().ok_or_else(|| io::Error::other("使用者資料夾的名稱無法使用。"))?;
    // Set here, so that a later wish to stop finds it set and knows that it is too late.
    if stop.swap(true, Ordering::SeqCst) {
        return Err(io::Error::other(CANCELLED).into());
    }
    tell(Progress::Raising);
    raise(&format!("{} \"{handed}\"", raised::INSTALL), products, owner)
}

/// Copies a file in parts, fails when it is longer than allowed, and stops between parts when asked to.
fn copy_until(mut from: impl Read, to: &mut impl Write, most: u64, stop: &AtomicBool) -> io::Result<()> {
    let mut part = vec![0; PART];
    let mut total = 0u64;
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err(io::Error::other(CANCELLED));
        }
        let length = match from.read(&mut part) {
            Ok(0) => return Ok(()),
            Ok(length) => length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        total += length as u64;
        if total > most {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        to.write_all(&part[..length])?;
    }
}

pub fn remove(products: &[Product], owner: isize) -> Result<Ended> {
    // An error means that nothing is known to have run, as when nobody agreed to raise it: then nothing is touched.
    let ended = raise(raised::REMOVE, products, owner)?;
    // Whatever the raised part says, because the program may be gone after a failure too; also when it was never there,
    // which does no harm. What belongs to the user is cleared here, and never with more rights than theirs: not raised
    // through UAC.
    if products.contains(&Product::FastHub) && matches!(win::is_raised_by_uac(), Ok(false)) {
        match win::programs_folder() {
            Ok(folder) => clear_after_hub(&Place::new(folder)),
            // Noted only: it changes nothing about the removal.
            Err(error) => note_error(&error),
        }
    }
    Ok(ended)
}

/// Only when the program is really gone, whatever the report says.
fn clear_after_hub(place: &Place) {
    let program = place.program(Product::FastHub).join("FastHub.exe");
    if fs::symlink_metadata(program).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        tidy::after_removal(place);
    }
}

/// Starts the raised part and takes what it reports.
fn raise(order: &str, products: &[Product], owner: isize) -> Result<Ended> {
    let place = Place::new(win::programs_folder()?);
    // The installed FastSetup does the work, because nobody but an administrator can have changed it. While it is
    // replaced it can be missing, and then the one before is there.
    let installed = place.program(Product::FastSetup);
    let installed =
        ["FastSetup.exe", "FastSetup.old.exe"].into_iter().map(|name| installed.join(name)).find(|path| path.is_file());
    // This program can lie where the user can write. Held so that others may only read it until it has been started,
    // which narrows the time in which it can be exchanged; a file that was exchanged before is not noticed. The
    // installed one is not held, because an update of itself has to rename it.
    let (program, _held) = match installed {
        Some(program) => (program, None),
        None => {
            let program = std::env::current_exe()?;
            let held = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&program)?;
            (program, Some(held))
        }
    };
    let names: Vec<&str> = products.iter().map(|product| product.name()).collect();
    let started = SystemTime::now();
    let (code, writer) = win::run_raised(&program, &format!("{order} {}", names.join(" ")), owner)?;
    if code > raised::REFUSED {
        fast_log::error("Raised", code as i32);
    }
    // None inside: the file is from before this run, so this run has no report.
    let read = raised::report(&place, writer).map(|path| -> io::Result<Option<String>> {
        let changed = fs::metadata(&path)?.modified().ok();
        raised::is_of_this_run(changed, started).then(|| fs::read_to_string(&path)).transpose()
    });
    let text = read.as_ref().and_then(|read| read.as_ref().ok()?.as_deref());
    let report = text.filter(|text| raised::has_report(code) && !text.is_empty());
    let is_reported = report.is_some();
    let text = match report {
        Some(report) => report.to_owned(),
        None => {
            // Only a code that promises a report makes its absence an error.
            if raised::has_report(code) {
                match read {
                    Some(Err(error)) => note_error(&error),
                    _ => fast_log::error("Setup", "NoReport"),
                }
            }
            format!("FastSetup 沒有回報結果（代碼 0x{code:08X}）。請確認目前的版本，再試一次。\n")
        }
    };
    Ok(Ended { code, is_reported, text })
}

/// `%LOCALAPPDATA%\FastSetup`, where the log and the remembered folder are.
pub fn own_folder() -> Option<PathBuf> {
    Some(win::user_folder().ok()?.join("FastSetup"))
}

/// The folder with the releases that the user chose before. None when there is none, or what is written down is not
/// an absolute path. An error, which is noted, when it cannot be read: then there may well be one.
pub fn remembered(own: &Path) -> io::Result<Option<PathBuf>> {
    let mut bytes = Vec::new();
    let read =
        File::open(own.join("folder.txt")).and_then(|file| file.take(MOST_SETTING_BYTES + 1).read_to_end(&mut bytes));
    if let Err(error) = read {
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        note_error(&error);
        return Err(error);
    }
    if bytes.len() as u64 > MOST_SETTING_BYTES {
        return Ok(None);
    }
    let Ok(text) = String::from_utf8(bytes) else { return Ok(None) };
    let path = PathBuf::from(text.trim_end_matches(['\r', '\n']));
    Ok(path.is_absolute().then_some(path))
}

/// Written as a new file and then renamed, so that a cut leaves the old or the new one.
pub fn remember(own: &Path, folder: &Path) -> Result<()> {
    let text = folder.to_str().ok_or_else(|| io::Error::other("the name of the folder is not text"))?;
    fs::create_dir_all(own)?;
    let new = own.join("folder.new");
    let mut file = File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&new, own.join("folder.txt"))?;
    Ok(())
}

/// Where to look when the user never chose: beside this program, unless it is the installed one, else in Downloads.
pub fn first_folder() -> Option<PathBuf> {
    let programs = win::programs_folder().ok()?;
    let beside = std::env::current_exe().ok().and_then(|file| Some(file.parent()?.to_owned()));
    beside.filter(|folder| !win::is_in(folder, &programs)).or_else(|| win::downloads_folder().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder beside the test program, which lies in the folder of the build.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::current_exe().unwrap().with_extension(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn only_left_over_handed_folders_are_cleared() {
        let folder = scratch("left-over");
        let cleared = ["Setup-1", "Setup-4294967295"];
        let kept = ["Setup-", "Setup-1a", "Setup-1.old", "setup-2", "Other"];
        for name in cleared.iter().chain(&kept) {
            fs::create_dir_all(folder.join(name).join("inside")).unwrap();
        }
        fs::write(folder.join("Setup-3"), "a file").unwrap();
        // Not old yet.
        clear_left_over(&folder, SystemTime::now());
        assert!(cleared.iter().all(|name| folder.join(name).exists()));
        clear_left_over(&folder, SystemTime::now() + 2 * LEFT_OVER);
        assert!(cleared.iter().all(|name| !folder.join(name).exists()));
        assert!(kept.iter().all(|name| folder.join(name).join("inside").exists()));
        assert!(folder.join("Setup-3").is_file());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_junction_is_not_cleared() {
        let folder = scratch("junction");
        let target = scratch("junction-target");
        fs::write(target.join("kept"), "kept").unwrap();
        let junction = folder.join("Setup-5");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&junction).arg(&target).output();
        assert!(made.unwrap().status.success());
        clear_left_over(&folder, SystemTime::now() + 2 * LEFT_OVER);
        assert!(fs::symlink_metadata(&junction).is_ok(), "the junction is still there");
        assert_eq!(fs::read_to_string(target.join("kept")).unwrap(), "kept");
        // The junction alone first, so that nothing is reached through it.
        fs::remove_dir(&junction).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        fs::remove_dir_all(&target).unwrap();
    }

    #[test]
    fn copying_stops_and_has_a_limit() {
        let data = vec![7u8; PART + 5];
        let stop = AtomicBool::new(false);
        let mut to = Vec::new();
        copy_until(&data[..], &mut to, data.len() as u64, &stop).unwrap();
        assert_eq!(to, data);
        let too_long = copy_until(&data[..], &mut Vec::new(), PART as u64, &stop).unwrap_err();
        assert_eq!(too_long.kind(), io::ErrorKind::FileTooLarge);
        stop.store(true, Ordering::SeqCst);
        let mut to = Vec::new();
        assert_eq!(copy_until(&data[..], &mut to, u64::MAX, &stop).unwrap_err().to_string(), CANCELLED);
        assert!(to.is_empty());
    }

    #[test]
    fn only_an_absolute_folder_is_remembered() {
        let own = scratch("setting");
        assert_eq!(remembered(&own).unwrap(), None);
        assert!(remember(&own, Path::new(r"C:\a b\發佈")).is_ok());
        assert_eq!(remembered(&own).unwrap(), Some(PathBuf::from(r"C:\a b\發佈")));
        assert!(remember(&own, Path::new(r"D:\other")).is_ok());
        assert_eq!(remembered(&own).unwrap(), Some(PathBuf::from(r"D:\other")));
        let long = [b"C:\\".as_slice(), &vec![b'a'; MOST_SETTING_BYTES as usize]].concat();
        for bad in [b"relative".as_slice(), b"C:", b"", b"\xff", &long] {
            fs::write(own.join("folder.txt"), bad).unwrap();
            assert_eq!(remembered(&own).unwrap(), None);
        }
        // A folder in its place cannot be read, which is not the same as none.
        fs::remove_file(own.join("folder.txt")).unwrap();
        fs::create_dir(own.join("folder.txt")).unwrap();
        assert!(remembered(&own).is_err());
        fs::remove_dir_all(&own).unwrap();
    }
}
