//! The entry of FastHub in the start menu of this user. Every function needs COM on its thread.
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};

use fast_protocol::Program;
use windows::{
    core::{w, Interface, Result, HSTRING},
    Win32::{
        System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
        UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_Programs, IShellLinkW, ShellLink, SLGP_RAWPATH},
    },
};

use super::files::known_folder;

/// Whether this is the program that FastSetup installs. Any other one makes no entry by itself.
pub fn is_installed(program: &Path) -> bool {
    let name = Program::FastHub.name();
    known_folder(&FOLDERID_ProgramFiles).is_some_and(|programs| {
        let installed = programs.join("Fast").join(name).join(format!("{name}.exe"));
        program.as_os_str().eq_ignore_ascii_case(installed)
    })
}

/// Makes the entry for `program`, or takes away the one that leads to it.
pub fn set(program: &Path, is_on: bool) -> io::Result<()> {
    set_at(&link()?, program, is_on)
}

/// Whether there is an entry that leads to `program`.
pub fn is_ours(program: &Path) -> bool {
    link().is_ok_and(|link| is_ours_at(&link, program))
}

fn link() -> io::Result<PathBuf> {
    let folder = known_folder(&FOLDERID_Programs).ok_or(io::ErrorKind::NotFound)?;
    Ok(folder.join(format!("{}.lnk", Program::FastHub.name())))
}

fn set_at(link: &Path, program: &Path, is_on: bool) -> io::Result<()> {
    match (is_on, is_ours_at(link, program)) {
        // One that is ours stays as it is, with what the user has changed about it.
        (true, false) => Ok(make(link, program)?),
        (false, true) => match fs::remove_file(link) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

fn is_ours_at(link: &Path, program: &Path) -> bool {
    target(link).is_ok_and(|target| target.eq_ignore_ascii_case(program))
}

fn new_link() -> Result<IShellLinkW> {
    // SAFETY: a plain COM call; this thread has started COM.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
}

/// Where an entry leads, as it is written there. It is never resolved: Windows would then search the drives and the
/// network for a program that has gone.
fn target(link: &Path) -> Result<OsString> {
    let shortcut = new_link()?;
    let mut target = vec![0u16; 1 << 15];
    // SAFETY: the texts live through the calls, the length goes with the buffer, and nothing is asked about the file.
    unsafe {
        shortcut.cast::<IPersistFile>()?.Load(&HSTRING::from(link.as_os_str()), STGM_READ)?;
        shortcut.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let length = target.iter().position(|unit| *unit == 0).unwrap_or(target.len());
    Ok(OsString::from_wide(&target[..length]))
}

/// Writes the entry anew, over whatever is there.
fn make(link: &Path, program: &Path) -> Result<()> {
    let shortcut = new_link()?;
    let file = HSTRING::from(program.as_os_str());
    // SAFETY: the texts end with zero and live through the calls.
    unsafe {
        shortcut.SetPath(&file)?;
        if let Some(folder) = program.parent() {
            shortcut.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        shortcut.SetDescription(w!("搜尋、剪貼簿與截圖"))?;
        shortcut.SetIconLocation(&file, 0)?;
        shortcut.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    use super::*;

    /// An empty folder beside the test program, which lies in the folder of the build, and COM for this thread.
    fn scratch(name: &str) -> PathBuf {
        // SAFETY: nothing is passed but the kind of the apartment. It lasts as long as the thread of the test.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().unwrap();
        let folder = std::env::current_exe().unwrap().with_extension(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn arguments(link: &Path) -> String {
        let shortcut = new_link().unwrap();
        let mut text = [0u16; 100];
        // SAFETY: the length goes with the buffer.
        unsafe {
            shortcut.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(link.as_os_str()), STGM_READ).unwrap();
            shortcut.GetArguments(&mut text).unwrap();
        }
        let length = text.iter().position(|unit| *unit == 0).unwrap();
        String::from_utf16(&text[..length]).unwrap()
    }

    #[test]
    fn only_the_own_entry_is_changed() {
        let folder = scratch("shortcut");
        let link = folder.join("FastHub.lnk");
        let program = std::env::current_exe().unwrap();
        let other = folder.join("other.exe");
        fs::write(&other, "another program").unwrap();

        // None is there.
        assert!(!is_ours_at(&link, &program));
        set_at(&link, &program, false).unwrap();
        assert!(!link.exists());
        set_at(&link, &program, true).unwrap();
        assert!(is_ours_at(&link, &program));
        assert!(is_ours_at(&link, Path::new(&program.to_str().unwrap().to_ascii_uppercase())));

        // What the user has added stays.
        let shortcut = new_link().unwrap();
        // SAFETY: the texts live through the calls.
        unsafe {
            let file: IPersistFile = shortcut.cast().unwrap();
            file.Load(&HSTRING::from(link.as_os_str()), STGM_READ).unwrap();
            shortcut.SetArguments(w!("--mine")).unwrap();
            file.Save(&HSTRING::from(link.as_os_str()), true).unwrap();
        }
        set_at(&link, &program, true).unwrap();
        assert_eq!(arguments(&link), "--mine");
        set_at(&link, &program, false).unwrap();
        assert!(!link.exists());

        // One that leads elsewhere is not taken away, but written over.
        set_at(&link, &other, true).unwrap();
        assert!(!is_ours_at(&link, &program));
        set_at(&link, &program, false).unwrap();
        assert!(is_ours_at(&link, &other));
        set_at(&link, &program, true).unwrap();
        assert!(is_ours_at(&link, &program));

        // The same for a damaged one.
        fs::write(&link, "not a shortcut").unwrap();
        assert!(!is_ours_at(&link, &program));
        set_at(&link, &program, false).unwrap();
        assert_eq!(fs::read(&link).unwrap(), b"not a shortcut");
        set_at(&link, &program, true).unwrap();
        assert!(is_ours_at(&link, &program));
        fs::remove_dir_all(&folder).unwrap();
    }
}
