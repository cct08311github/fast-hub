//! Calls to Windows.
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};

use fastsetup_core::{Place, Product};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_CANCELLED,
        ERROR_NO_MORE_FILES, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    },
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
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        },
        LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32},
        Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
        SystemServices::{PROCESS_MITIGATION_CHILD_PROCESS_POLICY, PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY},
        Threading::{
            CreateMutexW, GetCurrentProcess, GetExitCodeProcess, GetProcessId, OpenProcess, OpenProcessToken,
            ProcessChildProcessPolicy, ProcessRedirectionTrustPolicy, QueryFullProcessImageNameW,
            SetProcessMitigationPolicy, WaitForSingleObject, INFINITE, PROCESS_MITIGATION_POLICY, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
    UI::{
        Shell::{
            FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_ProgramFiles, SHGetKnownFolderPath, ShellExecuteExW,
            SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        },
        WindowsAndMessaging::SW_HIDE,
    },
};

const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;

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

/// Claims a name for this session by a named mutex, which is held as long as what is returned. Nothing when another
/// process has it.
pub fn claim(name: &str) -> io::Result<Option<OwnedHandle>> {
    let name = wide(name);
    // SAFETY: the name ends with zero; no security attributes, so it is not handed on to other programs.
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    // SAFETY: asked right after the call that sets it.
    let error = unsafe { GetLastError() };
    if handle.is_null() {
        // It is there, but belongs to a process with more rights.
        return match error {
            ERROR_ACCESS_DENIED => Ok(None),
            _ => Err(io::Error::from_raw_os_error(error as i32)),
        };
    }
    // SAFETY: a new handle that nothing else owns.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    Ok((error != ERROR_ALREADY_EXISTS).then_some(handle))
}

/// Whether the folder lies on another computer: a share, or a drive letter that stands for one. That computer is not
/// asked, so this answers also when it does not.
pub fn is_on_network(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            let root = wide(format!(r"{}:\", char::from(letter)));
            // SAFETY: the text ends with zero.
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
        }
        _ => false,
    }
}

/// Whether the user wants programs to be dark.
pub fn is_dark() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let (mut light, mut size) = (1u32, 4u32);
    // SAFETY: the texts end with zero, and four bytes are asked for. Without the value `light` stays as it is.
    unsafe {
        let to = (&raw mut light).cast();
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), to, &mut size);
    }
    light == 0
}

/// `Program Files\Fast`. Windows is asked, because the user can change the variables of the environment.
pub fn programs_folder() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_ProgramFiles)?.join("Fast"))
}

pub fn user_folder() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_LocalAppData)
}

pub fn downloads_folder() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_Downloads)
}

/// Whether `path` is the folder or lies in it: compared without case and by whole names, both without links.
pub fn is_in(path: &Path, folder: &Path) -> bool {
    let full = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    starts_with(&full(path), &full(folder))
}

fn starts_with(path: &Path, folder: &Path) -> bool {
    let mut parts = comparable(path);
    comparable(folder).all(|wanted| parts.next().is_some_and(|part| is_same_part(part, wanted)))
}

/// The parts of a path. A share has a root whether it is written or not, so that one is left out.
fn comparable(path: &Path) -> impl Iterator<Item = Component<'_>> {
    let is_share = matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)));
    path.components().filter(move |part| !(is_share && *part == Component::RootDir))
}

/// Without case. A drive or a share is the same with `\\?\` before it and without.
fn is_same_part(one: Component, other: Component) -> bool {
    use Prefix::{Disk, VerbatimDisk, VerbatimUNC, UNC};
    let lower = |text: &std::ffi::OsStr| text.to_string_lossy().to_lowercase();
    let (Component::Prefix(one_prefix), Component::Prefix(other_prefix)) = (one, other) else {
        return lower(one.as_os_str()) == lower(other.as_os_str());
    };
    match (one_prefix.kind(), other_prefix.kind()) {
        (Disk(a) | VerbatimDisk(a), Disk(b) | VerbatimDisk(b)) => a.eq_ignore_ascii_case(&b),
        (
            UNC(server, share) | VerbatimUNC(server, share),
            UNC(its_server, its_share) | VerbatimUNC(its_server, its_share),
        ) => lower(server) == lower(its_server) && lower(share) == lower(its_share),
        _ => lower(one.as_os_str()) == lower(other.as_os_str()),
    }
}

/// Which of the programs run now, only for showing: a process that cannot be asked is left out, and the raised part
/// looks again. FastSetup, which may be running right now, is never among them.
pub fn running(place: &Place, products: &[Product]) -> io::Result<Vec<Product>> {
    let folders: Vec<(Product, PathBuf)> = products
        .iter()
        .filter(|&&product| product != Product::FastSetup)
        // A folder that is not there has nothing running in it.
        .filter_map(|&product| Some((product, fs::canonicalize(place.program(product)).ok()?)))
        .collect();
    let mut found = Vec::new();
    if folders.is_empty() {
        return Ok(found);
    }
    // SAFETY: no pointers; the handle is closed when `snapshot` goes.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a handle that is open and owned by nothing else.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: a structure of numbers, for which zero is a value.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: the snapshot is open and the structure has the size it says.
    let mut result = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    loop {
        if result == 0 {
            // SAFETY: asked right after the call that sets it.
            let error = unsafe { GetLastError() };
            // Anything else is no end of the list, so what was found so far is not all.
            if error != ERROR_NO_MORE_FILES {
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            break;
        }
        if let Some(path) = program_of(entry.th32ProcessID) {
            let path = fs::canonicalize(&path).unwrap_or(path);
            let inside = folders.iter().filter(|(_, folder)| starts_with(&path, folder));
            found.extend(inside.map(|&(product, _)| product));
        }
        // SAFETY: as above.
        result = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    Ok(Product::ALL.into_iter().filter(|product| found.contains(product)).collect())
}

/// The program file of a process, as far as this user may ask.
fn program_of(id: u32) -> Option<PathBuf> {
    // SAFETY: no pointers.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if process.is_null() {
        return None;
    }
    // SAFETY: a handle that is open and owned by nothing else.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut text = vec![0u16; 33_000];
    let mut length = text.len() as u32;
    let handle = process.as_raw_handle();
    // SAFETY: the buffer is as long as is said.
    let result = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, text.as_mut_ptr(), &mut length) };
    (result != 0).then(|| std::ffi::OsString::from_wide(&text[..length as usize]).into())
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
/// number is 0, which no process that writes a report has, when Windows does not tell it. `owner` is the window that
/// the question for consent belongs to, or 0. The calling thread must have started COM.
pub fn run_raised(program: &Path, arguments: &str, owner: isize) -> io::Result<(u32, u32)> {
    let program = wide(real_path(program)?);
    let (verb, arguments) = (wide("runas"), wide(arguments));
    // SAFETY: the texts live through the call, and the handle is closed.
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // Not left to another thread: this one may end right after the call.
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: owner as *mut core::ffi::c_void,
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
        Err(io::Error::other("Windows 沒有交回提升後的程序，無法得知結果。請確認目前的版本。"))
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
    fn a_path_lies_in_a_folder_only_by_whole_names() {
        let folder = Path::new(r"C:\Program Files\Fast\FastPdf");
        assert!(starts_with(Path::new(r"c:\program files\FAST\fastpdf\FastPdf.exe"), folder));
        assert!(starts_with(Path::new(r"C:\Program Files\Fast\FastPdf\a\b.exe"), folder));
        assert!(!starts_with(Path::new(r"C:\Program Files\Fast\FastPdf2\FastPdf.exe"), folder));
        assert!(!starts_with(Path::new(r"C:\Program Files\Fast"), folder));
        assert!(!starts_with(Path::new(r"D:\Program Files\Fast\FastPdf\a.exe"), folder));
    }

    #[test]
    fn a_verbatim_path_is_the_same_place() {
        let same = [
            (r"\\?\C:\Fast\a.exe", r"C:\Fast"),
            (r"C:\Fast\a.exe", r"\\?\c:\FAST"),
            (r"\\?\c:\fast\a.exe", r"C:\Fast"),
            (r"\\?\UNC\Server\Share\a.exe", r"\\server\share"),
            (r"\\server\share\a.exe", r"\\?\UNC\SERVER\share"),
            (r"\\server\share", r"\\?\UNC\server\share"),
            (r"\\?\UNC\server\share", r"\\server\share"),
        ];
        for (path, folder) in same {
            assert!(starts_with(Path::new(path), Path::new(folder)), "{path} in {folder}");
        }
        let other = [
            (r"C:\FastX\a.exe", r"C:\Fast"),
            (r"\\?\C:\FastX\a.exe", r"C:\Fast"),
            (r"\\?\D:\Fast\a.exe", r"C:\Fast"),
            (r"\\?\UNC\server\other\a.exe", r"\\server\share"),
            (r"C:Fast\a.exe", r"C:\Fast"),
        ];
        for (path, folder) in other {
            assert!(!starts_with(Path::new(path), Path::new(folder)), "{path} not in {folder}");
        }
    }

    #[test]
    fn a_running_program_is_found_by_its_folder() {
        let program = std::env::current_exe().unwrap();
        assert!(is_in(&program, program.parent().unwrap()));
        let own = program_of(std::process::id()).unwrap();
        assert!(is_in(&own, program.parent().unwrap()));
    }

    #[test]
    fn a_name_is_claimed_once() {
        let name = format!(r"Local\FastSetup.Test.{}", std::process::id());
        let first = claim(&name).unwrap();
        assert!(first.is_some() && claim(&name).unwrap().is_none());
        drop(first);
        assert!(claim(&name).unwrap().is_some());
    }

    #[test]
    fn a_share_is_on_the_network() {
        assert!(is_on_network(Path::new(r"\\server\share\releases")));
        assert!(is_on_network(Path::new(r"\\?\UNC\server\share")));
        assert!(!is_on_network(&std::env::current_exe().unwrap()));
        assert!(!is_on_network(Path::new("releases")));
    }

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
