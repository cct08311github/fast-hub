//! The entry of FastHub in the start menu of this user. All but `is_installed` need COM on their thread.
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};

use fast_protocol::Program;
use windows::{
    core::{w, Interface, Result, HSTRING},
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, E_FAIL, HGLOBAL},
        Storage::FileSystem::{
            MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, MOVE_FILE_FLAGS,
        },
        System::Com::{
            CoCreateInstance, IPersistStream, StructuredStorage::CreateStreamOnHGlobal, CLSCTX_INPROC_SERVER,
            STREAM_SEEK_END, STREAM_SEEK_SET,
        },
        UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_Programs, IShellLinkW, ShellLink, SLGP_RAWPATH},
    },
};

use super::files::known_folder;

/// The most that is read of an entry; a real one has a few KiB.
const MOST_LINK_BYTES: u64 = 1 << 20;
const HEADER_BYTES: u32 = 76;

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
    let previous = read_at(link)?;
    // A prefix is not enough to verify that the file is still the one we inspected.
    if previous.as_ref().is_some_and(|bytes| bytes.len() as u64 > MOST_LINK_BYTES) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    match (is_on, identify(previous.as_deref(), program)?) {
        // One that is ours stays as it is, with what the user has changed about it.
        (true, Found::Missing | Found::Other) => create(link, program, previous.as_deref()),
        (false, Found::Ours) => {
            unchanged(link, previous.as_deref())?;
            fs::remove_file(link)
        }
        _ => Ok(()),
    }
}

fn add_at(link: &Path, program: &Path) -> io::Result<()> {
    if find_at(link, program)? == Found::Missing {
        match create(link, program, None) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            result => return result,
        }
    }
    Ok(())
}

/// Recheck the previous entry before replacing it. Only an explicit change allows replacement.
fn create(link: &Path, program: &Path, previous: Option<&[u8]>) -> io::Result<()> {
    let bytes = make(program)?;
    let (new, mut file) = temporary(link)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let made = written.and_then(|()| {
        if previous.is_some() {
            unchanged(link, previous)?;
            return fs::rename(&new, link);
        }
        // A link that appeared in the meantime must stay.
        let (from, to) = (HSTRING::from(new.as_os_str()), HSTRING::from(link.as_os_str()));
        let taken = [ERROR_ALREADY_EXISTS.to_hresult(), ERROR_FILE_EXISTS.to_hresult()];
        // SAFETY: the texts end with zero and live through the call.
        match unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) } {
            Err(error) if taken.contains(&error.code()) => Err(io::ErrorKind::AlreadyExists.into()),
            result => result.map_err(Into::into),
        }
    });
    if made.is_err() {
        _ = fs::remove_file(&new);
    }
    made
}

fn temporary(link: &Path) -> io::Result<(PathBuf, File)> {
    for number in 0..=u32::MAX {
        let new = link.with_extension(format!("lnk.{}-{number}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).share_mode(0).open(&new) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            file => return Ok((new, file?)),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn unchanged(link: &Path, previous: Option<&[u8]>) -> io::Result<()> {
    if read_at(link)?.as_deref() != previous {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(())
}

fn find_at(link: &Path, program: &Path) -> io::Result<Found> {
    identify(read_at(link)?.as_deref(), program)
}

fn read_at(link: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(link)
    {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(MOST_LINK_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn identify(bytes: Option<&[u8]>, program: &Path) -> io::Result<Found> {
    let Some(bytes) = bytes else { return Ok(Found::Missing) };
    // A Shell Link starts with a fixed header beginning with its size. Other failures are not proof of damage.
    if bytes.len() as u64 > MOST_LINK_BYTES
        || bytes.len() < HEADER_BYTES as usize
        || !bytes.starts_with(&HEADER_BYTES.to_le_bytes())
    {
        return Ok(Found::Other);
    }
    let is_ours = target(bytes)?.eq_ignore_ascii_case(program);
    Ok(if is_ours { Found::Ours } else { Found::Other })
}

fn new_link() -> Result<IShellLinkW> {
    // SAFETY: a plain COM call; this thread has started COM.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
}

/// Where an entry leads, as it is written there. It is never resolved: Windows would then search the drives and the
/// network for a program that has gone.
fn target(bytes: &[u8]) -> Result<OsString> {
    let shortcut = new_link()?;
    let mut target = vec![0u16; 1 << 15];
    // SAFETY: only the bounded bytes just read, never a second open of the path. The buffer goes with its length.
    unsafe {
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let size = u32::try_from(bytes.len()).map_err(|_| E_FAIL)?;
        let mut written = 0;
        stream.Write(bytes.as_ptr().cast(), size, Some(&mut written)).ok()?;
        if written != size {
            return Err(E_FAIL.into());
        }
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        shortcut.cast::<IPersistStream>()?.Load(&stream)?;
        shortcut.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let length = target.iter().position(|unit| *unit == 0).filter(|length| *length > 0).ok_or(E_FAIL)?;
    Ok(OsString::from_wide(&target[..length]))
}

/// Let the shell finish the whole link in memory before touching the folder.
fn make(program: &Path) -> Result<Vec<u8>> {
    let shortcut = new_link()?;
    let file = HSTRING::from(program.as_os_str());
    // SAFETY: the texts outlive the calls, and the bounded read is exactly the size of the buffer.
    unsafe {
        shortcut.SetPath(&file)?;
        if let Some(folder) = program.parent() {
            shortcut.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        shortcut.SetDescription(w!("搜尋、剪貼簿與截圖"))?;
        shortcut.SetIconLocation(&file, 0)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        shortcut.cast::<IPersistStream>()?.Save(&stream, false)?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        if !(u64::from(HEADER_BYTES)..=MOST_LINK_BYTES).contains(&size) {
            return Err(E_FAIL.into());
        }
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut bytes = vec![0; size as usize];
        let mut read = 0;
        stream.Read(bytes.as_mut_ptr().cast(), size as u32, Some(&mut read)).ok()?;
        if read as u64 != size {
            return Err(E_FAIL.into());
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{CoInitializeEx, IPersistFile, COINIT_APARTMENTTHREADED, STGM_READ};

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

        create(&link, &program, None).unwrap();
        assert!(is_ours_at(&link, &program));
        assert!(!new.exists());

        // One that has appeared since the look for it.
        fs::write(&link, "another one").unwrap();
        assert_eq!(create(&link, &program, None).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&link).unwrap(), b"another one");
        assert!(!new.exists());

        // Even a file with the name of a temporary entry may belong to someone else.
        fs::remove_file(&link).unwrap();
        fs::write(&new, "left behind").unwrap();
        let taken = link.with_extension(format!("lnk.{}-0.tmp", std::process::id()));
        fs::write(&taken, "keep").unwrap();
        create(&link, &program, None).unwrap();
        assert!(is_ours_at(&link, &program));
        assert_eq!(fs::read(&new).unwrap(), b"left behind");
        assert_eq!(fs::read(&taken).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn an_uncertain_target_is_neither_replaced_nor_removed() {
        let folder = scratch("uncertain");
        let link = folder.join("FastHub.lnk");
        let program = std::env::current_exe().unwrap();
        // A header with the right size but no link class cannot be loaded as a Shell Link.
        let mut unreadable = [0; HEADER_BYTES as usize];
        unreadable[..4].copy_from_slice(&HEADER_BYTES.to_le_bytes());
        fs::write(&link, unreadable).unwrap();
        assert!(find_at(&link, &program).is_err());
        for bytes in [unreadable.to_vec(), vec![0; MOST_LINK_BYTES as usize + 1]] {
            fs::write(&link, &bytes).unwrap();
            assert!(set_at(&link, &program, true).is_err());
            assert!(set_at(&link, &program, false).is_err());
            assert_eq!(fs::read(&link).unwrap(), bytes);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_failed_replacement_keeps_the_previous_entry_and_cleans_up() {
        let folder = scratch("replace");
        let link = folder.join("FastHub.lnk");
        let program = std::env::current_exe().unwrap();
        fs::write(&link, "previous").unwrap();
        // Allow inspection but deny replacement.
        let held = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(&link).unwrap();
        assert_eq!(find_at(&link, &program).unwrap(), Found::Other);
        assert!(set_at(&link, &program, true).is_err());
        drop(held);
        assert_eq!(fs::read(&link).unwrap(), b"previous");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        // Do not replace a different entry that appeared while the new one was being prepared.
        fs::write(&link, "changed").unwrap();
        assert!(create(&link, &program, Some(b"previous")).is_err());
        assert_eq!(fs::read(&link).unwrap(), b"changed");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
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
