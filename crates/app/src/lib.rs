//! FastHub. `hub`, `shot` and `view` decide and draw without calling Windows, and `latest` and `store` keep order among
//! threads and files without it; `win` does the rest.
pub mod hub;
pub mod latest;
pub mod shot;
pub mod store;
pub mod view;
#[cfg(windows)]
pub mod win;
