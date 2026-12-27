//! Calls to Windows.
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, LocalFree, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        CreateWellKnownSid, GetTokenInformation, SetTokenInformation, TokenElevation, TokenElevationType,
        TokenElevationTypeFull, TokenOwner, WinBuiltinAdministratorsSid, SECURITY_ATTRIBUTES, TOKEN_ADJUST_DEFAULT,
        TOKEN_ELEVATION, TOKEN_ELEVATION_TYPE, TOKEN_OWNER, TOKEN_QUERY,
    },
    Storage::FileSystem::{
        CreateDirectoryW, GetDriveTypeW, GetFileType, GetFinalPathNameByHandleW, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_TYPE_DISK, SECURITY_IDENTIFICATION,
    },
    System::{
        Com::CoTaskMemFree,
        LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32},
        SystemServices::{PROCESS_MITIGATION_CHILD_PROCESS_POLICY, PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY},
        Threading::{
            GetCurrentProcess, GetExitCodeProcess, GetProcessId, OpenProcessToken, ProcessChildProcessPolicy,
            ProcessRedirectionTrustPolicy, SetProcessMitigationPolicy, WaitForSingleObject, INFINITE,
            PROCESS_MITIGATION_POLICY,
        },
    },
    UI::{
        Shell::{
            FOLDERID_LocalAppData, FOLDERID_ProgramFiles, SHGetKnownFolderPath, ShellExecuteExW,
            SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        },
        WindowsAndMessaging::SW_HIDE,
    },
};

const DRIVE_FIXED: u32 = 3;

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Libraries that are loaded by name only come from the Windows folder. Those the program is linked to are already
/// loaded when this runs; for them the linker setting in `.cargo/config.toml` does the same.
pub fn only_system_libraries() -> io::Result<()> {
    // SAFETY: no conditions.
    check(unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) })
}

/// `Program Files\Fast`. Windows is asked, because the user can change the variables of the environment.
pub fn programs_folder() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_ProgramFiles)?.join("Fast"))
}

pub fn user_folder() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_LocalAppData)
}

fn known_folder(id: &windows_sys::core::GUID) -> io::Result<PathBuf> {
    let mut text = null_mut();
    // SAFETY: Windows gives a text that ends with zero, and it is freed after it was copied.
    unsafe {
        let result = SHGetKnownFolderPath(id, 0, null_mut(), &mut text);
        let path = (result == 0).then(|| {
            let length = (0..).take_while(|at| *text.add(*at) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, length)).into()
        });
        CoTaskMemFree(text.cast());
        path.ok_or_else(|| io::Error::from_raw_os_error(result))
    }
}

/// Whether UAC has raised this process above the user's ordinary rights. Not so where UAC does not split the rights
/// of an administrator.
pub fn is_raised_by_uac() -> io::Result<bool> {
    // SAFETY: Windows writes one number of the given size; the handle is closed.
    unsafe {
        let mut token: HANDLE = null_mut();
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
        let mut kind: TOKEN_ELEVATION_TYPE = 0;
        let size = size_of::<TOKEN_ELEVATION_TYPE>() as u32;
        let result = check(GetTokenInformation(token, TokenElevationType, (&raw mut kind).cast(), size, &mut 0));
        CloseHandle(token);
        result.map(|()| kind == TokenElevationTypeFull)
    }
}

/// Before the raised part does anything. Fails when it is not raised.
pub fn guard_raised_process() -> io::Result<()> {
    // SAFETY: the values live through the calls and have the sizes that are given; the handle is closed.
    unsafe {
        let mut token: HANDLE = null_mut();
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &mut token))?;
        let result = own_by_administrators(token);
        CloseHandle(token);
        result?;

        let mut no_children: PROCESS_MITIGATION_CHILD_PROCESS_POLICY = std::mem::zeroed();
        no_children.Anonymous.Flags = 1;
        set_policy(ProcessChildProcessPolicy, &no_children)?;
        // Junctions that were not made by an administrator are not followed. This stands behind the look at every
        // folder in `open_from_user`, for a link that is made right after it. Older versions of Windows 10 do not
        // know it.
        let mut trusted_links: PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY = std::mem::zeroed();
        trusted_links.Anonymous.Flags = 1;
        let _ = set_policy(ProcessRedirectionTrustPolicy, &trusted_links);
    }
    Ok(())
}

/// # Safety
/// `T` must be the structure that belongs to the policy.
unsafe fn set_policy<T>(policy: PROCESS_MITIGATION_POLICY, value: &T) -> io::Result<()> {
    // SAFETY: the value lives through the call.
    check(unsafe { SetProcessMitigationPolicy(policy, (&raw const *value).cast(), size_of::<T>()) })
}

/// Whatever this process makes belongs to the group of administrators. If it belonged to the user, programs without
/// special rights could change the permissions, because an owner always can.
///
/// # Safety
/// The token must be open for asking and for changing its defaults.
unsafe fn own_by_administrators(token: HANDLE) -> io::Result<()> {
    // SAFETY: as in `guard_raised_process`.
    unsafe {
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut length = 0;
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        check(GetTokenInformation(token, TokenElevation, (&raw mut elevation).cast(), size, &mut length))?;
        if elevation.TokenIsElevated == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // 68 bytes is the longest SID. Whole numbers, because it has to begin at a multiple of four.
        let mut sid = [0u32; 68 / 4];
        let mut length = size_of_val(&sid) as u32;
        let sid = sid.as_mut_ptr().cast();
        check(CreateWellKnownSid(WinBuiltinAdministratorsSid, null_mut(), sid, &mut length))?;
        let owner = TOKEN_OWNER { Owner: sid };
        check(SetTokenInformation(token, TokenOwner, (&raw const owner).cast(), size_of::<TOKEN_OWNER>() as u32))
    }
}

/// Makes a folder that only Windows and administrators may look into. The permissions are there from the first
/// moment, and an existing folder is an error.
pub fn make_private_folder(path: &Path) -> io::Result<()> {
    let rights = wide("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
    let path = wide(path);
    // SAFETY: the texts end with zero, and the description lives until the folder is made.
    unsafe {
        let mut description = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rights.as_ptr(),
            SDDL_REVISION_1,
            &mut description,
            null_mut(),
        ))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: description,
            bInheritHandle: 0,
        };
        let result = check(CreateDirectoryW(path.as_ptr(), &attributes));
        LocalFree(description);
        result
    }
}

/// Opens a file whose path the user could have prepared. Only an ordinary file on a fixed disk that really lies
/// where the path says. A server or a pipe must not even be reached, because that alone sends a sign-in.
pub fn open_from_user(path: &str) -> io::Result<File> {
    let refused = || io::Error::other("the path is not accepted");
    let drive = path.get(..3).filter(|drive| drive.as_bytes()[0].is_ascii_alphabetic() && drive.ends_with(":\\"));
    let is_plain = path.split('\\').skip(1).all(|part| {
        !part.is_empty() && !part.ends_with(['.', ' ']) && !part.contains(|c: char| c < ' ' || "/:*?\"<>|".contains(c))
    });
    // SAFETY: the text ends with zero.
    let is_fixed = |drive: &str| unsafe { GetDriveTypeW(wide(drive).as_ptr()) } == DRIVE_FIXED;
    if !is_plain || !drive.is_some_and(is_fixed) {
        return Err(refused());
    }
    // From the drive down and only as far as there is no link, because looking behind one could reach a server.
    let mut folders: Vec<&Path> = Path::new(path).ancestors().skip(1).collect();
    folders.reverse();
    for folder in folders {
        if fs::symlink_metadata(folder)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(refused());
        }
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(path)?;
    let about = file.metadata()?;
    let is_link = about.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    // SAFETY: the file is open.
    let is_on_disk = unsafe { GetFileType(file.as_raw_handle()) } == FILE_TYPE_DISK;
    let is_there = final_path(&file)?.to_lowercase() == format!(r"\\?\{path}").to_lowercase();
    if about.is_file() && !is_link && is_on_disk && is_there {
        Ok(file)
    } else {
        Err(refused())
    }
}

fn final_path(file: &File) -> io::Result<String> {
    let mut text = vec![0u16; 33_000];
    // SAFETY: the buffer is as long as is said.
    let length = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), text.as_mut_ptr(), text.len() as u32, 0) };
    if length == 0 || length as usize > text.len() {
        return Err(io::Error::last_os_error());
    }
    String::from_utf16(&text[..length as usize]).map_err(io::Error::other)
}

/// Starts a program as administrator, waits for it, and returns its exit code and the number of its process. That
/// number is 0, which no process that writes a report has, when Windows does not tell it.
pub fn run_raised(program: &Path, arguments: &str) -> io::Result<(u32, u32)> {
    let program = wide(real_path(program)?);
    let (verb, arguments) = (wide("runas"), wide(arguments));
    // SAFETY: the texts live through the call, and the handle is closed.
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: verb.as_ptr(),
            lpFile: program.as_ptr(),
            lpParameters: arguments.as_ptr(),
            lpDirectory: null(),
            nShow: SW_HIDE,
            ..std::mem::zeroed()
        };
        if ShellExecuteExW(&mut info) == 0 {
            return Err(match GetLastError() {
                ERROR_CANCELLED => io::Error::other("沒有取得系統管理員同意，沒有變更任何東西。"),
                _ => io::Error::last_os_error(),
            });
        }
        let process = started(info.hProcess)?;
        let mut code = 0;
        let id = GetProcessId(process);
        let result =
            waited(WaitForSingleObject(process, INFINITE)).and_then(|()| check(GetExitCodeProcess(process, &mut code)));
        CloseHandle(process);
        result.map(|()| (code, id))
    }
}

/// The shell can say that it worked and yet give no process to wait for.
fn started(process: HANDLE) -> io::Result<HANDLE> {
    if process.is_null() {
        Err(io::Error::other("Windows 沒有交回提升後的程序，無法得知結果。請用 list 確認目前的版本。"))
    } else {
        Ok(process)
    }
}

/// Only a process that has ended has an exit code. To be called right after the wait, whose error it takes.
fn waited(result: u32) -> io::Result<()> {
    if result == WAIT_OBJECT_0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The path without links, as `C:\a` and not as `\\?\C:\a`, which the shell does not understand.
pub fn real_path(path: &Path) -> io::Result<PathBuf> {
    let path = fs::canonicalize(path)?;
    let plain = path.to_str().and_then(|text| text.strip_prefix(r"\\?\")).filter(|text| !text.starts_with("UNC"));
    Ok(plain.map_or_else(|| path.clone(), PathBuf::from))
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_FAILED, WAIT_TIMEOUT};

    use super::*;

    #[test]
    fn only_an_ended_process_has_a_result() {
        assert!(started(null_mut()).is_err());
        // SAFETY: no conditions.
        assert!(started(unsafe { GetCurrentProcess() }).is_ok());
        assert!(waited(WAIT_OBJECT_0).is_ok());
        for result in [WAIT_ABANDONED, WAIT_TIMEOUT, WAIT_FAILED] {
            assert!(waited(result).is_err(), "{result:#x}");
        }
    }
}
