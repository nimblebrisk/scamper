//! One server: its folder, its saved configuration and its live state.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::catalog::Kind;
use super::log::{Level, LogLine};
use super::properties::Properties;
use super::sharing::Router;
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
    /// Which release of Paper or Fabric is installed, if known.
    #[serde(default)]
    pub build: Option<String>,
    /// How often to back up by itself while people play. 0 means never.
    #[serde(default = "daily")]
    pub backup_hours: u32,
    /// How many automatic backups to keep.
    #[serde(default = "five")]
    pub backup_keep: u32,
    #[serde(default)]
    pub restart_after_crash: bool,
    /// Ask the router to let friends in from the internet.
    #[serde(default)]
    pub open_router: bool,
    /// Where friends elsewhere can join, if the person got an address from a service.
    #[serde(default)]
    pub public_address: String,
    /// A world to copy in during setup.
    #[serde(default)]
    pub import_world: Option<PathBuf>,
}

fn daily() -> u32 {
    24
}
fn five() -> u32 {
    5
}

impl Config {
    pub fn new(name: impl Into<String>, kind: Kind, version: impl Into<String>, memory_mb: u32) -> Self {
        Self {
            name: name.into(),
            kind,
            version: version.into(),
            memory_mb,
            eula_accepted: false,
            installed: false,
            java: 0,
            jvm_args: Vec::new(),
            build: None,
            backup_hours: daily(),
            backup_keep: five(),
            restart_after_crash: false,
            open_router: false,
            public_address: String::new(),
            import_world: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Setup hasn't finished; holds the reason if it failed.
    NotInstalled(Option<String>),
    /// Its files are being replaced: first setup, an update or a restore. The job says how far.
    Installing,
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

/// Something slow being done to a server's files.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub step: String,
    pub progress: Option<f32>,
}

pub struct Live {
    pub status: Status,
    /// While this is set, nothing else may start.
    pub job: Option<Job>,
    /// Why the last job failed, until the person has seen it.
    pub problem: Option<String>,
    pub router: Router,
    /// When it will start again by itself after a crash.
    pub restart_at: Option<Instant>,
    /// Goes up when backups are added or removed.
    pub backups_changed: u64,
    /// Someone has played since the last backup.
    pub(super) played: bool,
    /// Don't back up when it stops: the computer may be shutting down.
    pub(super) hurry: bool,
    /// When an automatic backup was last attempted.
    pub(super) backup_tried: Option<Instant>,
    /// How many times the server has said it finished saving.
    pub(super) saves: u64,
    /// Times of recent crashes.
    pub(super) crashes: Vec<Instant>,
    /// The last one was after it was ready, so it isn't simply set up wrong.
    pub(super) crashed_while_running: bool,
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
    /// Tells the current job to give up.
    pub(super) cancel: AtomicBool,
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
                job: None,
                problem: None,
                router: Router::Off,
                restart_at: None,
                backups_changed: 0,
                played: false,
                hurry: false,
                backup_tried: None,
                saves: 0,
                crashes: Vec::new(),
                crashed_while_running: false,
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
            cancel: AtomicBool::new(false),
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

    /// Claim the server for a job. Fails if there already is one, or if the status
    /// doesn't suit it.
    pub(super) fn begin(self: &Arc<Self>, step: &str, suits: impl FnOnce(&Status) -> bool) -> Result<Working> {
        self.update(|l| {
            if let Some(job) = &l.job {
                bail!("The server is busy: {}", job.step);
            }
            if !suits(&l.status) {
                bail!("The server can't do that right now");
            }
            Ok(self.occupy(l, step))
        })
    }

    /// `begin`, for when the live state is already locked. Don't drop the result
    /// until it's unlocked.
    pub(super) fn occupy(self: &Arc<Self>, l: &mut Live, step: &str) -> Working {
        l.job = Some(Job { step: step.to_owned(), progress: None });
        l.problem = None;
        l.restart_at = None;
        self.cancel.store(false, Ordering::Relaxed);
        Working(self.clone())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn dismiss_problem(&self) {
        self.update(|l| l.problem = None);
    }

    pub fn cancel_restart(&self) {
        self.update(|l| l.restart_at = None);
    }

    /// Whether quitting now would interrupt something.
    pub fn is_busy(&self) -> bool {
        self.live(|l| l.status.is_live() || l.job.is_some() || matches!(l.router, Router::Working | Router::Open(_)))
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

/// A job in progress. The server is free again once this is dropped.
pub(super) struct Working(Arc<Server>);

impl Working {
    pub fn step(&self, name: &str) {
        self.set(name, None);
    }

    fn set(&self, name: &str, progress: Option<f32>) {
        self.0.update(|l| l.job = Some(Job { step: name.to_owned(), progress }));
    }

    pub fn cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::Relaxed)
    }

    /// For passing to whatever does the work. Redraws only when the bar would
    /// visibly move, not on every packet.
    pub fn report(&self, name: String) -> impl FnMut(u64, Option<u64>) {
        let mut shown = -1.0f32;
        move |done, total| {
            let progress = total.filter(|t| *t > 0).map(|t| (done as f64 / t as f64).min(1.0) as f32);
            let now = progress.unwrap_or(0.0);
            if now - shown >= 0.005 || (now >= 1.0 && shown < 1.0) {
                shown = now;
                self.set(&name, progress);
            }
        }
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        self.0.update(|l| l.job = None);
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
