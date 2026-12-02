#[cfg(not(target_arch = "wasm32"))]
pub mod app;
#[cfg(not(target_arch = "wasm32"))]
pub mod dirs;
pub mod gamedata;
pub mod net;
pub mod replay;
pub mod viewer;

/// The licences of the libraries LiveReplay is built with (shown in the app; the website links to
/// the server's `/licences`, so the web viewer doesn't carry them).
#[cfg(not(target_arch = "wasm32"))]
pub const LICENCES: &str = include_str!("../THIRD_PARTY_LICENSES.md");
