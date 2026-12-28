//! Setting a server up, and moving it to a newer version, on a background thread.

use std::sync::Arc;

use anyhow::{Context, Result, bail};

use super::catalog::{self, Log4j};
use super::net::{self, Checksum};
use super::paths::Paths;
use super::server::{Server, Status, Working, write_atomic};
use super::{backup, java, world};

pub const JAR: &str = "server.jar";
const LOG4J_FIX: &str = "log4j2-fix.xml";

/// First-time setup.
pub fn spawn(paths: Paths, server: Arc<Server>) {
    let Ok(work) = server.begin("Getting ready", |s| matches!(s, Status::NotInstalled(_))) else { return };
    server.update(|l| l.status = Status::Installing);
    std::thread::spawn(move || {
        let version = server.config().version;
        let status = match run(&paths, &server, &version, &work) {
            Ok(()) => Status::Stopped,
            Err(_) if work.cancelled() => Status::NotInstalled(None),
            Err(e) => Status::NotInstalled(Some(format!("{e:#}"))),
        };
        server.update(|l| l.status = status);
    });
}

/// Move to another Minecraft version, or a newer build of the same one. Backs up
/// first, because a world can't go back to an older version.
pub fn update(paths: Paths, server: Arc<Server>, version: String) -> Result<()> {
    let work = server.begin("Getting ready", Status::can_start)?;
    server.update(|l| l.status = Status::Installing);
    std::thread::spawn(move || {
        let result = backup::create(&server, backup::Kind::Update, &work)
            .context("Couldn't back up first")
            .and_then(|_| run(&paths, &server, &version, &work));
        backup::prune(&server);
        server.update(|l| {
            l.status = Status::Stopped;
            match result {
                Ok(()) => l.note(format!("Updated to {version}")),
                Err(_) if work.cancelled() => {}
                Err(e) => l.problem = Some(format!("The server wasn't updated. {e:#}")),
            }
        });
    });
    Ok(())
}

fn run(paths: &Paths, server: &Server, version: &str, work: &Working) -> Result<()> {
    let config = server.config();
    let cancel = &server.cancel;
    let first = !config.installed;
    let download = catalog::resolve(config.kind, version)?;

    let major = java::supported_major(download.java);
    java::install(paths, major, cancel, work.report(format!("Downloading Java {major}")))?;

    // Arguments the person added themselves stay.
    let mut jvm_args = config.jvm_args;
    jvm_args.retain(|a| !a.starts_with("-Dlog4j2.formatMsgNoLookups") && !a.starts_with("-Dlog4j.configurationFile"));
    if download.log4j != Log4j::Fixed {
        jvm_args.push("-Dlog4j2.formatMsgNoLookups=true".to_owned());
    }
    if let Log4j::Config { url, sha1 } = download.log4j {
        let sum = Checksum::Sha1(sha1.to_owned());
        net::download(url, &server.dir.join(LOG4J_FIX), Some(&sum), cancel, |_, _| {})
            .context("Couldn't get the security fix this old version needs")?;
        jvm_args.push(format!("-Dlog4j.configurationFile={LOG4J_FIX}"));
    }

    if let Some(source) = config.import_world.filter(|_| first) {
        let level = server.properties()?.get("level-name").unwrap_or("world").to_owned();
        world::import(&source, &server.dir.join(level), work.report("Copying your world".into()), cancel)
            .context("Couldn't copy the world")?;
        // If a later step fails, trying again shouldn't copy it twice.
        server.update_config(|c| c.import_world = None)?;
    }

    if config.eula_accepted {
        write_atomic(&server.dir.join("eula.txt"), b"eula=true\n")?;
    }

    // Fill in the settings people are likely to change before the first start.
    // The server adds the rest itself.
    if first && download.modern_properties {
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

    // Last, so that stopping before this point leaves an existing server as it was.
    let title = format!("Downloading {} {version}", config.kind.label());
    let jar = server.dir.join(JAR);
    net::download(&download.url, &jar, download.checksum.as_ref(), cancel, work.report(title))?;
    work.step("Finishing up");
    if !jar.is_file() {
        bail!("The download disappeared. An antivirus program may have removed it.");
    }
    server.update_config(|c| {
        c.version = version.to_owned();
        c.build = download.build;
        c.java = major;
        c.jvm_args = jvm_args;
        c.installed = true;
    })
}
