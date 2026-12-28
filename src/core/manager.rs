//! The list of servers, and everything the UI can ask to be done with them.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use super::catalog::Kind;
use super::paths::{self, Paths};
use super::properties::Properties;
use super::server::{CONFIG_FILE, Config, Server, Status};
use super::{Notify, backup, install, process};

pub struct Manager {
    pub paths: Paths,
    pub servers: Vec<Arc<Server>>,
    /// Folders that look like servers but couldn't be opened.
    pub problems: Vec<String>,
    pub total_memory_mb: u32,
    notify: Notify,
}

pub struct NewServer {
    pub name: String,
    pub kind: Kind,
    pub version: String,
    pub memory_mb: u32,
    pub eula_accepted: bool,
    /// For a new world. Empty means a random one.
    pub seed: String,
    /// A folder or zip file with a world to use instead.
    pub world: Option<PathBuf>,
}

impl Manager {
    pub fn open(paths: Paths, notify: Notify) -> Result<Self> {
        let folder = paths.servers();
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("Couldn't create {}", folder.display()))?;
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&folder)?
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.join(CONFIG_FILE).is_file())
            .collect();
        dirs.sort();

        let mut servers = Vec::new();
        let mut problems = Vec::new();
        for dir in dirs {
            if let Err(e) = backup::recover(&dir) {
                problems.push(format!("{}: {e:#}", dir.display()));
            }
            match Server::load(dir, notify.clone()) {
                Ok(server) => {
                    if let Some(pid) = process::find_leftover(&server) {
                        server.update(|l| l.status = Status::Detached(pid));
                    }
                    servers.push(Arc::new(server));
                }
                Err(e) => problems.push(format!("{e:#}")),
            }
        }
        servers.sort_by_key(|s| s.config().name.to_lowercase());
        Ok(Self { paths, servers, problems, total_memory_mb: process::total_memory_mb(), notify })
    }

    /// Create the folder and start downloading. Returns the new server's id.
    pub fn create(&mut self, new: NewServer) -> Result<String> {
        let name = new.name.trim();
        if name.is_empty() {
            bail!("Give the server a name");
        }
        if !new.eula_accepted {
            bail!("Minecraft's EULA has to be accepted first");
        }
        let id = self.unused_id(name);
        let dir = self.paths.servers().join(&id);
        let port = self.unused_port();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Couldn't create {}", dir.display()))?;

        let mut properties = Properties::default();
        properties.set("motd", name);
        properties.set("server-port", port.to_string());
        if !new.seed.trim().is_empty() && new.world.is_none() {
            properties.set("level-seed", new.seed.trim());
        }
        properties.save(&dir.join("server.properties"))?;

        let config = Config {
            eula_accepted: new.eula_accepted,
            import_world: new.world,
            ..Config::new(name, new.kind, new.version, new.memory_mb)
        };
        let server = Arc::new(Server::new(dir, config, self.notify.clone()));
        server.update_config(|_| {})?;
        self.servers.push(server.clone());
        self.servers.sort_by_key(|s| s.config().name.to_lowercase());
        self.install(&server);
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Server>> {
        self.servers.iter().find(|s| s.id == id)
    }

    pub fn install(&self, server: &Arc<Server>) {
        install::spawn(self.paths.clone(), server.clone());
    }

    pub fn update(&self, server: &Arc<Server>, version: String) -> Result<()> {
        install::update(self.paths.clone(), server.clone(), version)
    }

    pub fn start(&self, server: &Arc<Server>) {
        process::start(self.paths.clone(), server.clone());
    }

    /// Move a server, its worlds and its backups to the system's trash.
    pub fn delete(&mut self, id: &str) -> Result<()> {
        let server = self.get(id).context("That server no longer exists")?;
        if !matches!(
            server.status(),
            Status::Stopped | Status::Crashed(_) | Status::NotInstalled(_)
        ) {
            bail!("Stop the server before deleting it");
        }
        if let Some(job) = server.live(|l| l.job.clone()) {
            bail!("The server is busy: {}", job.step);
        }
        server.cancel_restart();
        paths::trash(&server.dir).context("Couldn't move the server to the trash")?;
        self.servers.retain(|s| s.id != id);
        Ok(())
    }

    /// Ask every running server to save and stop, and drop unfinished jobs.
    pub fn stop_all(&self) {
        for server in &self.servers {
            server.update(|l| (l.restart, l.restart_at) = (false, None));
            server.cancel();
            process::stop(server);
        }
    }

    /// Skip backups that would start when servers stop. Call it before `stop_all`,
    /// which cancels any already under way.
    pub fn hurry(&self) {
        self.servers.iter().for_each(|s| s.update(|l| l.hurry = true));
    }

    pub fn live_count(&self) -> usize {
        self.servers.iter().filter(|s| s.live(|l| l.status.is_live())).count()
    }

    /// Servers that quitting now would interrupt, including ones being backed up.
    pub fn busy_count(&self) -> usize {
        self.servers.iter().filter(|s| s.is_busy()).count()
    }

    fn unused_port(&self) -> u16 {
        let used: HashSet<u16> = self.servers.iter().map(|s| s.port()).collect();
        (25565..).find(|p| !used.contains(p)).unwrap_or(25565)
    }

    fn unused_id(&self, name: &str) -> String {
        let base = slug(name);
        let folder = self.paths.servers();
        std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|id| !folder.join(id).exists())
            .unwrap_or(base)
    }
}

/// A folder name that is safe on Windows, macOS and Linux.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let slug = out.trim_matches('-');
    let device = slug.len() == 4
        && (slug.starts_with("com") || slug.starts_with("lpt"))
        && slug.ends_with(|c: char| c.is_ascii_digit());
    match slug {
        "" => "server".to_owned(),
        // Windows refuses to create folders with these names.
        "con" | "prn" | "aux" | "nul" => format!("{slug}-server"),
        _ if device => format!("{slug}-server"),
        _ => slug.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn folder_names_are_safe_everywhere() {
        assert_eq!(slug("Friends & Family SMP!"), "friends-family-smp");
        assert_eq!(slug("../../etc"), "etc");
        assert_eq!(slug("世界"), "server");
        assert_eq!(slug("CON"), "con-server");
        assert_eq!(slug("com1"), "com1-server");
        assert!(slug(&"long ".repeat(50)).len() <= 40);
    }
}
