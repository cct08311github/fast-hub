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
        let arguments = std::env::args_os().skip(1).map(|text| text.into_string());
        let arguments: Vec<String> =
            arguments.collect::<Result<_, _>>().map_err(|_| std::io::Error::other("無法讀懂參數。"))?;
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        match arguments[..] {
            ["list", folder] => user::list(folder.as_ref()),
            ["install", folder, ref products @ ..] if !products.is_empty() => user::install(folder.as_ref(), products),
            ["remove", ref products @ ..] if !products.is_empty() => user::remove(products),
            [raised::INSTALL, folder, ref products @ ..] if !products.is_empty() => raised::install(folder, products),
            [raised::REMOVE, ref products @ ..] if !products.is_empty() => raised::remove(products),
            _ => Err(std::io::Error::other(user::USAGE)),
        }
    });
    match is_done {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        // Not 1, which says that there is a report.
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::from(2)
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
