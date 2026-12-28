pub mod addons;
pub mod alerts;
pub mod awake;
pub mod backup;
pub mod catalog;
pub mod icon;
pub mod install;
pub mod java;
pub mod log;
pub mod manager;
pub mod net;
pub mod paths;
pub mod players;
pub mod prefs;
pub mod process;
pub mod properties;
pub mod release;
pub mod server;
pub mod sharing;
pub mod world;

use std::sync::{Arc, Mutex, MutexGuard};

/// Called by background threads when something visible changed.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Lock a mutex, carrying on if another thread panicked while holding it.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
