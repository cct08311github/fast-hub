//! The command line. All printing is here.
use std::{io, path::Path, sync::atomic::AtomicBool};

use fastsetup_core::{clean, no_updates, updates, Kind, Look, Product};
use windows_sys::Win32::System::{
    Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
    Console::{AttachConsole, ATTACH_PARENT_PROCESS},
};

use crate::user;

const USAGE: &str =
    "FastSetup list <資料夾>\nFastSetup install <資料夾> <工具>…\nFastSetup remove <工具>…\nFastSetup updates";

/// This program has no console of its own. What it prints goes to the one it was started from, if there is one;
/// pipes and files that were handed to it stay as they are.
pub fn attach_console() {
    // SAFETY: no pointers. Without a console to attach to, nothing changes.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

pub fn run(arguments: &[&str]) -> io::Result<u32> {
    match *arguments {
        ["list", folder] => noted(|| list(folder.as_ref())),
        ["install", folder, ref products @ ..] if !products.is_empty() => noted(|| install(folder.as_ref(), products)),
        ["remove", ref products @ ..] if !products.is_empty() => noted(|| remove(products)),
        ["updates"] => tell_updates(),
        _ => Err(io::Error::other(USAGE)),
    }
}

/// Does what the user asked for with the log open. Only for the part with the rights of the user: raised, writing to
/// a folder that the user can change would let them choose what is written to. How that part ended is noted here.
fn noted(work: impl FnOnce() -> user::Result<bool>) -> io::Result<u32> {
    if let Some(folder) = user::own_folder() {
        fast_log::start(&folder, env!("CARGO_PKG_VERSION"));
        fast_log::catch_crashes();
    }
    let result = work();
    fast_log::end();
    result.map(|is_done| u32::from(!is_done)).map_err(|user::Noted(error)| error)
}

/// Releases that cannot be used, with their place.
fn print_unusable(look: &Look, folder: &Path) {
    for (name, refusal) in &look.unusable {
        let path = folder.join(name);
        println!("{}　{}", clean(&path.display().to_string()), clean(&refusal.to_string()));
    }
}

fn list(folder: &Path) -> user::Result<bool> {
    let look = user::look_into(folder)?;
    user::note_troubles(&look, true);
    print_unusable(&look, folder);
    for offer in &look.offers {
        let Some(found) = &offer.release else { continue };
        let note = match &offer.kind {
            _ if !found.archive.is_file() => "缺少壓縮檔".to_owned(),
            Kind::Refused(refusal) => clean(&refusal.to_string()),
            _ => "可安裝".to_owned(),
        };
        println!("{} {}　{note}", found.release.product, found.release.version);
    }
    Ok(true)
}

/// Windows asks for consent through the shell, which needs COM.
fn start_com() {
    // SAFETY: nothing is passed but the kind of the apartment.
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
}

fn install(folder: &Path, names: &[&str]) -> user::Result<bool> {
    let products = known(names)?;
    start_com();
    let look = user::look_into(folder)?;
    user::note_troubles(&look, false);
    print_unusable(&look, folder);
    let result = user::install(&look, &products, 0, &|_| {}, &AtomicBool::new(false))?;
    if result.is_done() {
        remember_first(folder);
    }
    ended(result)
}

/// So that `updates` knows where to look. A folder that is remembered already stays: it was chosen in the window, or
/// it is where an earlier installation came from.
fn remember_first(folder: &Path) {
    let Some(own) = user::own_folder().filter(|own| user::remembered(own).is_none()) else { return };
    // Only an absolute path is read again. Noted by itself; the installation is done all the same.
    if let Ok(folder) = std::path::absolute(folder) {
        _ = user::remember(&own, &folder);
    }
}

fn remove(names: &[&str]) -> user::Result<bool> {
    let products = known(names)?;
    start_com();
    ended(user::remove(&products, 0)?)
}

fn ended(ended: user::Ended) -> user::Result<bool> {
    print!("{}", ended.text);
    Ok(ended.code == 0)
}

/// One line for FastHub. A problem is an answer like any other, so it ends well. No log: FastHub ends this when it
/// takes too long, and the next start would note an interrupted run.
fn tell_updates() -> io::Result<u32> {
    let line = match user::own_folder().and_then(|own| user::remembered(&own)) {
        None => no_updates("no-folder"),
        Some(folder) => {
            let look = user::look(Some(&folder)).map_err(|user::Noted(error)| error)?;
            if look.trouble.is_some() {
                no_updates("unreadable")
            } else {
                updates(&look)
            }
        }
    };
    println!("{line}");
    Ok(0)
}

fn known(names: &[&str]) -> io::Result<Vec<Product>> {
    names
        .iter()
        .map(|name| Product::from_name(name).ok_or_else(|| io::Error::other(format!("不認得 {name}。"))))
        .collect()
}
