//! Keeps the pinned texts in a file that is encrypted for the Windows account.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
    ptr::{null, null_mut},
};

use fasthub_core::pins::Pins;
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
};
use zeroize::{Zeroize, Zeroizing};

/// More than 100 texts of 64 KB, encrypted.
const MOST_BYTES: u64 = 8 << 20;

pub fn save(path: &Path, pins: &Pins) -> io::Result<()> {
    let bytes = run(&pins.to_bytes(), true)?;
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&new, path)
}

/// The pinned texts, and whether the file was damaged. A damaged file is set aside and not overwritten.
pub fn load(path: &Path) -> io::Result<(Pins, bool)> {
    let bytes = match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Pins::default(), false)),
        Err(error) => return Err(error),
        Ok(about) if about.len() > MOST_BYTES => None,
        Ok(_) => Some(fs::read(path)?),
    };
    let pins = bytes.and_then(|bytes| run(&bytes, false).ok()).and_then(|bytes| Pins::from_bytes(&bytes));
    if let Some(pins) = pins {
        return Ok((pins, false));
    }
    fs::rename(path, path.with_extension("damaged"))?;
    Ok((Pins::default(), true))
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
        if is_done == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts_mut(to.pbData, to.cbData as usize);
        let copy = Zeroizing::new(result.to_vec());
        result.zeroize();
        LocalFree(to.pbData.cast());
        Ok(copy)
    }
}
