//! What a folder with releases offers, seen next to what is installed. Only for showing: the raised part checks
//! everything again.
use std::{
    cmp::{Ordering, Reverse},
    fs, io,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{read_small, Installed, Key, Place, Product, Refusal, Release};

pub struct Look {
    pub offers: Vec<Offer>,
    /// Releases that cannot be used: the file name as found, and why.
    pub unusable: Vec<(String, Refusal)>,
    /// The folder could not be listed. The offers are then those without a folder.
    pub trouble: Option<io::Error>,
}

/// A program that the folder offers, or that is installed.
pub struct Offer {
    pub product: Product,
    /// None when it cannot be told; `kind` then says why.
    pub installed: Option<Installed>,
    pub release: Option<Found>,
    pub kind: Kind,
}

/// The newest release of a program in the folder.
pub struct Found {
    pub release: Release,
    pub archive: PathBuf,
}

#[derive(Debug)]
pub enum Kind {
    /// Nothing in the folder for this installed program.
    Alone,
    New,
    Update,
    /// The same version once more.
    Repair,
    /// What is there is unclear; the release puts it right.
    Finish,
    NoArchive,
    Refused(Refusal),
}

/// Without a folder, or with one that cannot be listed, only what is installed.
pub fn look(place: &Place, folder: Option<&Path>, keys: &[Key]) -> Look {
    let (mut found, unusable, trouble) = match folder.map(|folder| find(folder, keys)) {
        Some(Ok((found, unusable))) => (found, unusable, None),
        Some(Err(error)) => (Vec::new(), Vec::new(), Some(error)),
        None => (Vec::new(), Vec::new(), None),
    };
    let offers = Product::ALL
        .into_iter()
        .filter_map(|product| {
            let at = found.iter().position(|found| found.release.product == product);
            offer(place, product, at.map(|at| found.swap_remove(at)))
        })
        .collect();
    Look { offers, unusable, trouble }
}

fn offer(place: &Place, product: Product, release: Option<Found>) -> Option<Offer> {
    let state = place.installed(product);
    let installed = state.as_ref().ok().copied();
    let kind = match (&release, state) {
        (None, Ok(Installed::No)) => return None,
        (None, Ok(_)) => Kind::Alone,
        (None, Err(refusal)) => Kind::Refused(refusal),
        (Some(found), state) => kind(place, found, state),
    };
    Some(Offer { product, installed, release, kind })
}

fn kind(place: &Place, found: &Found, state: Result<Installed, Refusal>) -> Kind {
    let release = &found.release;
    if let Err(refusal) = place.check_version(release) {
        return Kind::Refused(refusal);
    }
    match state {
        Err(refusal) => Kind::Refused(refusal),
        Ok(_) if !found.archive.is_file() => Kind::NoArchive,
        Ok(Installed::No) => Kind::New,
        Ok(Installed::Unclear) => Kind::Finish,
        Ok(Installed::Version(installed)) => match installed.cmp(&release.version) {
            Ordering::Less => Kind::Update,
            Ordering::Equal => Kind::Repair,
            Ordering::Greater => Kind::Refused(Refusal::Older { installed, offered: release.version }),
        },
    }
}

type Unusable = Vec<(String, Refusal)>;

/// The newest release of each program in the folder.
fn find(folder: &Path, keys: &[Key]) -> io::Result<(Vec<Found>, Unusable)> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|end| end.eq_ignore_ascii_case("fastsig")) {
            paths.push(path);
        }
    }
    // The order of a folder is not fixed everywhere.
    paths.sort();
    let (mut all, mut unusable) = (Vec::new(), Vec::new());
    for path in paths {
        match read(&path, keys) {
            Ok(release) => all.push(Found { release, archive: path.with_extension("zip") }),
            Err(refusal) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                unusable.push((name, refusal));
            }
        }
    }
    // Of two with the same version, one whose archive is there comes first.
    all.sort_by_cached_key(|found| {
        (found.release.product.name(), Reverse(found.release.version), !found.archive.is_file())
    });
    all.dedup_by_key(|found| found.release.product);
    Ok((all, unusable))
}

fn read(path: &Path, keys: &[Key]) -> Result<Release, Refusal> {
    // Follows links. Anything else, such as a pipe, could keep the reader waiting for ever.
    if !fs::metadata(path)?.is_file() {
        // Not of the kind "other", which stands for what FastSetup says in its own words: this is noted in the log.
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "這不是一般的檔案").into());
    }
    Release::read(read_small(path)?, keys)
}

#[derive(Serialize)]
struct Updates {
    format: u32,
    updates: Vec<Update>,
    /// Programs that are there but unclear, and for which there is nothing to finish them with.
    #[serde(skip_serializing_if = "is_zero")]
    unclear: usize,
    /// Releases in the folder that cannot be used.
    #[serde(skip_serializing_if = "is_zero")]
    unusable: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// The most that FastHub takes as such a number.
const MOST_COUNT: usize = 999;

#[derive(Serialize)]
struct Update {
    product: &'static str,
    from: Option<String>,
    to: String,
}

#[derive(Serialize)]
struct Problem<'a> {
    format: u32,
    problem: &'a str,
}

/// One line of JSON for FastHub: what can be updated or has to be finished.
pub fn updates(look: &Look) -> String {
    let updates = look
        .offers
        .iter()
        .filter_map(|offer| {
            let from = match (&offer.kind, offer.installed) {
                (Kind::Update, Some(Installed::Version(version))) => Some(version.to_string()),
                (Kind::Finish, _) => None,
                _ => return None,
            };
            let to = offer.release.as_ref()?.release.version.to_string();
            Some(Update { product: offer.product.name(), from, to })
        })
        .collect();
    // There, or perhaps there, without saying which version, and not listed to be finished.
    let is_unclear = |offer: &Offer| {
        let is_known = matches!(offer.installed, Some(Installed::No | Installed::Version(_)));
        !is_known && !matches!(offer.kind, Kind::Finish)
    };
    // One that is only older than what is installed is as it should be, and so is the installed version without its
    // archive: nothing is waited for. An unclear one is counted as that only.
    let is_unusable = |offer: &&Offer| {
        let is_older = matches!(offer.kind, Kind::Refused(Refusal::Older { .. }));
        let is_refused = matches!(offer.kind, Kind::NoArchive | Kind::Refused(_));
        let is_installed_already = matches!(offer.kind, Kind::NoArchive)
            && offer
                .release
                .as_ref()
                .is_some_and(|found| offer.installed == Some(Installed::Version(found.release.version)));
        offer.release.is_some() && is_refused && !is_older && !is_installed_already && !is_unclear(offer)
    };
    let unclear = look.offers.iter().filter(|offer| is_unclear(offer)).count().min(MOST_COUNT);
    let unusable = look.unusable.len() + look.offers.iter().filter(is_unusable).count();
    line(&Updates { format: 1, updates, unclear, unusable: unusable.min(MOST_COUNT) })
}

/// The line when the folder could not be looked at: `no-folder` or `unreadable`.
pub fn no_updates(why: &str) -> String {
    line(&Problem { format: 1, problem: why })
}

/// Numbers and texts cannot fail to be written; an empty line would be read as a failure.
fn line(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_default()
}
