//! What a removed FastHub would leave with the user who removes it: the entry in the start menu and the start at
//! sign-in. Only for the part with the rights of the user; the raised part touches nothing that is theirs.
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::null_mut,
    thread,
};

use fastsetup_core::{Place, Product};
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, STGM_READ,
        },
        UI::Shell::{FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT, SLGP_RAWPATH},
    },
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{RegDeleteKeyValueW, RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
};

use crate::user::note_error;

// As FastHub writes them, see `fasthub-win`, which FastSetup does not depend on.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "FastHub";

/// Takes away what leads to the program of FastHub in `place`, and nothing that leads elsewhere. What fails is noted.
pub fn after_removal(place: &Place) {
    let program = place.program(Product::FastHub).join("FastHub.exe");
    if let Err(error) = remove_autostart(&program) {
        note_error(&error);
    }
    // A thread of its own for COM, whatever the caller has done with theirs.
    match thread::Builder::new().spawn(move || remove_shortcut(&program)) {
        Ok(worker) => {
            if let Ok(Err(error)) = worker.join() {
                note_error(&error);
            }
        }
        Err(error) => note_error(&error),
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn remove_autostart(program: &Path) -> io::Result<()> {
    let (key, name) = (wide(RUN), wide(NAME));
    // As long as a command can be.
    let mut value = vec![0u16; 1 << 15];
    let mut size = 2 * value.len() as u32;
    // SAFETY: the texts end with zero, and the size is that of the buffer.
    let result = unsafe {
        let to = value.as_mut_ptr().cast();
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), to, &mut size)
    };
    match result {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(()),
        error => return Err(io::Error::from_raw_os_error(error as i32)),
    }
    let mut start = OsString::from("\"");
    start.push(program);
    start.push("\"");
    let found = value.get(..start.encode_wide().count()).map(OsString::from_wide);
    if !found.is_some_and(|found| found.eq_ignore_ascii_case(&start)) {
        return Ok(());
    }
    // SAFETY: the texts end with zero.
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

fn remove_shortcut(program: &Path) -> io::Result<()> {
    // SAFETY: nothing is passed but the kind of the apartment.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // Every object is gone again when this returns.
    let result = remove_if_leading_to(program);
    if com.is_ok() {
        // SAFETY: balances the call above.
        unsafe { CoUninitialize() };
    }
    result
}

fn remove_if_leading_to(program: &Path) -> io::Result<()> {
    let link = start_menu()?.join(format!("{NAME}.lnk"));
    if fs::symlink_metadata(&link).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return Ok(());
    }
    let mut target = vec![0u16; 1 << 15];
    // SAFETY: a plain COM call on a thread that has started COM; the texts live through the calls, the length goes
    // with the buffer, and nothing is asked about the file. Never resolved, which would search for the program.
    unsafe {
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shortcut.cast::<IPersistFile>()?.Load(&HSTRING::from(link.as_os_str()), STGM_READ)?;
        shortcut.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let length = target.iter().position(|unit| *unit == 0).unwrap_or(target.len());
    if OsString::from_wide(&target[..length]).eq_ignore_ascii_case(program) {
        fs::remove_file(link)?;
    }
    Ok(())
}

/// The folder with the programs in the start menu of this user, asked of Windows and not of the environment.
fn start_menu() -> io::Result<PathBuf> {
    // SAFETY: the text ends with zero and is freed after it was copied.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
        let folder = OsString::from_wide(path.as_wide()).into();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(folder)
    }
}
