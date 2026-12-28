//! Finding, installing and updating plugins and mods from modrinth.com.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::json;
use sha1::Digest;

use super::catalog::Kind;
use super::net::{self, Checksum};
use super::server::Server;
use super::{paths, world};

const API: &str = "https://api.modrinth.com/v2";
/// Added to a file's name to keep the server from loading it.
const OFF: &str = ".disabled";

/// Something that can be installed.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Project {
    #[serde(alias = "project_id")]
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
}

impl Project {
    pub fn page(&self) -> String {
        format!("https://modrinth.com/project/{}", self.slug)
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Release {
    id: String,
    project_id: String,
    version_number: String,
    version_type: String,
    files: Vec<Download>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
}

#[derive(Clone, Debug, Deserialize)]
struct Download {
    url: String,
    filename: String,
    primary: bool,
    hashes: Hashes,
}

#[derive(Clone, Debug, Deserialize)]
struct Hashes {
    sha512: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Dependency {
    project_id: Option<String>,
    version_id: Option<String>,
    dependency_type: String,
}

/// A file in the server's plugins or mods folder.
#[derive(Clone, Debug)]
pub struct Installed {
    pub path: PathBuf,
    pub on: bool,
    /// What Modrinth knows about it, if it's from there.
    pub known: Option<Known>,
}

#[derive(Clone, Debug)]
pub struct Known {
    pub project: String,
    pub title: String,
    pub version: String,
    newer: Option<Release>,
}

impl Known {
    pub fn newer(&self) -> Option<&str> {
        self.newer.as_ref().map(|r| r.version_number.as_str())
    }
}

impl Installed {
    pub fn title(&self) -> String {
        match &self.known {
            Some(known) => known.title.clone(),
            None => {
                let name = self.path.file_name().unwrap_or_default().to_string_lossy();
                name.trim_end_matches(OFF).trim_end_matches(".jar").to_owned()
            }
        }
    }
}

/// What the server can load, in Modrinth's words.
fn loaders(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Vanilla => &[],
        Kind::Paper => &["paper", "spigot", "bukkit"],
        Kind::Fabric => &["fabric"],
    }
}

fn folder(server: &Server) -> Result<PathBuf> {
    let (folder, _) = server.config().kind.addons().context("Vanilla servers can't use plugins or mods")?;
    Ok(server.dir.join(folder))
}

/// The most popular ones first if `text` is empty.
pub fn search(kind: Kind, version: &str, text: &str) -> Result<Vec<Project>> {
    #[derive(Deserialize)]
    struct Found {
        hits: Vec<Project>,
    }
    let sort = |prefix: &str, all: &[&str]| all.iter().map(|x| format!("{prefix}:{x}")).collect::<Vec<_>>();
    let facets = json!([
        [if kind == Kind::Paper { "project_type:plugin" } else { "project_type:mod" }],
        sort("categories", loaders(kind)),
        [format!("versions:{version}")],
        ["server_side:required", "server_side:optional"],
    ]);
    let text = text.trim();
    let found: Found = net::get_json(
        &format!("{API}/search"),
        &[
            ("query", text),
            ("facets", &facets.to_string()),
            ("index", if text.is_empty() { "downloads" } else { "relevance" }),
            ("limit", "30"),
        ],
    )?;
    Ok(found.hits)
}

/// What's in the folder, without looking anything up.
pub fn files(server: &Server) -> Vec<Installed> {
    let Some(entries) = folder(server).ok().and_then(|f| std::fs::read_dir(f).ok()) else { return Vec::new() };
    let mut all: Vec<Installed> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let name = path.file_name()?.to_str()?.to_lowercase();
            let on = name.ends_with(".jar");
            ((on || name.ends_with(".jar.disabled")) && path.is_file()).then_some(Installed { path, on, known: None })
        })
        .collect();
    all.sort_by_key(|i| i.title().to_lowercase());
    all
}

/// What's in the folder, with names, versions and updates from Modrinth. It's sent
/// each file's fingerprint, not the file.
pub fn look_up(server: &Server) -> Result<Vec<Installed>> {
    let config = server.config();
    let mut all = files(server);
    let mut hashes = Vec::new();
    for item in &all {
        hashes.push(fingerprint(&item.path)?);
    }
    if all.is_empty() {
        return Ok(all);
    }
    let known: HashMap<String, Release> =
        net::post_json(&format!("{API}/version_files"), &json!({ "hashes": hashes, "algorithm": "sha512" }))?;
    if known.is_empty() {
        return Ok(all);
    }
    let mut newest: HashMap<String, Release> = net::post_json(
        &format!("{API}/version_files/update"),
        &json!({
            "hashes": known.keys().collect::<Vec<_>>(),
            "algorithm": "sha512",
            "loaders": loaders(config.kind),
            "game_versions": [config.version],
        }),
    )?;
    let ids: HashSet<&str> = known.values().map(|r| r.project_id.as_str()).collect();
    let ids = serde_json::to_string(&ids)?;
    let projects: Vec<Project> = net::get_json(&format!("{API}/projects"), &[("ids", &ids)])?;
    let titles: HashMap<String, String> = projects.into_iter().map(|p| (p.id, p.title)).collect();

    for (item, hash) in all.iter_mut().zip(&hashes) {
        let Some(release) = known.get(hash) else { continue };
        item.known = Some(Known {
            title: titles.get(&release.project_id).cloned().unwrap_or_else(|| item.title()),
            project: release.project_id.clone(),
            version: release.version_number.clone(),
            newer: newest.remove(hash).filter(|n| n.id != release.id),
        });
    }
    all.sort_by_key(|i| i.title().to_lowercase());
    Ok(all)
}

fn fingerprint(path: &Path) -> Result<String> {
    struct Hasher(sha2::Sha512);
    impl std::io::Write for Hasher {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.update(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hasher = Hasher(sha2::Sha512::new());
    let mut file = File::open(path).with_context(|| format!("Couldn't read {}", path.display()))?;
    world::copy(&mut file, &mut hasher, &AtomicBool::new(false), |_| {})?;
    Ok(net::hex(&hasher.0.finalize()))
}

/// Install something along with whatever it can't work without. Returns the names
/// of the files added.
pub fn install(server: &Server, project: &str) -> Result<Vec<String>> {
    let folder = folder(server)?;
    let config = server.config();
    // If Modrinth can't say what's here already, the worst case is a second copy
    // of something, which the check on file names below mostly prevents.
    let mut have: HashSet<String> =
        look_up(server).unwrap_or_default().into_iter().filter_map(|i| Some(i.known?.project)).collect();
    let mut wanted: Vec<(Option<String>, Option<String>)> = vec![(Some(project.to_owned()), None)];
    let mut added = Vec::new();
    while let Some((project, release)) = wanted.pop() {
        if project.as_ref().is_some_and(|p| have.contains(p)) {
            continue;
        }
        let release = match (release, project) {
            (Some(id), _) => find_release(&id)?,
            (None, Some(project)) => best_release(&project, config.kind, &config.version)?,
            (None, None) => continue,
        };
        if !have.insert(release.project_id.clone()) {
            continue;
        }
        added.push(fetch(&release, &folder)?);
        for d in release.dependencies.into_iter().filter(|d| d.dependency_type == "required") {
            wanted.push((d.project_id, d.version_id));
        }
    }
    if added.is_empty() {
        bail!("That's already installed");
    }
    Ok(added)
}

fn find_release(id: &str) -> Result<Release> {
    net::get_json(&format!("{API}/version/{id}"), &[])
}

/// Newest finished release for this server, or the newest unfinished one.
fn best_release(project: &str, kind: Kind, version: &str) -> Result<Release> {
    let mut all: Vec<Release> = net::get_json(
        &format!("{API}/project/{project}/version"),
        &[("loaders", &json!(loaders(kind)).to_string()), ("game_versions", &json!([version]).to_string())],
    )?;
    if all.is_empty() {
        bail!("There's no version of it, or of something it needs, for {} {version}", kind.label());
    }
    let best = all.iter().position(|r| r.version_type == "release").unwrap_or(0);
    Ok(all.swap_remove(best))
}

fn fetch(release: &Release, folder: &Path) -> Result<String> {
    let file = release.files.iter().find(|f| f.primary).or(release.files.first()).context("It has no files")?;
    // The name comes from whoever uploaded it, so it mustn't lead anywhere else.
    let name = &file.filename;
    if name.contains(['/', '\\', ':']) || name.starts_with('.') || !name.to_lowercase().ends_with(".jar") {
        bail!("“{name}” isn't a plugin or mod file");
    }
    let sum = Checksum::Sha512(file.hashes.sha512.clone());
    net::download(&file.url, &folder.join(name), Some(&sum), &AtomicBool::new(false), |_, _| {})?;
    Ok(name.clone())
}

/// Replace a file with its newer version. The server must be stopped.
pub fn update(server: &Server, item: &Installed) -> Result<()> {
    let release = item.known.as_ref().and_then(|k| k.newer.as_ref()).context("There's no newer version")?;
    let folder = folder(server)?;
    let name = fetch(release, &folder)?;
    let new = folder.join(&name);
    if new != item.path {
        paths::trash(&item.path).context("Couldn't remove the old version")?;
    }
    if !item.on {
        std::fs::rename(&new, folder.join(name + OFF))?;
    }
    Ok(())
}

/// Keep a file but stop the server from loading it, or the reverse.
pub fn switch(item: &Installed, on: bool) -> Result<()> {
    let name = item.path.file_name().context("Bad file path")?.to_string_lossy();
    let to = if on { name.trim_end_matches(OFF).to_owned() } else { format!("{name}{OFF}") };
    let to = item.path.with_file_name(to);
    if item.on == on {
        return Ok(());
    }
    if to.exists() {
        bail!("{} is already there", to.display());
    }
    std::fs::rename(&item.path, to).context("Couldn't rename the file")
}

pub fn remove(item: &Installed) -> Result<()> {
    paths::trash(&item.path).context("Couldn't move the file to the trash")
}
