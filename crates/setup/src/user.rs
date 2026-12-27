//! The part with the rights of the user: finds releases, shows them, hands them over and reports the result.
//! What it finds out is only for showing. The raised part checks everything again.
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

use fastsetup_core::{
    copy_small, read_small, Place, Product, Refusal, Release, MOST_ARCHIVE_BYTES, MOST_RELEASE_BYTES,
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::{keys, raised, win};

pub const USAGE: &str = "FastSetup list <資料夾>\nFastSetup install <資料夾> <工具>…\nFastSetup remove <工具>…";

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
fn note_error(error: &io::Error) {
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

struct Found {
    release: Release,
    signed_list: PathBuf,
}

impl Found {
    /// The archive lies beside the signed list and has the same name.
    fn archive(&self) -> PathBuf {
        self.signed_list.with_extension("zip")
    }
}

pub fn list(folder: &Path) -> Result<bool> {
    let place = Place::new(win::programs_folder()?);
    for found in find(folder)? {
        // Asked first: what is wrong with the state is noted also when the missing archive is what is shown.
        let checked = place.check_version(&found.release);
        if let Err(refusal) = &checked {
            note(refusal);
        }
        let note = match checked {
            _ if !found.archive().is_file() => "缺少壓縮檔".to_owned(),
            Ok(()) => "可安裝".to_owned(),
            Err(refusal) => refusal.to_string(),
        };
        println!("{} {}　{note}", found.release.product, found.release.version);
    }
    Ok(true)
}

/// The newest release of each program in the folder.
fn find(folder: &Path) -> Result<Vec<Found>> {
    let keys = keys();
    let mut all: Vec<Found> = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_none_or(|end| end != "fastsig") {
            continue;
        }
        match read_small(&path).map_err(Refusal::from).and_then(|bytes| Release::read(bytes, &keys)) {
            Ok(release) => all.push(Found { release, signed_list: path }),
            Err(refusal) => {
                note(&refusal);
                println!("{}　{refusal}", path.display());
            }
        }
    }
    all.sort_by_key(|found| (found.release.product.name(), std::cmp::Reverse(found.release.version)));
    all.dedup_by_key(|found| found.release.product);
    Ok(all)
}

pub fn install(folder: &Path, products: &[&str]) -> Result<bool> {
    // Raised through UAC, an administrator would make the copies in a folder that the user controls. Refused also
    // when Windows does not tell.
    if !matches!(win::is_raised_by_uac(), Ok(false)) {
        return Err(
            io::Error::other("請從一般的命令列執行，不要用系統管理員身分；需要權限時 FastSetup 會自己詢問。").into()
        );
    }
    let products = known(products)?;
    let found = find(folder)?;
    // Raised, network drives may be missing and the user may be another one. So the files are copied here first.
    let handed = win::user_folder()?.join(format!("Fast\\Setup-{}", std::process::id()));
    fs::create_dir_all(&handed)?;
    let result = hand_over(&found, &products, &handed);
    if let Err(error) = fs::remove_dir_all(&handed) {
        note_error(&error);
    }
    result
}

fn hand_over(found: &[Found], products: &[Product], handed: &Path) -> Result<bool> {
    // Without junctions, which the raised part refuses.
    let handed = win::real_path(handed)?;
    for product in products {
        let found = found
            .iter()
            .find(|found| found.release.product == *product)
            .ok_or_else(|| io::Error::other(format!("資料夾裡沒有可用的 {product}。")))?;
        copy(&found.signed_list, &handed.join(format!("{product}.fastsig")), MOST_RELEASE_BYTES)?;
        copy(&found.archive(), &handed.join(format!("{product}.zip")), MOST_ARCHIVE_BYTES)?;
    }
    let handed = handed.to_str().ok_or_else(|| io::Error::other("使用者資料夾的名稱無法使用。"))?;
    raise(&format!("{} \"{handed}\"", raised::INSTALL), products)
}

fn copy(from: &Path, to: &Path, most: u64) -> Result<()> {
    Ok(copy_small(File::open(from)?, &mut File::create_new(to)?, most)?)
}

pub fn remove(products: &[&str]) -> Result<bool> {
    raise(raised::REMOVE, &known(products)?)
}

fn known(names: &[&str]) -> io::Result<Vec<Product>> {
    names
        .iter()
        .map(|name| Product::from_name(name).ok_or_else(|| io::Error::other(format!("不認得 {name}。"))))
        .collect()
}

/// Starts the raised part and shows what it reports.
fn raise(order: &str, products: &[Product]) -> Result<bool> {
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
    let (code, writer) = win::run_raised(&program, &format!("{order} {}", names.join(" ")))?;
    if code > raised::REFUSED {
        fast_log::error("Raised", code as i32);
    }
    // None inside: the file is from before this run, so this run has no report.
    let read = raised::report(&place, writer).map(|path| -> io::Result<Option<String>> {
        let changed = fs::metadata(&path)?.modified().ok();
        raised::is_of_this_run(changed, started).then(|| fs::read_to_string(&path)).transpose()
    });
    let text = read.as_ref().and_then(|read| read.as_ref().ok()?.as_deref());
    match text.filter(|text| raised::has_report(code) && !text.is_empty()) {
        Some(report) => print!("{report}"),
        None => {
            // Only a code that promises a report makes its absence an error.
            if raised::has_report(code) {
                match read {
                    Some(Err(error)) => note_error(&error),
                    _ => fast_log::error("Setup", "NoReport"),
                }
            }
            println!("FastSetup 沒有回報結果（代碼 0x{code:08X}）。請用 list 確認目前的版本，再試一次。");
        }
    }
    Ok(code == 0)
}
