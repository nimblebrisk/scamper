//! One server: its folder, its saved configuration and its live state.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ChildStdin;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::catalog::Kind;
use super::log::{Level, LogLine};
use super::properties::Properties;
use super::{Notify, lock};

pub const CONFIG_FILE: &str = "scamper.json";
const MAX_LOG_LINES: usize = 5_000;

/// Saved as `scamper.json` in the server's folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub name: String,
    pub kind: Kind,
    pub version: String,
    pub memory_mb: u32,
    /// The person ticked the box accepting Minecraft's EULA for this server.
    #[serde(default)]
    pub eula_accepted: bool,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub java: u32,
    #[serde(default)]
    pub jvm_args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Setup hasn't finished; holds the reason if it failed.
    NotInstalled(Option<String>),
    Installing { step: String, progress: Option<f32> },
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed(String),
    /// Still running from an earlier Scamper session, so we can't see its console.
    Detached(u32),
}

impl Status {
    /// Is there a server process right now?
    pub fn is_live(&self) -> bool {
        matches!(self, Status::Starting | Status::Running | Status::Stopping)
    }

    pub fn can_start(&self) -> bool {
        matches!(self, Status::Stopped | Status::Crashed(_))
    }
}

pub struct Live {
    pub status: Status,
    pub log: VecDeque<LogLine>,
    pub players: Vec<String>,
    pub memory: u64,
    /// Share of the whole computer, 0 to 100.
    pub cpu: f32,
    /// When it became ready for players.
    pub ready_at: Option<Instant>,
    pub stopping_since: Option<Instant>,
    pub(super) stdin: Option<ChildStdin>,
    pub(super) kill: bool,
    pub(super) restart: bool,
}

pub struct Server {
    /// The folder's name. Never changes, even if the server is renamed.
    pub id: String,
    pub dir: PathBuf,
    config: Mutex<Config>,
    live: Mutex<Live>,
    pub(super) cancel_install: AtomicBool,
    notify: Notify,
}

impl Server {
    pub fn new(dir: PathBuf, config: Config, notify: Notify) -> Self {
        let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let status = if config.installed { Status::Stopped } else { Status::NotInstalled(None) };
        Self {
            id,
            dir,
            config: Mutex::new(config),
            live: Mutex::new(Live {
                status,
                log: VecDeque::new(),
                players: Vec::new(),
                memory: 0,
                cpu: 0.0,
                ready_at: None,
                stopping_since: None,
                stdin: None,
                kill: false,
                restart: false,
            }),
            cancel_install: AtomicBool::new(false),
            notify,
        }
    }

    pub fn load(dir: PathBuf, notify: Notify) -> Result<Self> {
        let text = std::fs::read_to_string(dir.join(CONFIG_FILE))?;
        let config = serde_json::from_str(&text)
            .with_context(|| format!("{} is damaged", dir.join(CONFIG_FILE).display()))?;
        Ok(Self::new(dir, config, notify))
    }

    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    pub fn update_config(&self, change: impl FnOnce(&mut Config)) -> Result<()> {
        let mut config = lock(&self.config);
        let mut next = config.clone();
        change(&mut next);
        write_atomic(&self.dir.join(CONFIG_FILE), &serde_json::to_vec_pretty(&next)?)?;
        *config = next;
        Ok(())
    }

    /// Look at the live state. Keep the closure short: background threads wait on it.
    pub fn live<R>(&self, read: impl FnOnce(&Live) -> R) -> R {
        read(&lock(&self.live))
    }

    /// Change the live state and refresh the UI.
    pub(super) fn update<R>(&self, change: impl FnOnce(&mut Live) -> R) -> R {
        let result = change(&mut lock(&self.live));
        (self.notify)();
        result
    }

    pub fn status(&self) -> Status {
        self.live(|l| l.status.clone())
    }

    pub fn properties_path(&self) -> PathBuf {
        self.dir.join("server.properties")
    }

    pub fn properties(&self) -> Result<Properties> {
        Properties::load(&self.properties_path())
    }

    pub fn port(&self) -> u16 {
        self.properties()
            .ok()
            .and_then(|p| p.get("server-port")?.trim().parse().ok())
            .unwrap_or(25565)
    }
}

impl Live {
    pub fn push(&mut self, line: LogLine) {
        if self.log.len() >= MAX_LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.push(LogLine { level: Level::Note, time: String::new(), text: text.into() });
    }
}

/// Write a file so that a crash or power cut leaves either the old or the new
/// version, never half of one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut name = path.file_name().context("Bad file path")?.to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let save = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    save().with_context(|| format!("Couldn't save {}", path.display()))
}
