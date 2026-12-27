//! The part with the rights of the user: finds releases, shows them, hands them over and reports the result.
//! What it finds out is only for showing. The raised part checks everything again.
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use fastsetup_core::{
    copy_small, read_small, Place, Product, Refusal, Release, MOST_ARCHIVE_BYTES, MOST_RELEASE_BYTES,
};

use crate::{keys, raised, win};

pub const USAGE: &str = "FastSetup list <資料夾>\nFastSetup install <資料夾> <工具>…\nFastSetup remove <工具>…";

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

pub fn list(folder: &Path) -> io::Result<bool> {
    let place = Place::new(win::programs_folder()?);
    for found in find(folder)? {
        let note = match place.check_version(&found.release) {
            _ if !found.archive().is_file() => "缺少壓縮檔".to_owned(),
            Ok(()) => "可安裝".to_owned(),
            Err(refusal) => refusal.to_string(),
        };
        println!("{} {}　{note}", found.release.product, found.release.version);
    }
    Ok(true)
}

/// The newest release of each program in the folder.
fn find(folder: &Path) -> io::Result<Vec<Found>> {
    let keys = keys();
    let mut all: Vec<Found> = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_none_or(|end| end != "fastsig") {
            continue;
        }
        match read_small(&path).map_err(Refusal::from).and_then(|bytes| Release::read(bytes, &keys)) {
            Ok(release) => all.push(Found { release, signed_list: path }),
            Err(refusal) => println!("{}　{refusal}", path.display()),
        }
    }
    all.sort_by_key(|found| (found.release.product.name(), std::cmp::Reverse(found.release.version)));
    all.dedup_by_key(|found| found.release.product);
    Ok(all)
}

pub fn install(folder: &Path, products: &[&str]) -> io::Result<bool> {
    let products = known(products)?;
    let found = find(folder)?;
    // Raised, network drives may be missing and the user may be another one. So the files are copied here first.
    let handed = win::user_folder()?.join(format!("Fast\\Setup-{}", std::process::id()));
    fs::create_dir_all(&handed)?;
    // Without junctions, which the raised part refuses.
    let result = win::real_path(&handed).and_then(|handed| hand_over(&found, &products, &handed));
    let _ = fs::remove_dir_all(&handed);
    result
}

fn hand_over(found: &[Found], products: &[Product], handed: &Path) -> io::Result<bool> {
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

fn copy(from: &Path, to: &Path, most: u64) -> io::Result<()> {
    copy_small(File::open(from)?, &mut File::create_new(to)?, most)
}

pub fn remove(products: &[&str]) -> io::Result<bool> {
    raise(raised::REMOVE, &known(products)?)
}

fn known(names: &[&str]) -> io::Result<Vec<Product>> {
    names
        .iter()
        .map(|name| Product::from_name(name).ok_or_else(|| io::Error::other(format!("不認得 {name}。"))))
        .collect()
}

/// Starts the raised part and shows what it reports.
fn raise(order: &str, products: &[Product]) -> io::Result<bool> {
    let place = Place::new(win::programs_folder()?);
    // The installed FastSetup does the work, because nobody but an administrator can have changed it. While it is
    // replaced it can be missing, and then the one before is there.
    let installed = place.program(Product::FastSetup);
    let program = ["FastSetup.exe", "FastSetup.old.exe"]
        .into_iter()
        .map(|name| installed.join(name))
        .find(|path| path.is_file())
        .map_or_else(std::env::current_exe, Ok)?;
    let names: Vec<&str> = products.iter().map(|product| product.name()).collect();
    let code = win::run_raised(&program, &format!("{order} {}", names.join(" ")))?;
    if code != 0 {
        // 1 says that something was refused, and `_state\report.txt` says why. The others are crashes and the like.
        fast_log::error("Raised", code as i32);
    }
    match fs::read_to_string(raised::report(&place)) {
        Ok(report) if code <= 1 && !report.is_empty() => print!("{report}"),
        _ => println!("FastSetup 沒有回報結果（代碼 {code}）。請用 list 確認目前的版本，再試一次。"),
    }
    Ok(code == 0)
}
