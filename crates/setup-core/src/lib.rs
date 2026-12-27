//! The rules of FastSetup. Everything here works with the ordinary file functions, so it is tested on any system.
//! What belongs to Windows alone, such as rights and raising, is in `crates/setup`.
//!
//! It starts where the files of a release already lie in a folder that only administrators can write.
#![forbid(unsafe_code)]

mod offers;
pub mod panel;
mod place;
mod release;

pub use offers::{look, no_updates, updates, Found, Kind, Look, Offer};
pub use panel::clean;
pub use place::{copy_small, read_small, Installed, Place, Step};
pub use release::{Key, Product, Release, Version, MOST_ARCHIVE_BYTES, MOST_RELEASE_BYTES};

/// Why nothing was installed. The texts are shown to the user.
#[derive(Debug)]
pub enum Refusal {
    /// The signature is missing, damaged, or not from one of the known keys.
    Signature,
    /// Signed, but this version of FastSetup does not understand it.
    Unreadable,
    OtherProduct,
    /// The files do not have the signed fingerprints.
    Content,
    Older {
        installed: Version,
        offered: Version,
    },
    /// The same version was installed with other files.
    SameVersionDiffers,
    /// The note about the installed version cannot be read, so an older one could not be told.
    StateDamaged(Product),
    /// The folder of the program could not be moved: it is still running, or a file in it is open.
    InUse(Product),
    NotInstalled(Product),
    /// FastSetup cannot remove itself.
    IsFastSetup,
    Files(std::io::Error),
}

impl From<std::io::Error> for Refusal {
    fn from(error: std::io::Error) -> Self {
        Self::Files(error)
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Signature => write!(f, "簽章不符，檔案可能被改過或下載不完整。請重新下載。"),
            Self::Unreadable => write!(f, "這份發佈檔需要較新的 FastSetup。請先更新 FastSetup。"),
            Self::OtherProduct => write!(f, "發佈檔的內容是另一個工具，沒有安裝。"),
            Self::Content => write!(f, "檔案內容與簽章清單不符。請重新下載。"),
            Self::Older { installed, offered } => {
                write!(f, "已裝過 {installed}，不能換成較舊的 {offered}。")
            }
            Self::SameVersionDiffers => write!(f, "版本相同但內容不同，沒有安裝。"),
            Self::StateDamaged(product) => write!(f, "{product} 的版本紀錄損壞，無法確認新舊，沒有安裝。"),
            Self::InUse(product) => write!(f, "{product} 仍在使用中。請先關閉它再試一次。"),
            Self::NotInstalled(product) => write!(f, "沒有安裝 {product}。"),
            Self::IsFastSetup => write!(f, "FastSetup 不能移除自己。"),
            Self::Files(error) => write!(f, "讀寫檔案失敗：{error}"),
        }
    }
}
