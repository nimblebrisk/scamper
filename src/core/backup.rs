//! Copies of a server that can be put back later. Each is an ordinary zip file in
//! the server's own folder, so it stays with the server if that's moved.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use super::server::{CONFIG_FILE, Config, Server, Status, Working, write_atomic};
use super::{alerts, paths, process, world};

const FOLDER: &str = "scamper-backups";
/// Where a restore gets ready, and keeps what it replaces until it's done.
const RESTORE: &str = ".scamper-restore";
/// Lists what a restore is about to move in.
const INCOMING: &str = "incoming.json";
const NAME_FORMAT: &str = "%Y-%m-%d %H.%M.%S";
/// How many to keep of the ones made before an update or a restore.
const KEEP_SAFETY: usize = 3;
/// Never fill the disk so far that a running server can't save.
const SPARE: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Asked for by the person, so never removed by itself.
    Manual,
    Automatic,
    /// Made just before an update.
    Update,
    /// Made just before restoring another backup.
    Restore,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Manual, Kind::Automatic, Kind::Update, Kind::Restore];

    /// How it's marked in the file name.
    fn mark(self) -> &'static str {
        match self {
            Kind::Manual => "manual",
            Kind::Automatic => "automatic",
            Kind::Update => "before update",
            Kind::Restore => "before restore",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub path: PathBuf,
    pub kind: Kind,
    pub made: DateTime<Local>,
    pub size: u64,
}

pub fn folder(server: &Server) -> PathBuf {
    server.dir.join(FOLDER)
}

/// Newest first.
pub fn list(server: &Server) -> Vec<Backup> {
    let Ok(entries) = fs::read_dir(folder(server)) else { return Vec::new() };
    let mut backups: Vec<Backup> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let name = path.file_stem()?.to_str()?.to_owned();
            if path.extension()? != "zip" {
                return None;
            }
            let meta = path.metadata().ok()?;
            let named = Kind::ALL.into_iter().find_map(|kind| {
                let time = name.strip_suffix(kind.mark())?.trim_end();
                let time = NaiveDateTime::parse_from_str(time, NAME_FORMAT).ok()?;
                Some((kind, Local.from_local_datetime(&time).earliest()?))
            });
            // Someone may have renamed it, or brought it from another computer.
            let (kind, made) = named.or_else(|| Some((Kind::Manual, meta.modified().ok()?.into())))?;
            Some(Backup { path, kind, made, size: meta.len() })
        })
        .collect();
    backups.sort_by_key(|b| std::cmp::Reverse(b.made));
    backups
}

/// Back up in the background. Players can carry on meanwhile.
pub fn start(server: &Arc<Server>, kind: Kind) -> Result<()> {
    let suits = |s: &Status| matches!(s, Status::Running | Status::Stopped | Status::Crashed(_));
    let work = server.begin("Backing up", suits)?;
    if kind == Kind::Automatic {
        server.update(|l| l.backup_tried = Some(Instant::now()));
    }
    run(server, kind, work);
    Ok(())
}

pub(super) fn run(server: &Arc<Server>, kind: Kind, work: Working) {
    let server = server.clone();
    std::thread::spawn(move || {
        let result = create(&server, kind, &work);
        let stopped = !matches!(server.status(), Status::Running | Status::Stopped | Status::Crashed(_));
        let Err(e) = result else { return prune(&server) };
        // Stopping the server interrupts a backup. That's no surprise to the person
        // who stopped it, unless they were counting on the backup.
        if work.cancelled() || (stopped && kind == Kind::Automatic) {
            return;
        }
        let why = format!("The backup didn't finish. {e:#}");
        alerts::problem(format!("Couldn't back up {}", server.config().name), &why);
        server.update(|l| l.problem = Some(why));
    });
}

/// Is it time for an automatic backup of this running server?
pub(super) fn is_due(server: &Server) -> bool {
    // If the last try failed, the next few seconds are unlikely to go better.
    const PAUSE: Duration = Duration::from_secs(30 * 60);
    let (free, ready) = server.live(|l| {
        let rested = l.backup_tried.is_none_or(|t| t.elapsed() > PAUSE);
        (l.played && l.job.is_none() && rested, l.ready_at)
    });
    let Some(ready) = ready.filter(|_| free) else { return false };
    // A new server's first backup can wait until there's something worth keeping,
    // or until it stops.
    let settled = ready.elapsed() > Duration::from_secs(20 * 60);
    is_old(server) && (settled || !list(server).is_empty())
}

/// Whether the schedule calls for another backup, if there's anything new to keep.
pub(super) fn is_old(server: &Server) -> bool {
    let hours = server.config().backup_hours;
    hours > 0
        && list(server).first().is_none_or(|last| {
            let age = Local::now().signed_duration_since(last.made);
            // A clock that was wrong could put the last one in the future.
            age.num_minutes() >= i64::from(hours) * 60 || age.num_minutes() < -60
        })
}

/// Files that a server makes again by itself, or that aren't part of it.
fn belongs(name: &str) -> bool {
    const LEFT_OUT: &[&str] = &[
        FOLDER, RESTORE, "scamper.pid", "logs", "crash-reports", "debug", "cache", "libraries", "versions", ".fabric",
        // Where many plugins put backups of their own.
        "backups",
    ];
    !LEFT_OUT.contains(&name) && !name.ends_with(".part") && !name.ends_with(".tmp")
}

/// Make a backup as part of a job.
pub(super) fn create(server: &Server, kind: Kind, work: &Working) -> Result<PathBuf> {
    let running = server.status() == Status::Running;
    if running {
        work.step("Saving the world");
        // Hold back further saves, so files don't change while they're copied.
        process::send(server, "save-off");
    }
    let result = saved(server, running, work).and_then(|()| write(server, kind, running, work));
    if running {
        process::send(server, "save-on");
    }
    let path = result?;
    server.update(|l| {
        l.backups_changed += 1;
        l.played = !l.players.is_empty();
        l.note("Backed up");
    });
    Ok(path)
}

/// Wait for a running server to write everything to disk.
fn saved(server: &Server, running: bool, work: &Working) -> Result<()> {
    if !running {
        return Ok(());
    }
    let before = server.live(|l| l.saves);
    process::send(server, "save-all flush");
    let deadline = Instant::now() + Duration::from_secs(180);
    while server.live(|l| l.saves) == before {
        check(server, running, work)?;
        if Instant::now() > deadline {
            bail!("The server took too long to save its world.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn check(server: &Server, running: bool, work: &Working) -> Result<()> {
    if work.cancelled() {
        bail!("Cancelled");
    }
    if running && server.live(|l| l.status != Status::Running) {
        bail!("The server stopped before it was done.");
    }
    Ok(())
}

fn write(server: &Server, kind: Kind, running: bool, work: &Working) -> Result<PathBuf> {
    let files = world::files_in(&server.dir, belongs)?;
    let total: u64 = files.iter().map(|f| f.size).sum();
    let folder = folder(server);
    fs::create_dir_all(&folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
    if free_space(&folder).is_some_and(|free| free < total + SPARE) {
        bail!("There isn't enough free disk space. It needs {}, with some to spare.", size_text(total));
    }

    // Names go down to the second, so wait for a free one rather than replace a backup.
    let mut time = Local::now();
    let path = loop {
        let path = folder.join(format!("{} {}.zip", time.format(NAME_FORMAT), kind.mark()));
        if !path.exists() {
            break path;
        }
        time += chrono::Duration::seconds(1);
    };
    let part = path.with_extension("zip.part");
    let mut skipped = Vec::new();
    let result = (|| {
        let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, File::create(&part)?)).set_auto_large_file();
        // World files are compressed already, so trying harder only costs time.
        let options = SimpleFileOptions::default().compression_level(Some(1));
        let mut report = work.report("Backing up".into());
        let mut done = 0;
        for file in &files {
            check(server, running, work)?;
            if file.is_lock() {
                continue;
            }
            let mut source = match File::open(&file.path) {
                Ok(source) => source,
                // Plugins come and go with files as they please, but worlds matter.
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(_) if running && !is_world_file(&file.name) => {
                    skipped.push(file.name.display().to_string());
                    continue;
                }
                Err(e) => return Err(e).with_context(|| format!("Couldn't read {}", file.path.display())),
            };
            let parts: Vec<_> = file.name.iter().map(|p| p.to_string_lossy()).collect();
            zip.start_file(parts.join("/"), options.large_file(file.size > 1 << 31))?;
            world::copy(&mut source, &mut zip, &server.cancel, |n| {
                done += n;
                report(done, Some(total));
            })
            .with_context(|| format!("Couldn't copy {}", file.path.display()))?;
        }
        check(server, running, work)?;
        let file = zip.finish()?.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&part, &path)?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    if !skipped.is_empty() {
        server.update(|l| l.note(format!("Not in the backup, because they were in use: {}", skipped.join(", "))));
    }
    Ok(path)
}

fn is_world_file(name: &Path) -> bool {
    name.extension().is_some_and(|e| ["mca", "mcc", "mcr", "dat", "nbt"].iter().any(|w| e == *w))
}

/// Remove backups Scamper made by itself, beyond the number to keep.
pub(super) fn prune(server: &Server) {
    let keep = server.config().backup_keep.max(1) as usize;
    let backups = list(server);
    let automatic = backups.iter().filter(|b| b.kind == Kind::Automatic).skip(keep);
    let safety = backups.iter().filter(|b| matches!(b.kind, Kind::Update | Kind::Restore)).skip(KEEP_SAFETY);
    for old in automatic.chain(safety) {
        let _ = fs::remove_file(&old.path);
    }
    server.update(|l| l.backups_changed += 1);
}

pub fn delete(server: &Server, backup: &Backup) -> Result<()> {
    paths::trash(&backup.path).context("Couldn't move the backup to the trash")?;
    server.update(|l| l.backups_changed += 1);
    Ok(())
}

/// Put a stopped server back to how it was, after backing up how it is now.
pub fn restore(server: &Arc<Server>, backup: PathBuf) -> Result<()> {
    let work = server.begin("Getting ready", Status::can_start)?;
    server.update(|l| l.status = Status::Installing);
    let server = server.clone();
    std::thread::spawn(move || {
        let result = create(&server, Kind::Restore, &work)
            .context("Couldn't back up the server as it is now")
            .and_then(|_| replace(&server, &backup, &work));
        // Not before now, or it could remove the one being restored.
        prune(&server);
        server.update(|l| {
            l.status = Status::Stopped;
            match result {
                Ok(()) => l.note("Restored from a backup"),
                Err(_) if work.cancelled() => {}
                Err(e) => l.problem = Some(format!("The backup wasn't restored, and nothing has changed. {e:#}")),
            }
        });
    });
    Ok(())
}

fn replace(server: &Server, backup: &Path, work: &Working) -> Result<()> {
    let area = server.dir.join(RESTORE);
    let _ = fs::remove_dir_all(&area);
    let fresh = area.join("new");
    fs::create_dir_all(&fresh)?;
    let result = (|| {
        let mut zip = ZipArchive::new(BufReader::new(File::open(backup)?)).map_err(|_| anyhow!("The backup is damaged."))?;
        let mut text = String::new();
        zip.by_name(CONFIG_FILE)
            .context("That zip file isn't a Scamper backup")?
            .take(1024 * 1024)
            .read_to_string(&mut text)?;
        let then: Config = serde_json::from_str(&text).context("The backup is damaged")?;
        world::unzip(&mut zip, Path::new(""), &fresh, work.report("Unpacking the backup".into()), &server.cancel)?;
        // Our own settings aren't swapped like the rest: that file marks this as a server.
        fs::remove_file(fresh.join(CONFIG_FILE))?;

        // From here it's only renaming, which is quick.
        work.step("Finishing up");
        let now = server.config();
        server.update_config(|c| {
            c.kind = then.kind;
            c.version = then.version;
            c.build = then.build;
            c.java = then.java;
            c.jvm_args = then.jvm_args;
        })?;
        swap(&server.dir, &area).inspect_err(|_| {
            let _ = server.update_config(|c| *c = now);
        })
    })();
    let _ = fs::remove_dir_all(&area);
    result
}

/// Trade the server's files for the ones in `area/new`, all or nothing.
fn swap(dir: &Path, area: &Path) -> Result<()> {
    let old = area.join("old");
    let result = (|| {
        fs::create_dir_all(&old)?;
        for name in names(dir)? {
            if name != CONFIG_FILE && belongs(&name) {
                move_patiently(&dir.join(&name), &old.join(&name))?;
            }
        }
        let incoming = names(&area.join("new"))?;
        write_atomic(&area.join(INCOMING), &serde_json::to_vec(&incoming)?)?;
        for name in incoming {
            move_patiently(&area.join("new").join(&name), &dir.join(&name))?;
        }
        // The moment it counts as done: `recover` only acts if `old` is there.
        move_patiently(&old, &area.join("replaced"))
    })();
    if result.is_err() {
        put_back(dir, area)?;
    }
    result
}

fn names(dir: &Path) -> Result<Vec<String>> {
    fs::read_dir(dir)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect()
}

/// On Windows, an antivirus or search program looking at a file briefly prevents moving it.
fn move_patiently(from: &Path, to: &Path) -> Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(_) if tries < 20 && cfg!(windows) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other.with_context(|| format!("Couldn't replace {}", from.display())),
        }
    }
}

/// Undo a swap that got interrupted, however far it was.
fn put_back(dir: &Path, area: &Path) -> Result<()> {
    let incoming: Vec<String> =
        fs::read(area.join(INCOMING)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    for name in incoming {
        // It has left the staging folder, so what's in the server's is the backup's copy.
        if !area.join("new").join(&name).exists() {
            move_patiently(&dir.join(&name), &area.join("new").join(&name))?;
        }
    }
    for name in names(&area.join("old"))? {
        move_patiently(&area.join("old").join(&name), &dir.join(&name))?;
    }
    Ok(())
}

/// Clean up after Scamper or the computer stopped in the middle of something.
pub fn recover(dir: &Path) -> Result<()> {
    let area = dir.join(RESTORE);
    if area.join("old").is_dir() {
        put_back(dir, &area).context("A backup was only partly restored, and undoing that failed")?;
    }
    let _ = fs::remove_dir_all(&area);
    for entry in fs::read_dir(dir.join(FOLDER)).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "part") {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Free space on the disk that has this folder, if the system says.
fn free_space(folder: &Path) -> Option<u64> {
    // Windows' full paths look different from the ones it lists disks by.
    let folder = if cfg!(windows) { std::path::absolute(folder) } else { folder.canonicalize() }.ok()?;
    let refresh = sysinfo::DiskRefreshKind::nothing().with_storage();
    let disks = sysinfo::Disks::new_with_refreshed_list_specifics(refresh).ok()?;
    disks
        .iter()
        .filter(|d| folder.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())
        .map(|d| d.available_space())
}

pub fn size_text(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        mb if mb < 1.0 => "under 1 MB".into(),
        mb if mb < 1000.0 => format!("{mb:.0} MB"),
        mb => format!("{:.1} GB", mb / 1000.0),
    }
}
