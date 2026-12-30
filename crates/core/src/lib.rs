//! The rules of FastHub. Nothing here touches the system: the time comes in as milliseconds since Windows started
//! (`GetTickCount64`, which goes on while the computer sleeps), so every rule can be tested without waiting.
#![forbid(unsafe_code)]

use fast_protocol::Program;

pub mod capture;
pub mod clipboard;
pub mod image;
pub mod pins;
pub mod search;
pub mod secret;
pub mod settings;
pub mod text;
pub mod updates;
pub mod when;

/// Milliseconds since Windows started.
pub type Millis = u64;

/// Whether this tool can be started with `--request` and answer with a length.
pub fn takes_requests(tool: Program, version: Option<[u16; 3]>) -> bool {
    let Some(version) = version else { return false };
    match tool {
        // No confirmed FastVault release accepts --request. Do not guess a future version.
        Program::FastVault => false,
        // 1.8.0 and 1.8.1 answer without the length. Older versions treat the flag as a file name.
        Program::FastPdf => version >= [1, 8, 2],
        _ => version >= [1, 0, 0],
    }
}

/// Whether a program whose integrity level is `other` has more rights than one of level `own`. What cannot be found
/// out counts as more.
pub fn is_above(other: Option<u32>, own: Option<u32>) -> bool {
    match (other, own) {
        (Some(other), Some(own)) => other > own,
        _ => true,
    }
}
