//! The part that runs as administrator. Its arguments come from a program that anyone may have started, so a name
//! only selects a known program, and a file is only believed after it was copied out of reach and checked there.
use std::{
    fmt::Write,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use fastsetup_core::{Place, Product, Refusal, MOST_ARCHIVE_BYTES, MOST_RELEASE_BYTES};

use crate::{keys, win};

pub const INSTALL: &str = "raised-install";
pub const REMOVE: &str = "raised-remove";

/// What the last run did, for the other part to show.
pub fn report(place: &Place) -> PathBuf {
    place.root().join("_state").join("report.txt")
}

pub fn install(handed: &str, products: &[&str]) -> io::Result<bool> {
    run(products, |place, product| install_one(place, handed, product))
}

pub fn remove(products: &[&str]) -> io::Result<bool> {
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
    let mut from = win::open_from_user(from)?.take(most + 1);
    if io::copy(&mut from, &mut File::create_new(to)?)? > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(())
}

fn run(products: &[&str], work: impl Fn(&Place, Product) -> Result<&'static str, Refusal>) -> io::Result<bool> {
    win::guard_raised_process()?;
    let place = Place::new(win::programs_folder()?);
    let state = place.root().join("_state");
    fs::create_dir_all(&state)?;
    // Held until the end, so that two runs never work at the same time.
    let _lock = OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(state.join("lock"))?;

    let mut text = String::new();
    let mut is_done = true;
    for name in products {
        let product = Product::from_name(name).ok_or_else(|| io::Error::other("unknown program"))?;
        let result = place.recover().and_then(|()| work(&place, product));
        is_done &= result.is_ok();
        let _ = match result {
            Ok(done) => writeln!(text, "{product}　{done}"),
            Err(refusal) => writeln!(text, "{product}　{refusal}"),
        };
    }
    fs::write(report(&place), text)?;
    Ok(is_done)
}
