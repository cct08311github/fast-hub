//! Keeps the pinned texts in a file that is encrypted for the Windows account.
use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};

use fasthub_core::pins::Pins;
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
    Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT},
};
use zeroize::{Zeroize, Zeroizing};

use crate::system::{rename_open, write_whole};

/// More than 100 texts of 64 KB, encrypted.
const MOST_BYTES: u64 = 8 << 20;

/// The file, once it was read or found to be missing. Only then it may be written: Windows may be unable to decrypt
/// it just for the moment, and saving would destroy what is in it.
pub struct PinFile(PathBuf);

impl PinFile {
    /// After an error the user may decide to begin anew, with `set_aside`.
    pub fn open(path: &Path) -> io::Result<(Self, Pins)> {
        let file = Self(path.into());
        let bytes = match fs::metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((file, Pins::default())),
            Err(error) => return Err(error),
            Ok(about) if about.len() > MOST_BYTES => return Err(io::ErrorKind::FileTooLarge.into()),
            Ok(_) => fs::read(path)?,
        };
        let pins = Pins::from_bytes(&run(&bytes, false)?).ok_or(io::ErrorKind::InvalidData)?;
        Ok((file, pins))
    }

    pub fn save(&self, pins: &Pins) -> io::Result<()> {
        let bytes = run(&pins.to_bytes(), true)?;
        write_whole(&self.0, &bytes)
    }
}

/// Renames a file that cannot be read to one that is not there yet.
pub fn set_aside(path: &Path) -> io::Result<()> {
    let file = fs::File::options().access_mode(DELETE).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    for number in 1u32.. {
        let to = path.with_extension(format!("damaged-{number}"));
        match rename_open(&file, &to, false) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result,
        }
    }
    unreachable!("there is always another number")
}

fn run(bytes: &[u8], is_protecting: bool) -> io::Result<Zeroizing<Vec<u8>>> {
    let from = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let mut to = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: Windows only reads `from`, and fills `to` with memory of its own that is overwritten and freed here.
    unsafe {
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        let is_done = if is_protecting {
            CryptProtectData(&from, null(), null(), null(), null(), flags, &mut to)
        } else {
            CryptUnprotectData(&from, null_mut(), null(), null(), null(), flags, &mut to)
        };
        if is_done == 0 || to.pbData.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts_mut(to.pbData, to.cbData as usize);
        let copy = Zeroizing::new(result.to_vec());
        result.zeroize();
        LocalFree(to.pbData.cast());
        Ok(copy)
    }
}
