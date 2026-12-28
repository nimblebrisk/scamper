mod addons;
pub mod app;
mod backups;
mod catalog;
mod create;
mod icons;
mod server;
#[cfg(target_os = "macos")]
mod macos;
mod players;
mod preferences;
mod settings;
mod share;
mod task;
pub mod theme;
mod update;
mod widgets;

pub use app::{App, SMALLEST_WINDOW, WINDOW};
