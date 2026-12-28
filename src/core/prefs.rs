//! Choices that apply to Scamper as a whole rather than to one server.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::paths::Paths;
use super::server::write_atomic;
use super::{alerts, awake};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Stop the computer going to sleep by itself while a server runs.
    pub keep_awake: bool,
    pub notify_joins: bool,
    pub notify_problems: bool,
    /// Look online for newer versions of Scamper and of each server.
    pub check_updates: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { keep_awake: true, notify_joins: true, notify_problems: true, check_updates: true }
    }
}

impl Prefs {
    /// A missing or damaged file means the usual choices, which is no great loss.
    pub fn load(paths: &Paths) -> Self {
        std::fs::read(paths.settings())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        write_atomic(&paths.settings(), &serde_json::to_vec_pretty(self)?)
    }

    /// Pass the choices on to the parts that act on them.
    pub fn apply(&self) {
        awake::allow(self.keep_awake);
        alerts::allow(self.notify_joins, self.notify_problems);
    }
}
