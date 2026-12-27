//! The part that runs as administrator. Its arguments come from a program that anyone may have started, so a name
//! only selects a known program, and a file is only believed after it was copied out of reach and checked there.
use std::{
    fmt::Write,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use fastsetup_core::{copy_small, Place, Product, Refusal, MOST_ARCHIVE_BYTES, MOST_RELEASE_BYTES};
use windows_sys::Win32::Foundation::ERROR_INVALID_DATA;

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

/// What the last run did, for the other part to show.
pub fn report(place: &Place) -> PathBuf {
    place.root().join("_state").join("report.txt")
}

/// The content of the report, if the process `writer` wrote it. Its first line is the number of that process, so
/// that what another run left behind is not taken for the result of this one.
pub fn report_of(text: &str, writer: u32) -> Option<&str> {
    let (first, content) = text.split_once('\n')?;
    (first == writer.to_string() && !content.is_empty()).then_some(content)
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
    // When this run is ended by force, no earlier report may stand for it.
    let mut text = format!("{}\n", std::process::id());
    fs::write(report(&place), &text)?;

    let mut code = 0;
    for product in products {
        let result = place.recover().and_then(|()| work(&place, product));
        code = code.max(result.as_ref().err().map_or(0, exit_code));
        let _ = match result {
            Ok(done) => writeln!(text, "{product}　{done}"),
            Err(refusal) => writeln!(text, "{product}　{refusal}"),
        };
    }
    fs::write(report(&place), text)?;
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_report_of_this_run() {
        assert_eq!(report_of("12\nFastPdf　已安裝\n", 12), Some("FastPdf　已安裝\n"));
        assert_eq!(report_of("13\nFastPdf　已安裝\n", 12), None);
        // One number that begins another.
        assert_eq!(report_of("123\nFastPdf　已安裝\n", 12), None);
        assert_eq!(report_of("12\nFastPdf　已安裝\n", 123), None);
        for text in ["12\n", "12", "", "FastPdf　已安裝\n"] {
            assert_eq!(report_of(text, 12), None, "{text:?}");
        }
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
