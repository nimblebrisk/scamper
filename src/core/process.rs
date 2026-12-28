//! Starting, watching and stopping the actual Minecraft server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, Signal, System, UpdateKind};

use super::log::{self, Event, Level, LogLine};
use super::paths::Paths;
use super::server::{Server, Status, write_atomic};
use super::sharing::{self, Router};
use super::{alerts, awake, backup, install, java};

const PID_FILE: &str = "scamper.pid";

/// Start the server on a background thread. Problems show up as `Status::Crashed`.
pub fn start(paths: Paths, server: Arc<Server>) {
    let started = server.update(|l| {
        if !l.status.can_start() || l.job.is_some() {
            return false;
        }
        l.status = Status::Starting;
        l.problem = None;
        l.restart_at = None;
        l.log.clear();
        l.players.clear();
        l.memory = 0;
        l.cpu = 0.0;
        l.ready_at = None;
        l.stopping_since = None;
        l.kill = false;
        l.restart = false;
        l.hurry = false;
        true
    });
    if !started {
        return;
    }
    alerts::ask();
    std::thread::spawn(move || {
        if !server.dir.join(install::JAR).is_file() {
            let _ = server.update_config(|c| c.installed = false);
            let why = "The server's program file is missing.".to_owned();
            server.update(|l| l.status = Status::NotInstalled(Some(why)));
            return;
        }
        match launch(&paths, &server) {
            Ok(child) => {
                let _awake = awake::guard();
                supervise(&server, child);
            }
            Err(e) => server.update(|l| {
                l.note(format!("{e:#}"));
                l.status = Status::Crashed(format!("{e:#}"));
            }),
        }
        let restart = server.update(|l| {
            let restart = std::mem::take(&mut l.restart) && l.status == Status::Stopped;
            l.stopping_since = None;
            restart
        });
        if restart || wait_to_retry(&server) {
            // A backup that was under way needs a moment to notice.
            while server.live(|l| l.job.is_some()) {
                std::thread::sleep(Duration::from_millis(20));
            }
            start(paths, server);
        }
    });
}

/// After a crash, wait a little, then say whether to start again. The person can
/// call it off by clearing `restart_at`, as does anything else they do meanwhile.
fn wait_to_retry(server: &Server) -> bool {
    const WAIT: Duration = Duration::from_secs(10);
    /// Any more than this in a quarter of an hour, and trying again won't help.
    const TRIES: usize = 3;
    if !server.config().restart_after_crash {
        return false;
    }
    let at = Instant::now() + WAIT;
    let planned = server.update(|l| {
        l.crashes.retain(|t| t.elapsed() < Duration::from_secs(15 * 60));
        // Starting with a clean slate matters less than not looping forever.
        let plan = l.crashed_while_running && l.crashes.len() <= TRIES;
        if plan {
            l.restart_at = Some(at);
        }
        plan
    });
    while planned && server.live(|l| l.restart_at == Some(at)) {
        if Instant::now() >= at {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn launch(paths: &Paths, server: &Arc<Server>) -> Result<Child> {
    let config = server.config();
    let port = server.port();
    let local = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    if TcpStream::connect_timeout(&local, Duration::from_millis(250)).is_ok() {
        bail!("Another program is already using port {port}. Stop it, or change this server's port in Settings.");
    }
    let java = match java::find(paths, config.java) {
        Some(java) => java,
        // Someone cleaned out the Java folder. Quietly fetch it again.
        None => {
            server.update(|l| l.note(format!("Downloading Java {}", config.java)));
            java::install(paths, config.java, &server.cancel, |_, _| {})?
        }
    };

    let mut command = Command::new(&java);
    command
        .current_dir(&server.dir)
        .arg(format!("-Xms{}M", config.memory_mb.min(512)))
        .arg(format!("-Xmx{}M", config.memory_mb))
        // Lets us recognise this process if Scamper restarts.
        .arg(marker(server))
        .args([
            "-Dfile.encoding=UTF-8",
            "-Dstdout.encoding=UTF-8",
            "-Dstderr.encoding=UTF-8",
            "-Dterminal.jline=false",
            "-Dterminal.ansi=false",
        ])
        .args(&config.jvm_args)
        .args(["-jar", install::JAR, "nogui"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().context("Couldn't start Java")?;
    let _ = write_atomic(&server.dir.join(PID_FILE), child.id().to_string().as_bytes());
    let stdin = child.stdin.take();
    server.update(|l| l.stdin = stdin);
    Ok(child)
}

fn marker(server: &Server) -> String {
    format!("-Dscamper.server={}", server.id)
}

/// Watch a running server until it exits.
fn supervise(server: &Arc<Server>, mut child: Child) {
    let readers: Vec<_> = [
        child.stdout.take().map(|s| (Box::new(s) as Box<dyn Read + Send>, Level::Info)),
        child.stderr.take().map(|s| (Box::new(s) as Box<dyn Read + Send>, Level::Warn)),
    ]
    .into_iter()
    .flatten()
    .map(|(stream, level)| {
        let server = server.clone();
        std::thread::spawn(move || read_output(&server, stream, level))
    })
    .collect();

    let mut stats = Stats::new(child.id());
    let mut last_stats: Option<Instant> = None;
    let mut last_check = Instant::now();
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if server.live(|l| l.kill) {
            let _ = child.kill();
        }
        if last_stats.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
            last_stats = Some(Instant::now());
            if let Some((memory, cpu)) = stats.sample() {
                server.update(|l| (l.memory, l.cpu) = (memory, cpu));
            }
        }
        if last_check.elapsed() >= Duration::from_secs(10) {
            last_check = Instant::now();
            if backup::is_due(server) {
                let _ = backup::start(server, backup::Kind::Automatic);
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    };

    // Let the last lines arrive, since they usually explain a crash. Don't wait
    // forever: another program may have inherited the pipe.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && !readers.iter().all(|r| r.is_finished()) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(server.dir.join(PID_FILE));

    let old = backup::is_old(server);
    let (crash, work) = server.update(|l| {
        let clean = exit.is_some_and(|s| s.success());
        let asked = l.status == Status::Stopping;
        let was_ready = l.ready_at.is_some();
        let known = log::diagnose(l.log.iter().map(|line| line.text.as_str()));
        l.status = if asked || (clean && was_ready) {
            Status::Stopped
        } else {
            Status::Crashed(match (known, exit.and_then(|s| s.code())) {
                (Some(why), _) => why.to_owned(),
                (None, Some(code)) if code != 0 => {
                    format!("The server stopped unexpectedly (code {code}). The console may say why.")
                }
                // Something outside ended it, so there's no code.
                _ if was_ready => "The server stopped unexpectedly. The console may say why.".to_owned(),
                _ => "The server stopped before it was ready. The console may say why.".to_owned(),
            })
        };
        l.stdin = None;
        l.players.clear();
        l.memory = 0;
        l.cpu = 0.0;
        l.ready_at = None;
        l.router = Router::Off;
        l.note("Server stopped");
        let Status::Crashed(why) = &l.status else {
            l.crashed_while_running = false;
            // Short games would otherwise never be backed up. Claim the server now,
            // so nothing sees it as finished before the backup starts.
            let wanted = old && l.played && l.job.is_none() && !(l.kill || l.restart || l.hurry);
            return (None, wanted.then(|| server.occupy(l, "Backing up")));
        };
        l.crashed_while_running = was_ready;
        l.crashes.push(Instant::now());
        (Some(why.clone()), None)
    });
    if let Some(work) = work {
        backup::run(server, backup::Kind::Automatic, work);
    }
    if let Some(why) = crash {
        alerts::problem(format!("{} stopped", server.config().name), &why);
    }
}

/// `level` is for lines that don't say how serious they are.
fn read_output(server: &Arc<Server>, stream: Box<dyn Read + Send>, mut level: Level) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = log::parse(&String::from_utf8_lossy(&buf), level);
        level = line.level;
        if line.text.is_empty() {
            continue;
        }
        let event = log::event(&line);
        let ready = event == Some(Event::Ready);
        if let Some(Event::Joined(name)) = &event {
            alerts::joined(name, &server.config().name);
        }
        server.update(|l| {
            l.push(line);
            match event {
                Some(Event::Ready) if l.status == Status::Starting => {
                    l.status = Status::Running;
                    l.ready_at = Some(Instant::now());
                }
                Some(Event::Joined(name)) if !l.players.contains(&name) => {
                    l.players.push(name);
                    l.played = true;
                }
                Some(Event::Saved) => l.saves += 1,
                Some(Event::Left(name)) => l.players.retain(|p| *p != name),
                _ => {}
            }
        });
        if ready && server.config().open_router {
            sharing::open_router(server.clone());
        }
    }
}

/// Type a command into the server's console.
pub fn command(server: &Server, text: &str) {
    let text = text.trim().trim_start_matches('/').replace(['\n', '\r'], " ");
    if text.is_empty() {
        return;
    }
    // Typing `stop` is the same as pressing Stop, not a crash.
    let stopping = text.eq_ignore_ascii_case("stop");
    server.update(|l| {
        let Some(stdin) = l.stdin.as_mut() else { return };
        if writeln!(stdin, "{text}").and_then(|()| stdin.flush()).is_err() {
            l.note("The server isn't accepting commands");
            return;
        }
        l.push(LogLine { level: Level::Command, time: String::new(), text });
        if stopping {
            l.status = Status::Stopping;
            l.stopping_since = Some(Instant::now());
        }
    });
}

/// Like `command`, for things Scamper does itself. Says nothing if it fails.
pub(super) fn send(server: &Server, text: &str) {
    server.update(|l| {
        if let Some(stdin) = l.stdin.as_mut() {
            let _ = writeln!(stdin, "{text}").and_then(|()| stdin.flush());
        }
    });
}

/// Ask the server to save the world and exit.
pub fn stop(server: &Server) {
    if matches!(server.status(), Status::Starting | Status::Running) {
        command(server, "stop");
    }
}

pub fn restart(server: &Server) {
    server.update(|l| l.restart = true);
    stop(server);
}

/// End the process immediately. Anything since the last save is lost.
pub fn kill(server: &Server) {
    server.update(|l| {
        if l.status.is_live() {
            l.status = Status::Stopping;
            l.restart = false;
            l.kill = true;
        }
    });
}

struct Stats {
    system: Option<System>,
    pid: Pid,
    cores: f32,
}

impl Stats {
    fn new(pid: u32) -> Self {
        Self {
            system: System::new_with_specifics(RefreshKind::nothing()).ok(),
            pid: Pid::from_u32(pid),
            cores: std::thread::available_parallelism().map_or(1.0, |n| n.get() as f32),
        }
    }

    fn sample(&mut self) -> Option<(u64, f32)> {
        let system = self.system.as_mut()?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[self.pid]),
            true,
            ProcessRefreshKind::nothing().with_memory().with_cpu(),
        );
        let process = system.process(self.pid)?;
        Some((process.memory(), process.cpu_usage() / self.cores))
    }
}

pub fn total_memory_mb() -> u32 {
    System::new_with_specifics(RefreshKind::nothing())
        .ok()
        .map(|mut system| {
            system.refresh_memory();
            (system.total_memory() / 1024 / 1024) as u32
        })
        .filter(|mb| *mb > 0)
        .unwrap_or(4096)
}

fn with_leftover<R>(server: &Server, pid: u32, f: impl FnOnce(&sysinfo::Process) -> R) -> Option<R> {
    let mut system = System::new_with_specifics(RefreshKind::nothing()).ok()?;
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    let marker = marker(server);
    // Process IDs get reused, so make sure it really is ours.
    let process = system.process(pid)?;
    process.cmd().iter().any(|arg| *arg == *marker).then(|| f(process))
}

/// Is this server still running from a Scamper that crashed or was killed?
pub fn find_leftover(server: &Server) -> Option<u32> {
    let file = server.dir.join(PID_FILE);
    let pid = read_pid(&file)?;
    if with_leftover(server, pid, |_| ()).is_some() {
        return Some(pid);
    }
    let _ = std::fs::remove_file(file);
    None
}

fn read_pid(file: &Path) -> Option<u32> {
    std::fs::read_to_string(file).ok()?.trim().parse().ok()
}

/// Shut down a leftover server. On Linux and macOS it saves the world first;
/// Windows has no way to ask a program without a window to do that.
pub fn stop_leftover(server: Arc<Server>, pid: u32) {
    server.update(|l| l.status = Status::Stopping);
    std::thread::spawn(move || {
        with_leftover(&server, pid, |p| p.kill_with(Signal::Term).unwrap_or_else(|| p.kill()));
        let deadline = Instant::now() + Duration::from_secs(60);
        while with_leftover(&server, pid, |_| ()).is_some() {
            if Instant::now() > deadline {
                server.update(|l| l.status = Status::Detached(pid));
                return;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let _ = std::fs::remove_file(server.dir.join(PID_FILE));
        server.update(|l| l.status = Status::Stopped);
    });
}
