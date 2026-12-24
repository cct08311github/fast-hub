//! FastSetup installs, updates and removes the Fast tools. It runs twice: once with the rights of the user, which
//! chooses and copies the files (`user`), and once raised, which believes none of that and does the work (`raised`).
//!
//! The raised part starts no program, opens no dialog and touches nothing but `Program Files\Fast` and the files it
//! is handed.
#[cfg(windows)]
mod raised;
#[cfg(windows)]
mod user;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let is_done = win::only_system_libraries().and_then(|()| {
        let arguments: Vec<String> = std::env::args_os().skip(1).filter_map(|text| text.into_string().ok()).collect();
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        match arguments[..] {
            ["list", folder] => user::list(folder.as_ref()),
            ["install", folder, ref products @ ..] if !products.is_empty() => user::install(folder.as_ref(), products),
            ["remove", ref products @ ..] if !products.is_empty() => user::remove(products),
            [raised::INSTALL, folder, ref products @ ..] => raised::install(folder, products),
            [raised::REMOVE, ref products @ ..] => raised::remove(products),
            _ => {
                println!("{}", user::USAGE);
                Ok(false)
            }
        }
    });
    match is_done {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {}

/// The keys whose signatures are taken. The real ones are made before the first release; until then nothing can be
/// installed.
#[cfg(windows)]
fn keys() -> Vec<fastsetup_core::Key> {
    #[cfg(feature = "test-key")]
    {
        // `tools/check_exe.py` looks for this text, so such a program cannot be released by mistake.
        println!("FASTSETUP-TEST-KEY");
        let digits = env!("FASTSETUP_TEST_KEY");
        let byte = |at: usize| u8::from_str_radix(&digits[2 * at..2 * at + 2], 16).unwrap_or(0);
        vec![std::array::from_fn(byte)]
    }
    #[cfg(not(feature = "test-key"))]
    Vec::new()
}
