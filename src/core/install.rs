//! First-time setup of a server, on a background thread.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Context, Result};

use super::catalog::{self, Log4j};
use super::net::{self, Checksum};
use super::paths::Paths;
use super::server::{Server, Status};
use super::{java, server::write_atomic};

pub const JAR: &str = "server.jar";

pub fn spawn(paths: Paths, server: Arc<Server>) {
    server.cancel_install.store(false, Ordering::Relaxed);
    server.update(|l| l.status = step("Getting ready", None));
    std::thread::spawn(move || {
        let status = match run(&paths, &server) {
            Ok(()) => Status::Stopped,
            Err(_) if server.cancel_install.load(Ordering::Relaxed) => Status::NotInstalled(None),
            Err(e) => Status::NotInstalled(Some(format!("{e:#}"))),
        };
        server.update(|l| l.status = status);
    });
}

fn step(name: &str, progress: Option<f32>) -> Status {
    Status::Installing { step: name.to_owned(), progress }
}

fn run(paths: &Paths, server: &Server) -> Result<()> {
    let config = server.config();
    let cancel = &server.cancel_install;
    let download = catalog::resolve(config.kind, &config.version)?;

    // Redraw only when the bar would visibly move, not on every packet.
    let report = |name: String| {
        let mut shown = -1.0f32;
        move |done: u64, total: Option<u64>| {
            let progress = total.filter(|t| *t > 0).map(|t| (done as f32 / t as f32).min(1.0));
            let now = progress.unwrap_or(0.0);
            if now - shown >= 0.005 || (now >= 1.0 && shown < 1.0) {
                shown = now;
                server.update(|l| l.status = step(&name, progress));
            }
        }
    };

    let major = java::supported_major(download.java);
    java::install(paths, major, cancel, report(format!("Downloading Java {major}")))?;

    let title = format!("Downloading {} {}", config.kind.label(), config.version);
    let jar = server.dir.join(JAR);
    net::download(&download.url, &jar, download.checksum.as_ref(), cancel, report(title))?;

    server.update(|l| l.status = step("Finishing up", None));
    let mut jvm_args = Vec::new();
    if download.log4j != Log4j::Fixed {
        jvm_args.push("-Dlog4j2.formatMsgNoLookups=true".to_owned());
    }
    if let Log4j::Config { url, sha1 } = download.log4j {
        let file = "log4j2-fix.xml";
        let sum = Checksum::Sha1(sha1.to_owned());
        net::download(url, &server.dir.join(file), Some(&sum), cancel, |_, _| {})
            .context("Couldn't get the security fix this old version needs")?;
        jvm_args.push(format!("-Dlog4j.configurationFile={file}"));
    }

    if config.eula_accepted {
        write_atomic(&server.dir.join("eula.txt"), b"eula=true\n")?;
    }

    // Fill in the settings people are likely to change before the first start.
    // The server adds the rest itself.
    if download.modern_properties {
        let mut properties = server.properties()?;
        for (key, value) in [
            ("gamemode", "survival"),
            ("difficulty", "normal"),
            ("hardcore", "false"),
            ("max-players", "20"),
            ("white-list", "false"),
            ("online-mode", "true"),
            ("view-distance", "10"),
            ("level-seed", ""),
        ] {
            if !properties.has(key) {
                properties.set(key, value);
            }
        }
        properties.save(&server.properties_path())?;
    }
    if let Some((folder, _)) = config.kind.addons() {
        std::fs::create_dir_all(server.dir.join(folder))?;
    }

    server.update_config(|c| {
        c.java = major;
        c.jvm_args = jvm_args;
        c.installed = true;
    })
}
