//! Scamper: run Minecraft servers on your own computer.
//!
//! `core` knows nothing about the UI and `ui` never touches files or processes
//! directly, so either side can change without the other.

pub mod core;
pub mod ui;
