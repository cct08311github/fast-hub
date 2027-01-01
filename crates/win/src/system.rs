//! Small questions to Windows: the time here, the version of a program, whether it runs with more rights.
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
};

use fasthub_core::{is_above, when::Time};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_SUCCESS,
        GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, SYSTEMTIME,
    },
    Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, IsValidSid, TokenElevationType,
        TokenElevationTypeFull, TokenIntegrityLevel, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    },
    Storage::FileSystem::{
        FileDispositionInfo, FileRenameInfo, GetDriveTypeW, GetFileVersionInfoSizeW, GetFileVersionInfoW,
        SetFileInformationByHandle, VerQueryValueW, DELETE, FILE_DISPOSITION_INFO, FILE_RENAME_INFO, VS_FIXEDFILEINFO,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        },
        Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_NOEXPAND,
            RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
        },
        RemoteDesktop::ProcessIdToSessionId,
        SystemInformation::GetSystemTime,
        Threading::{
            CreateMutexW, GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
            QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        Time::SystemTimeToTzSpecificLocalTime,
        WindowsProgramming::{DRIVE_NO_ROOT_DIR, DRIVE_REMOTE, DRIVE_UNKNOWN},
    },
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

use crate::{wide, Window};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "FastHub";

/// A time in UTC as the clock here shows it. The same when Windows cannot tell.
pub fn local_time(time: Time) -> Time {
    let from = SYSTEMTIME {
        wYear: time.year,
        wMonth: time.month,
        wDayOfWeek: 0,
        wDay: time.day,
        wHour: time.hour,
        wMinute: time.minute,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: both live through the call; none for the time zone means the one that is set.
    unsafe {
        let mut to = std::mem::zeroed();
        if SystemTimeToTzSpecificLocalTime(null(), &from, &mut to) == 0 {
            return time;
        }
        from_system(&to)
    }
}

/// The time now, in UTC.
pub fn utc_now() -> Time {
    // SAFETY: only fills the value.
    unsafe {
        let mut now = std::mem::zeroed();
        GetSystemTime(&mut now);
        from_system(&now)
    }
}

fn from_system(time: &SYSTEMTIME) -> Time {
    Time { year: time.wYear, month: time.wMonth, day: time.wDay, hour: time.wHour, minute: time.wMinute }
}

/// The three parts of the version that stands in a program file.
pub fn version_of(file: &Path) -> Option<[u16; 3]> {
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the name ends with zero and the buffer is as long as is said. Windows checks what stands in the file and
    // gives the place and length of the part asked for, inside the buffer.
    unsafe {
        let size = GetFileVersionInfoSizeW(name.as_ptr(), null_mut());
        // Numbers of 32 bits, so that the buffer is aligned for them.
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        if size == 0 || GetFileVersionInfoW(name.as_ptr(), 0, size, buffer.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut at, mut length) = (null_mut(), 0);
        if VerQueryValueW(buffer.as_ptr().cast(), wide("\\").as_ptr(), &mut at, &mut length) == 0
            || (length as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let about = at.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let high = |n: u32| (n >> 16) as u16;
        Some([high(about.dwFileVersionMS), about.dwFileVersionMS as u16, high(about.dwFileVersionLS)])
    }
}

/// Whether the apps of this user are to be dark.
pub fn is_dark() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let (mut light, mut size) = (1u32, 4u32);
    // SAFETY: the texts end with zero, and four bytes are asked for.
    unsafe {
        let name = wide("AppsUseLightTheme");
        let to = (&raw mut light).cast();
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), to, &mut size);
    }
    light == 0
}

/// Whether this copy is registered in Run. Windows can still disable the entry in Task Manager.
pub fn is_autostart(file: &Path) -> bool {
    owns_autostart(&command(file)).unwrap_or(false)
}

fn owns_autostart(expected: &[u16]) -> io::Result<bool> {
    let mut value = vec![0u16; 1024];
    let mut size = 2 * value.len() as u32;
    let flags = RRF_RT_REG_SZ | RRF_NOEXPAND;
    // SAFETY: the texts end with zero, and the size is that of the buffer.
    let result = unsafe {
        let (key, name, to) = (wide(RUN), wide(NAME), value.as_mut_ptr().cast());
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), flags, null_mut(), to, &mut size)
    };
    match result {
        ERROR_SUCCESS => Ok(matches_command(&value, size, expected)),
        ERROR_FILE_NOT_FOUND => Ok(false),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

fn matches_command(value: &[u16], size: u32, expected: &[u16]) -> bool {
    size as usize == size_of_val(expected) && value.starts_with(expected)
}

#[test]
fn only_the_complete_run_command_for_this_copy_matches() {
    let ours = command(Path::new(r"C:\Fast\FastHub.exe"));
    let other = command(Path::new(r"D:\Fast\FastHub.exe"));
    let size = size_of_val(ours.as_slice()) as u32;
    let mut buffer = ours.clone();
    buffer.extend([42, 0]);
    assert!(matches_command(&buffer, size, &ours));
    assert!(!matches_command(&other, size, &ours));
    assert!(!matches_command(&buffer, size + 4, &ours));
    assert!(!matches_command(&buffer, size - 1, &ours));
}

pub fn set_autostart(file: &Path, is_on: bool) -> io::Result<()> {
    let (key, name, value) = (wide(RUN), wide(NAME), command(file));
    // The Run command line is limited to 260 UTF-16 units, excluding the terminating zero.
    if is_on {
        check_length(&value)?;
    } else if !owns_autostart(&value)? {
        // A different copy may have registered since this window opened.
        return Ok(());
    }
    // SAFETY: the texts end with zero, and the size is that of the value.
    let result = unsafe {
        if is_on {
            let size = 2 * value.len() as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), size)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND if !is_on => Ok(()),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

fn check_length(value: &[u16]) -> io::Result<()> {
    if value.len() > 261 {
        Err(io::ErrorKind::InvalidInput.into())
    } else {
        Ok(())
    }
}

#[test]
fn an_overlong_autostart_command_is_refused_before_registration() {
    let left = 261 - command(Path::new("")).len();
    assert!(check_length(&command(Path::new(&"a".repeat(left)))).is_ok());
    assert_eq!(
        check_length(&command(Path::new(&"a".repeat(left + 1)))).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    // Check length without writing the real Run key, even if the implementation changes.
    assert_eq!(command(Path::new("a")).last(), Some(&0));
}

/// In quotes, because otherwise Windows would also look for a program at every blank in the path.
fn command(file: &Path) -> Vec<u16> {
    let quote = u16::from(b'"');
    [quote].into_iter().chain(file.as_os_str().encode_wide()).chain([quote]).chain(wide(" --background")).collect()
}

/// The file name of the program a window belongs to.
pub fn program_of(window: Window) -> Option<String> {
    let process = process_of(window)?;
    // SAFETY: the buffer is as long as is said.
    unsafe {
        let mut path = vec![0u16; 1 << 15];
        let mut length = path.len() as u32;
        let is_known = QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut length) != 0;
        let path = String::from_utf16_lossy(&path[..length as usize]);
        is_known.then(|| path.rsplit('\\').next().unwrap_or_default().to_owned())
    }
}

/// Whether the program of a window has more rights than this one. Windows drops keys sent to such a program without
/// saying so. What cannot be found out counts as yes.
pub fn is_above_us(window: Window) -> bool {
    // SAFETY: a handle that needs no closing.
    let own = integrity_of(unsafe { GetCurrentProcess() });
    let other = process_of(window).and_then(|process| integrity_of(process.0));
    is_above(other, own)
}

/// Whether this program was given more rights by User Account Control than the others of this user. Where that is
/// switched off, all of them are alike.
pub fn are_we_elevated() -> bool {
    let mut kind = 0i32;
    // SAFETY: a handle that needs no closing.
    unsafe { ask_token(GetCurrentProcess(), TokenElevationType, &mut kind) && kind == TokenElevationTypeFull }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: made by whoever wrapped it, and closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

fn process_of(window: Window) -> Option<Handle> {
    // SAFETY: a window that is gone only gives an error.
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(window.raw(), &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        (!process.is_null()).then_some(Handle(process))
    }
}

fn token_of(process: HANDLE) -> Option<Handle> {
    let mut token = null_mut();
    // SAFETY: only fills the value. A handle that is not valid gives an error.
    (unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } != 0).then(|| Handle(token))
}

/// Asks what rights a process has. False when Windows does not say.
fn ask_token<T>(process: HANDLE, what: TOKEN_INFORMATION_CLASS, about: &mut T) -> bool {
    let Some(token) = token_of(process) else { return false };
    let mut size = size_of::<T>() as u32;
    // SAFETY: the size is that of the value.
    unsafe { GetTokenInformation(token.0, what, (&raw mut *about).cast(), size, &mut size) != 0 }
}

/// The integrity level of a process: the last part of the identifier that its token carries for it.
fn integrity_of(process: HANDLE) -> Option<u32> {
    let token = token_of(process)?;
    let mut size = 0;
    // SAFETY: with no buffer, only the size that is needed is told.
    unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, null_mut(), 0, &mut size) };
    if (size as usize) < size_of::<TOKEN_MANDATORY_LABEL>() {
        return None;
    }
    // Numbers of 64 bits, so that the buffer is aligned for the pointer at its start.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: the buffer is at least as long as the size that is passed.
    let is_told =
        unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, buffer.as_mut_ptr().cast(), size, &mut size) != 0 };
    if !is_told {
        return None;
    }
    // SAFETY: Windows filled the aligned buffer with this structure, whose identifier lies in the same buffer, which
    // lives until the end of this function. It is checked before its parts are asked for, and it then has as many
    // parts as it says, so the last one is there.
    unsafe {
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if IsValidSid(sid) == 0 {
            return None;
        }
        let count = *GetSidSubAuthorityCount(sid);
        let last = count.checked_sub(1)?;
        Some(*GetSidSubAuthority(sid, last.into()))
    }
}

/// Whether a program with this file name runs in this Windows session. One whose session cannot be told counts as
/// running in it. None when Windows does not list the processes.
pub fn is_running(program: &str) -> Option<bool> {
    let session_of = |process: u32| {
        let mut session = 0;
        // SAFETY: only fills the value.
        (unsafe { ProcessIdToSessionId(process, &mut session) } != 0).then_some(session)
    };
    // SAFETY: the entry says its size and lives through the calls; the handle is closed by its wrapper.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let snapshot = Handle(snapshot);
        let own = session_of(GetCurrentProcessId());
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut is_there = Process32FirstW(snapshot.0, &mut entry);
        while is_there != 0 {
            let name = entry.szExeFile.split(|unit| *unit == 0).next().unwrap_or_default();
            if String::from_utf16_lossy(name).eq_ignore_ascii_case(program) {
                let other = session_of(entry.th32ProcessID);
                if own.is_none() || other.is_none() || own == other {
                    return Some(true);
                }
            }
            is_there = Process32NextW(snapshot.0, &mut entry);
        }
        (GetLastError() == ERROR_NO_MORE_FILES).then_some(false)
    }
}

/// Whether a file lies on the network, by its drive letter or by where links lead. What cannot be told counts as yes.
pub fn is_on_network(file: &Path) -> bool {
    // The letter first, so that a server that does not answer is not waited for.
    is_remote(file) || fs::canonicalize(file).map_or(true, |real| is_remote(&real))
}

/// Anything but a drive letter of this computer.
fn is_remote(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else { return true };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else { return true };
    let root = wide(&format!("{}:\\", char::from(letter)));
    // SAFETY: the text ends with zero.
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    matches!(kind, DRIVE_REMOTE | DRIVE_UNKNOWN | DRIVE_NO_ROOT_DIR)
}

/// Writes a file so that after a crash or a power failure either the old or the new one is there, whole.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = create_staging_file(path)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all()).and_then(|()| rename_open(&file, path, true));
    if result.is_err() {
        // Mark only our open file for deletion on close. Keep the original write or rename error.
        let remove = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: the handle has DELETE access and the structure lives through the call.
        unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                (&raw const remove).cast(),
                size_of_val(&remove) as u32,
            );
        }
    }
    result
}

fn create_staging_file(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true).access_mode(GENERIC_WRITE | DELETE).share_mode(0);
    for number in 0u32.. {
        let new = if number == 0 { path.with_extension("new") } else { path.with_extension(format!("new-{number}")) };
        // Leave earlier saves intact. An unexpected directory or link is an error.
        match options.open(&new) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && fs::symlink_metadata(&new)?.is_file() => {
                continue;
            }
            result => return result,
        }
    }
    unreachable!()
}

/// Rename the very file we opened, without closing it or looking up its name again.
pub(crate) fn rename_open(file: &File, path: &Path, replace: bool) -> io::Result<()> {
    let name: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().collect();
    if name.len() > 32767 || name.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let bytes = size_of_val(name.as_slice());
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: word alignment covers the pointer and DWORD fields. The zeroed buffer includes the whole
    // variable-length UTF-16 name and a trailing zero. The byte counts fit in u32 by the bound above.
    unsafe {
        (*info).Anonymous.ReplaceIfExists = replace;
        (*info).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (&raw mut (*info).FileName).cast::<u16>(), name.len());
        if SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, info.cast(), size as u32) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Whether no other FastHub of this user session runs. To be asked once: from then on this one counts as running.
pub fn is_first() -> bool {
    let name = wide("Local\\FastHub.Running");
    // SAFETY: the name ends with zero and lives through the call. The handle is closed when the program ends.
    unsafe { !CreateMutexW(null(), 0, name.as_ptr()).is_null() && GetLastError() != ERROR_ALREADY_EXISTS }
}
