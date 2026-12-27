//! The entry of FastHub in the start menu of this user. All but `is_installed` need COM on their thread.
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};

use fast_protocol::Program;
use windows::{
    core::{w, Interface, Result, HSTRING},
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS},
        Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS},
        System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
        UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_Programs, IShellLinkW, ShellLink, SLGP_RAWPATH},
    },
};

use super::files::known_folder;

/// The most that is read of an entry; a real one has a few KiB.
const MOST_LINK_BYTES: u64 = 1 << 20;

/// What lies where the entry goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Missing,
    /// It leads to the program that was asked about.
    Ours,
    /// It leads elsewhere, or is damaged.
    Other,
}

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

/// Makes the entry for `program` only where there is none: what has that name already is left as it is. For the start,
/// when nobody has asked for it.
pub fn add(program: &Path) -> io::Result<()> {
    add_at(&link()?, program)
}

/// What the entry is. An error when that cannot be told, such as for a file that another program holds.
pub fn find(program: &Path) -> io::Result<Found> {
    find_at(&link()?, program)
}

fn link() -> io::Result<PathBuf> {
    let folder = known_folder(&FOLDERID_Programs).ok_or(io::ErrorKind::NotFound)?;
    Ok(folder.join(format!("{}.lnk", Program::FastHub.name())))
}

fn set_at(link: &Path, program: &Path, is_on: bool) -> io::Result<()> {
    match (is_on, find_at(link, program)?) {
        // One that is ours stays as it is, with what the user has changed about it.
        (true, Found::Missing | Found::Other) => Ok(make(link, program)?),
        (false, Found::Ours) => match fs::remove_file(link) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

fn add_at(link: &Path, program: &Path) -> io::Result<()> {
    if find_at(link, program)? == Found::Missing {
        create(link, program)?;
    }
    Ok(())
}

/// Makes the entry without ever writing over one, also one that has appeared since the look for it: written under
/// another name beside it first, and then renamed, which Windows refuses when the name is taken.
fn create(link: &Path, program: &Path) -> io::Result<()> {
    // Always the same name, so that one that a crash has left is written over the next time.
    let new = link.with_extension("lnk.new");
    let made = make(&new, program).and_then(|()| {
        let (from, to) = (HSTRING::from(new.as_os_str()), HSTRING::from(link.as_os_str()));
        // SAFETY: the texts end with zero and live through the call.
        unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }
    });
    let Err(error) = made else { return Ok(()) };
    let _ = fs::remove_file(&new);
    if [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS].iter().any(|code| error.code() == code.to_hresult()) {
        Ok(())
    } else {
        Err(error.into())
    }
}

fn find_at(link: &Path, program: &Path) -> io::Result<Found> {
    match fs::symlink_metadata(link) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Found::Missing),
        about => about?,
    };
    // Read here first: what cannot be read now must not be taken for damaged, and then be written over.
    let mut bytes = Vec::new();
    File::open(link)?.take(MOST_LINK_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST_LINK_BYTES {
        return Ok(Found::Other);
    }
    let shortcut = new_link()?;
    let is_ours = target(&shortcut, link).is_ok_and(|target| target.eq_ignore_ascii_case(program));
    Ok(if is_ours { Found::Ours } else { Found::Other })
}

fn new_link() -> Result<IShellLinkW> {
    // SAFETY: a plain COM call; this thread has started COM.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
}

/// Where an entry leads, as it is written there. It is never resolved: Windows would then search the drives and the
/// network for a program that has gone.
fn target(shortcut: &IShellLinkW, link: &Path) -> Result<OsString> {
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
        // Not remembered by the object, which may have been written under a name that is soon gone.
        shortcut.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), false)
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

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

    fn is_ours_at(link: &Path, program: &Path) -> bool {
        find_at(link, program).unwrap() == Found::Ours
    }

    #[test]
    fn an_entry_that_is_held_is_left_alone() {
        let folder = scratch("held");
        let link = folder.join("FastHub.lnk");
        let program = std::env::current_exe().unwrap();
        set_at(&link, &program, true).unwrap();
        let before = fs::read(&link).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&link).unwrap();
        assert!(find_at(&link, &program).is_err());
        assert!(set_at(&link, &program, true).is_err());
        assert!(set_at(&link, &program, false).is_err());
        assert!(add_at(&link, &program).is_err());
        drop(held);
        assert_eq!(fs::read(&link).unwrap(), before);
        set_at(&link, &program, true).unwrap();
        set_at(&link, &program, false).unwrap();
        assert!(!link.exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_start_makes_only_a_missing_entry() {
        let folder = scratch("start");
        let link = folder.join("FastHub.lnk");
        let program = std::env::current_exe().unwrap();
        let other = folder.join("other.exe");
        fs::write(&other, "another program").unwrap();
        add_at(&link, &program).unwrap();
        assert!(is_ours_at(&link, &program));
        set_at(&link, &other, true).unwrap();
        add_at(&link, &program).unwrap();
        assert!(is_ours_at(&link, &other));
        for damaged in [b"not a shortcut".to_vec(), vec![0; MOST_LINK_BYTES as usize + 1]] {
            fs::write(&link, &damaged).unwrap();
            assert_eq!(find_at(&link, &program).unwrap(), Found::Other);
            add_at(&link, &program).unwrap();
            assert_eq!(fs::read(&link).unwrap(), damaged);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn creating_never_writes_over_an_entry() {
        let folder = scratch("create");
        let link = folder.join("FastHub.lnk");
        let new = folder.join("FastHub.lnk.new");
        let program = std::env::current_exe().unwrap();

        create(&link, &program).unwrap();
        assert!(is_ours_at(&link, &program));
        assert!(!new.exists());

        // One that has appeared since the look for it.
        fs::write(&link, "another one").unwrap();
        create(&link, &program).unwrap();
        assert_eq!(fs::read(&link).unwrap(), b"another one");
        assert!(!new.exists());

        // What a crash has left is in nobody's way.
        fs::remove_file(&link).unwrap();
        fs::write(&new, "left behind").unwrap();
        create(&link, &program).unwrap();
        assert!(is_ours_at(&link, &program));
        assert!(!new.exists());
        fs::remove_dir_all(&folder).unwrap();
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
