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
    if let Err(error) = remove_autostart(RUN, &program) {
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

/// `key` is below that of the user.
fn remove_autostart(key: &str, program: &Path) -> io::Result<()> {
    let (key, name) = (wide(key), wide(NAME));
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
    let result = start_menu().and_then(|menu| remove_if_leading_to(&menu.join(format!("{NAME}.lnk")), program));
    if com.is_ok() {
        // SAFETY: balances the call above.
        unsafe { CoUninitialize() };
    }
    result
}

fn remove_if_leading_to(link: &Path, program: &Path) -> io::Result<()> {
    if fs::symlink_metadata(link).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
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

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyW, RegDeleteTreeW, RegSetKeyValueW, REG_DWORD, REG_EXPAND_SZ, REG_SZ, RRF_NOEXPAND, RRF_RT_ANY,
    };

    use super::*;

    /// A key of its own for the test, taken away with all in it when the test is left. Never the real one.
    struct Key(String);

    impl Key {
        fn new(name: &str) -> Self {
            let key = Self(format!(r"Software\FastSetupTest-{}-{name}", std::process::id()));
            key.delete();
            key
        }

        fn delete(&self) {
            let key = wide(&self.0);
            // SAFETY: the text ends with zero and names a key of this test.
            unsafe {
                RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr());
                RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr());
            }
        }

        fn set(&self, kind: u32, data: &[u8]) {
            let (key, name) = (wide(&self.0), wide(NAME));
            // SAFETY: the texts end with zero, and the size is that of the data.
            let result = unsafe {
                let size = data.len() as u32;
                RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), kind, data.as_ptr().cast(), size)
            };
            assert_eq!(result, ERROR_SUCCESS);
        }

        fn set_text(&self, kind: u32, text: &str) {
            let bytes: Vec<u8> = wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
            self.set(kind, &bytes);
        }

        fn has_value(&self) -> bool {
            let (key, name) = (wide(&self.0), wide(NAME));
            // SAFETY: the texts end with zero, and nothing is asked for but whether it is there.
            let result = unsafe {
                let any = RRF_RT_ANY | RRF_NOEXPAND;
                let (kind, to, size) = (null_mut(), null_mut(), null_mut());
                RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), any, kind, to, size)
            };
            result == ERROR_SUCCESS
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            self.delete();
        }
    }

    #[test]
    fn only_a_start_that_leads_to_the_program_is_removed() {
        let key = Key::new("run");
        let program = Path::new(r"C:\Program Files\Fast\FastHub\FastHub.exe");
        // Neither the key nor the value.
        remove_autostart(&key.0, program).unwrap();
        key.set_text(REG_SZ, "x");
        let (path, name) = (wide(&key.0), wide(NAME));
        // SAFETY: the texts end with zero.
        assert_eq!(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()) }, ERROR_SUCCESS);
        remove_autostart(&key.0, program).unwrap();

        for value in [
            r#""c:\program files\FAST\fasthub\FASTHUB.EXE""#,
            r#""C:\Program Files\Fast\FastHub\FastHub.exe" --background"#,
        ] {
            key.set_text(REG_SZ, value);
            remove_autostart(&key.0, program).unwrap();
            assert!(!key.has_value(), "{value}");
        }
        for value in [
            r#""C:\Other\FastHub.exe""#,
            r"C:\Program Files\Fast\FastHub\FastHub.exe",
            r#""C:\Program Files\Fast\FastHub\FastHub.exe.old""#,
        ] {
            key.set_text(REG_SZ, value);
            remove_autostart(&key.0, program).unwrap();
            assert!(key.has_value(), "{value}");
        }

        // Windows puts the variable in before the value is compared.
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("FastHub.exe");
        key.set_text(REG_EXPAND_SZ, r#""%SystemRoot%\FastHub.exe""#);
        remove_autostart(&key.0, &windows).unwrap();
        assert!(!key.has_value());

        // Not a text at all: whether that is an error matters less than that it stays.
        key.set(REG_DWORD, &1u32.to_le_bytes());
        _ = remove_autostart(&key.0, program);
        assert!(key.has_value());
    }

    /// An empty folder beside the test program, which lies in the folder of the build, and COM for this thread.
    fn scratch(name: &str) -> PathBuf {
        // SAFETY: nothing is passed but the kind of the apartment. It lasts as long as the thread of the test.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().unwrap();
        let folder = std::env::current_exe().unwrap().with_extension(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn make(link: &Path, target: &Path, arguments: &str) {
        // SAFETY: plain COM calls on a thread that has started COM; the texts live through the calls.
        unsafe {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            shortcut.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
            shortcut.SetArguments(&HSTRING::from(arguments)).unwrap();
            shortcut.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(link.as_os_str()), true).unwrap();
        }
    }

    #[test]
    fn only_a_shortcut_that_leads_to_the_program_is_removed() {
        let folder = scratch("tidy");
        let link = folder.join("FastHub.lnk");
        let program = std::env::current_exe().unwrap();
        let other = folder.join("other.exe");
        fs::write(&other, "another program").unwrap();

        // None is there.
        remove_if_leading_to(&link, &program).unwrap();

        let upper = PathBuf::from(program.to_str().unwrap().to_ascii_uppercase());
        for (target, arguments) in [(&upper, ""), (&program, "--background")] {
            make(&link, target, arguments);
            remove_if_leading_to(&link, &program).unwrap();
            assert!(!link.exists(), "{target:?} {arguments}");
        }

        make(&link, &other, "");
        remove_if_leading_to(&link, &program).unwrap();
        assert!(link.exists());

        fs::write(&link, "not a shortcut").unwrap();
        assert!(remove_if_leading_to(&link, &program).is_err());
        assert_eq!(fs::read(&link).unwrap(), b"not a shortcut");
        fs::remove_dir_all(&folder).unwrap();
    }
}
