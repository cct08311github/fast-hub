//! FastHub: one search box, the clipboard and screenshots.
#![windows_subsystem = "windows"]

fn main() {
    #[cfg(windows)]
    std::process::exit(fasthub::win::main());
}
