//! FastSetup installs, updates and removes the Fast tools. It runs twice: once with the rights of the user, which
//! chooses and copies the files (`window` or `cli`, both through `user`), and once raised, which believes none of
//! that and does the work (`raised`).
//!
//! The raised part starts no program, opens no dialog and touches nothing but `Program Files\Fast` and the files it
//! is handed.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod cli;
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod raised;
#[cfg(windows)]
mod tidy;
#[cfg(windows)]
mod user;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod window;

#[cfg(windows)]
use std::io::Write as _;

#[cfg(windows)]
fn main() {
    // When this fails, nothing else is done, and no dialog says so either: to show one, Windows may load more libraries
    // by their names, from the folders that were to be shut out.
    let code = win::only_system_libraries().and_then(|()| {
        let arguments = std::env::args_os().skip(1).map(|text| text.into_string());
        let arguments: Result<Vec<String>, _> = arguments.collect();
        let Ok(arguments) = arguments else {
            cli::attach_console();
            return Err(std::io::Error::other("無法讀懂參數。"));
        };
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        match arguments[..] {
            // The raised part comes first, before anything of the window or the console.
            [raised::INSTALL, folder, ref products @ ..] if !products.is_empty() => raised::install(folder, products),
            [raised::REMOVE, ref products @ ..] if !products.is_empty() => raised::remove(products),
            [raised::INSTALL | raised::REMOVE, ..] => Err(std::io::Error::other("the arguments are not accepted")),
            [] => window::run(),
            _ => {
                cli::attach_console();
                cli::run(&arguments)
            }
        }
    });
    // Nothing is left to be dropped here.
    std::process::exit(code.unwrap_or_else(|error| {
        // Ignored when nobody reads it, as in `cli::say`.
        _ = writeln!(std::io::stderr(), "{error}");
        // Not one of those that say that there is a report.
        2
    }) as i32)
}

#[cfg(not(windows))]
fn main() {}

/// The keys whose signatures are taken. The real ones are made before the first release; until then nothing can be
/// installed.
#[cfg(windows)]
fn keys() -> Vec<fastsetup_core::Key> {
    #[cfg(feature = "test-key")]
    {
        // `tools/check_exe.py` looks for this text, so such a program cannot be released by mistake. Not on standard
        // output, where `updates` gives one line and nothing else.
        _ = writeln!(std::io::stderr(), "FASTSETUP-TEST-KEY");
        let digits = env!("FASTSETUP_TEST_KEY");
        let byte = |at: usize| u8::from_str_radix(&digits[2 * at..2 * at + 2], 16).unwrap_or(0);
        vec![std::array::from_fn(byte)]
    }
    #[cfg(not(feature = "test-key"))]
    Vec::new()
}
