//! FastHub. `hub`, `shot` and `view` decide and draw without calling Windows; `win` does the rest.
pub mod hub;
pub mod shot;
pub mod view;
#[cfg(windows)]
pub mod win;
