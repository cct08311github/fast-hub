//! FastHub. `hub`, `shot` and `view` decide and draw without calling Windows, and `child`, `latest` and `store` keep
//! order among programs, threads and files without it; `win` does the rest.
pub mod child;
pub mod hub;
pub mod latest;
pub mod ocr;
pub mod shot;
pub mod store;
pub mod view;
#[cfg(windows)]
pub mod win;
