//! The command line. All printing is here.
use std::{
    fmt,
    io::{self, Write as _},
    path::Path,
    sync::atomic::AtomicBool,
};

use fastsetup_core::{clean, no_updates, updates, Kind, Look, Product};
use windows_sys::Win32::System::{
    Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
    Console::{AttachConsole, ATTACH_PARENT_PROCESS},
};

use crate::user;

const USAGE: &str = concat!(
    "FastSetup list <資料夾>\nFastSetup install <資料夾> <工具>…\nFastSetup remove <工具>…\nFastSetup updates\n",
    "要等它做完並取得結果：cmd 用 start /wait FastSetup …，",
    "PowerShell 用 Start-Process FastSetup.exe -ArgumentList … -Wait -PassThru",
);

/// This program has no console of its own. What it prints goes to the one it was started from, if there is one;
/// pipes and files that were handed to it stay as they are.
pub fn attach_console() {
    // SAFETY: no pointers. Without a console to attach to, nothing changes.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Writes to the standard output, and sends it on at once: the program ends without doing that. Nobody may be reading,
/// such as when a pipe was closed. That must neither end an installation halfway nor change the exit code, so a failure
/// is ignored, here as wherever else this program writes.
fn say(text: fmt::Arguments) {
    let mut out = io::stdout();
    _ = out.write_fmt(text).and_then(|()| out.flush());
}

pub fn run(arguments: &[&str]) -> io::Result<u32> {
    match *arguments {
        ["list", folder] => noted(|| list(folder.as_ref())),
        ["install", folder, ref products @ ..] if !products.is_empty() => noted(|| install(folder.as_ref(), products)),
        ["remove", ref products @ ..] if !products.is_empty() => noted(|| remove(products)),
        ["updates"] => {
            tell_updates();
            Ok(0)
        }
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
        say(format_args!("{}　{}\n", clean(&path.display().to_string()), clean(&refusal.to_string())));
    }
}

fn list(folder: &Path) -> user::Result<bool> {
    let look = user::look_into(folder)?;
    user::note_troubles(&look, true);
    print_unusable(&look, folder);
    for offer in &look.offers {
        let Some(found) = &offer.release else { continue };
        let note = match &offer.kind {
            Kind::Refused(refusal) => clean(&refusal.to_string()),
            _ if !found.archive.is_file() => "缺少壓縮檔".to_owned(),
            _ => "可安裝".to_owned(),
        };
        say(format_args!("{} {}　{note}\n", found.release.product, found.release.version));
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
    // One that cannot be read may hold the choice of the user, so it is left as it is.
    let Some(own) = user::own_folder().filter(|own| matches!(user::remembered(own), Ok(None))) else { return };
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
    say(format_args!("{}", ended.text));
    Ok(ended.is_done())
}

/// One line for FastHub. A problem is an answer like any other, so it ends well. No log: FastHub ends this when it
/// takes too long, and the next start would note an interrupted run.
fn tell_updates() {
    let remembered = user::own_folder().map_or(Ok(None), |own| user::remembered(&own));
    let line = match remembered {
        Err(_) => no_updates("unreadable"),
        Ok(None) => no_updates("no-folder"),
        Ok(Some(folder)) => match user::look(Some(&folder)) {
            Ok(look) if look.trouble.is_none() => updates(&look),
            _ => no_updates("unreadable"),
        },
    };
    say(format_args!("{line}\n"));
}

/// Each program once, in the order in which it was named first.
fn known(names: &[&str]) -> io::Result<Vec<Product>> {
    let mut products = Vec::new();
    for name in names {
        let product = Product::from_name(name).ok_or_else(|| io::Error::other(format!("不認得 {name}。")))?;
        if !products.contains(&product) {
            products.push(product);
        }
    }
    Ok(products)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_is_named_twice_counts_once() {
        let products = known(&["FastPdf", "FastHub", "FastPdf", "FastHub"]).unwrap();
        assert_eq!(products, [Product::FastPdf, Product::FastHub]);
        assert!(known(&["FastPdf", "Nobody"]).is_err());
    }
}
