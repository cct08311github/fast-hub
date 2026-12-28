//! The part that runs as administrator. Its arguments come from a program that anyone may have started, so a name
//! only selects a known program, and a file is only believed after it was copied out of reach and checked there.
use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use fastsetup_core::{copy_small, Place, Product, Refusal, MOST_ARCHIVE_BYTES, MOST_RELEASE_BYTES};
use windows_sys::Win32::{Foundation::ERROR_INVALID_DATA, Storage::FileSystem::FILE_SHARE_READ};

use crate::{keys, win};

pub const INSTALL: &str = "raised-install";
pub const REMOVE: &str = "raised-remove";

/// The exit code when the only trouble is that something may not be done, such as installing an older version. Told
/// to the user, and no error of the program.
pub const REFUSED: u32 = 1;
/// Together with an error code of Windows: files could not be read or written, or the note about the installed
/// version is damaged. Damaged release files are refused with `REFUSED`.
const FAILED: u32 = 0x8007_0000;

/// Whether a run that ended with this code wrote a report. Crashes have other codes.
pub fn has_report(code: u32) -> bool {
    code <= REFUSED || code & 0xFFFF_0000 == FAILED
}

fn exit_code(refusal: &Refusal) -> u32 {
    let code = match refusal {
        Refusal::Files(error) => error.raw_os_error(),
        Refusal::StateDamaged(_) => None,
        _ => return REFUSED,
    };
    FAILED | code.map_or(ERROR_INVALID_DATA, |code| code as u32 & 0xFFFF)
}

/// What the run of the process `writer` did, for the other part to show. Each run has a file of its own, so that
/// whoever holds an earlier one open holds up nothing. None for 0, which stands for a number Windows did not tell.
pub fn report(place: &Place, writer: u32) -> Option<PathBuf> {
    (writer != 0).then(|| place.root().join("_state").join(format!("report-{writer}.txt")))
}

/// Whether a report that was last changed at `changed` can be of a run that was started at `started`. An earlier one
/// can be what another run with the same process number left. The times of files are coarser than the clock, so one
/// second is allowed. A report whose time cannot be told is not taken.
pub fn is_of_this_run(changed: Option<SystemTime>, started: SystemTime) -> bool {
    changed.and_then(|changed| changed.checked_add(Duration::from_secs(1))).is_some_and(|latest| latest >= started)
}

/// Deletes the reports of earlier runs as far as it can, and makes the empty one of this run. Kept open and shared
/// only for reading, so that nobody else can claim it before it is written. None when it cannot be made, which
/// changes nothing about the work.
fn new_report(place: &Place, writer: u32) -> Option<File> {
    let path = report(place, writer)?;
    for entry in fs::read_dir(path.parent()?).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|name| name.starts_with("report") && name.ends_with(".txt")) {
            let _ = fs::remove_file(entry.path());
        }
    }
    OpenOptions::new().write(true).create_new(true).share_mode(FILE_SHARE_READ).open(path).ok()
}

pub fn install(handed: &str, products: &[&str]) -> io::Result<u32> {
    run(products, |place, product| install_one(place, handed, product))
}

pub fn remove(products: &[&str]) -> io::Result<u32> {
    run(products, |place, product| place.remove(product).map(|()| "已移除"))
}

fn install_one(place: &Place, handed: &str, product: Product) -> Result<&'static str, Refusal> {
    win::make_private_folder(&place.incoming())?;
    let from = |end: &str| format!("{handed}\\{product}.{end}");
    copy(&from("fastsig"), &place.incoming_release(), MOST_RELEASE_BYTES)?;
    copy(&from("zip"), &place.incoming_archive(), MOST_ARCHIVE_BYTES)?;
    place.install(product, &keys())?;
    Ok("已安裝")
}

fn copy(from: &str, to: &Path, most: u64) -> io::Result<()> {
    copy_small(win::open_from_user(from)?, &mut File::create_new(to)?, most)
}

fn run(products: &[&str], work: impl Fn(&Place, Product) -> Result<&'static str, Refusal>) -> io::Result<u32> {
    let products: Vec<Product> = products
        .iter()
        .map(|name| Product::from_name(name).ok_or_else(|| io::Error::other("unknown program")))
        .collect::<Result<_, _>>()?;
    win::guard_raised_process()?;
    let place = Place::new(win::programs_folder()?);
    let state = place.root().join("_state");
    fs::create_dir_all(&state)?;
    // Held until the end, so that two runs never work at the same time. In a private folder, because whoever can open
    // the file could hold up every installation.
    let private = place.root().join("_lock");
    if !private.is_dir() {
        win::make_private_folder(&private)?;
    }
    let _lock = OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(private.join("lock"))?;
    // Empty until the end, so that no earlier report stands for a run that is ended by force.
    let report = new_report(&place, std::process::id());
    let mut text = String::new();

    let mut code = 0;
    for product in products {
        let result = place.recover().and_then(|()| work(&place, product));
        code = code.max(result.as_ref().err().map_or(0, exit_code));
        let _ = match result {
            Ok(done) => writeln!(text, "{product}　{done}"),
            Err(refusal) => writeln!(text, "{product}　{refusal}"),
        };
    }
    // What was done stays done, and its code stays, also when it cannot be told.
    if let Some(mut report) = report {
        let _ = report.write_all(text.as_bytes());
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_run_has_its_own_report() {
        let place = Place::new("Fast");
        assert_eq!(report(&place, 12), Some(Path::new("Fast").join("_state").join("report-12.txt")));
        assert_eq!(report(&place, 0), None);
    }

    #[test]
    fn a_report_from_before_the_run_is_not_taken() {
        let started = SystemTime::now();
        let second = Duration::from_secs(1);
        assert!(!is_of_this_run(Some(started - 2 * second), started));
        assert!(is_of_this_run(Some(started), started));
        assert!(is_of_this_run(Some(started + second), started));
        assert!(!is_of_this_run(None, started));
    }

    #[test]
    fn a_held_report_is_in_nobodys_way() {
        // Beside the test program, which lies in the folder of the build.
        let root = std::env::current_exe().unwrap().with_extension(format!("reports-{}", std::process::id()));
        let place = Place::new(&root);
        let state = root.join("_state");
        fs::create_dir_all(&state).unwrap();
        let earlier = [state.join("report.txt"), state.join("report-7.txt")];
        let held: Vec<File> = earlier
            .iter()
            .map(|path| OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(path).unwrap())
            .collect();
        let other = state.join("FastPdf.fastsig");
        fs::write(&other, "kept").unwrap();

        let mut own = new_report(&place, 12).unwrap();
        own.write_all(b"done").unwrap();
        let path = report(&place, 12).unwrap();
        // Others may read it while it is open, but not claim it.
        assert!(OpenOptions::new().read(true).share_mode(0).open(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "done");
        assert!(earlier.iter().all(|path| path.exists()));
        drop(own);

        // One of the same number that is held: no report, and nothing else goes wrong.
        let claimed = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(new_report(&place, 12).is_none());
        drop((claimed, held));

        assert!(new_report(&place, 14).is_some());
        assert!(!path.exists() && earlier.iter().all(|path| !path.exists()));
        assert!(other.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn exit_codes() {
        assert_eq!(exit_code(&Refusal::Signature), REFUSED);
        assert_eq!(exit_code(&Refusal::Files(io::Error::from_raw_os_error(2))), 0x8007_0002);
        assert_eq!(exit_code(&Refusal::Files(io::Error::other("no number"))), 0x8007_000D);
        assert_eq!(exit_code(&Refusal::StateDamaged(Product::FastSetup)), 0x8007_000D);
    }

    #[test]
    fn which_codes_have_a_report() {
        for code in [0, 1, 0x8007_0002, 0x8007_000D] {
            assert!(has_report(code), "{code:#x}");
        }
        for code in [2, 101, 0xC000_0005, 0x8008_0000] {
            assert!(!has_report(code), "{code:#x}");
        }
    }
}
