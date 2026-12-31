pub mod cli;
pub mod config;
pub mod downloader;
pub mod fallback;
pub mod state;
pub mod telegram;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
