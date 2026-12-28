//! Which Minecraft versions exist, and where to download a server for each.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::lock;
use super::net::{self, Checksum};

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const PAPER: &str = "https://fill.papermc.io/v3/projects/paper";
const FABRIC: &str = "https://meta.fabricmc.net/v2/versions";

// Release dates (ISO 8601, so they compare correctly as text).
const V1_8: &str = "2014-09-02";
const V1_12: &str = "2017-06-02";
const V1_14: &str = "2019-04-23";
const V1_17: &str = "2021-06-08";
const V1_18_1: &str = "2021-12-10";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Vanilla,
    Paper,
    Fabric,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Vanilla, Kind::Paper, Kind::Fabric];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Vanilla => "Vanilla",
            Kind::Paper => "Paper",
            Kind::Fabric => "Fabric",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Kind::Vanilla => "The official server, exactly as Mojang makes it.",
            Kind::Paper => "Runs faster and supports plugins.",
            Kind::Fabric => "For playing with mods.",
        }
    }

    /// The folder people drop add-ons into, and what to call it.
    pub fn addons(self) -> Option<(&'static str, &'static str)> {
        match self {
            Kind::Vanilla => None,
            Kind::Paper => Some(("plugins", "Plugins")),
            Kind::Fabric => Some(("mods", "Mods")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stability {
    Stable,
    /// A full Minecraft release, but the server software for it is still in testing.
    Beta,
    /// An unfinished Minecraft version.
    Snapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub id: String,
    pub stability: Stability,
}

/// Everything needed to download and run one version.
#[derive(Clone, Debug)]
pub struct Download {
    pub url: String,
    /// Which release of Paper or Fabric this is, for the same Minecraft version.
    pub build: Option<String>,
    pub checksum: Option<Checksum>,
    pub java: u32,
    pub log4j: Log4j,
    /// Uses words rather than numbers for settings like the difficulty.
    pub modern_properties: bool,
}

/// How to protect a version from Log4Shell (CVE-2021-44228), which let anyone who
/// could send a chat message run code on the server's computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Log4j {
    Fixed,
    Flag,
    Config { url: &'static str, sha1: &'static str },
}

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<ManifestVersion>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestVersion {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
    sha1: String,
    release_time: String,
}

fn manifest() -> Result<Arc<Manifest>> {
    static CACHE: Mutex<Option<Arc<Manifest>>> = Mutex::new(None);
    if let Some(manifest) = lock(&CACHE).clone() {
        return Ok(manifest);
    }
    let manifest: Arc<Manifest> = Arc::new(net::get_json(MANIFEST, &[])?);
    *lock(&CACHE) = Some(manifest.clone());
    Ok(manifest)
}

/// Versions of one kind of server, newest first.
pub fn versions(kind: Kind) -> Result<Vec<Version>> {
    let manifest = manifest()?;
    let offered = manifest.versions.iter().filter_map(|v| {
        let stability = match v.kind.as_str() {
            "release" if v.release_time.as_str() >= V1_8 => Stability::Stable,
            "snapshot" if v.release_time.as_str() >= V1_18_1 => Stability::Snapshot,
            _ => return None,
        };
        Some(Version { id: v.id.clone(), stability })
    });

    match kind {
        Kind::Vanilla => Ok(offered.collect()),
        Kind::Fabric => {
            #[derive(Deserialize)]
            struct Game {
                version: String,
            }
            let games: Vec<Game> = net::get_json(&format!("{FABRIC}/game"), &[])?;
            let known: HashSet<String> = games.into_iter().map(|g| g.version).collect();
            Ok(offered.filter(|v| known.contains(&v.id)).collect())
        }
        Kind::Paper => {
            #[derive(Deserialize)]
            struct Project {
                versions: std::collections::HashMap<String, Vec<String>>,
            }
            let project: Project = net::get_json(PAPER, &[])?;
            let known: HashSet<String> = project.versions.into_values().flatten().collect();
            let mut versions: Vec<Version> = offered
                .filter(|v| v.stability == Stability::Stable && known.contains(&v.id))
                .collect();
            // Paper for a brand-new Minecraft version spends a while in beta. Look
            // back from the newest until we reach one that is finished.
            for version in versions.iter_mut().take(6) {
                if paper_builds(&version.id)?.iter().any(|b| b.channel == "STABLE") {
                    break;
                }
                version.stability = Stability::Beta;
            }
            Ok(versions)
        }
    }
}

#[derive(Deserialize)]
struct PaperBuild {
    id: u32,
    channel: String,
    downloads: std::collections::HashMap<String, PaperFile>,
}
#[derive(Deserialize)]
struct PaperFile {
    url: String,
    checksums: PaperChecksums,
}
#[derive(Deserialize)]
struct PaperChecksums {
    sha256: String,
}

/// The newest finished build, or the newest of any kind if none is finished yet.
fn best_build(mut builds: Vec<PaperBuild>) -> Option<PaperBuild> {
    let best = builds.iter().position(|b| b.channel == "STABLE").unwrap_or(0);
    (best < builds.len()).then(|| builds.swap_remove(best))
}

/// The newest release of Paper or Fabric for a Minecraft version.
pub fn newest_build(kind: Kind, version: &str) -> Result<Option<String>> {
    match kind {
        Kind::Vanilla => Ok(None),
        Kind::Paper => Ok(best_build(paper_builds(version)?).map(|b| b.id.to_string())),
        Kind::Fabric => fabric_part("loader").map(Some),
    }
}

/// The newest stable version of one part of Fabric.
fn fabric_part(part: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Component {
        version: String,
        stable: bool,
    }
    let all: Vec<Component> = net::get_json(&format!("{FABRIC}/{part}"), &[])?;
    all.into_iter()
        .find(|c| c.stable)
        .map(|c| c.version)
        .with_context(|| format!("Fabric has no stable {part}"))
}

/// Newest first.
fn paper_builds(version: &str) -> Result<Vec<PaperBuild>> {
    net::get_json(&format!("{PAPER}/versions/{version}/builds"), &[])
}

pub fn resolve(kind: Kind, version: &str) -> Result<Download> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Details {
        #[serde(default)]
        downloads: std::collections::HashMap<String, File>,
        java_version: Option<JavaVersion>,
    }
    #[derive(Deserialize)]
    struct File {
        url: String,
        sha1: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct JavaVersion {
        major_version: u32,
    }

    let manifest = manifest()?;
    let entry = manifest
        .versions
        .iter()
        .find(|v| v.id == version)
        .with_context(|| format!("Minecraft {version} doesn't exist"))?;
    debug_assert_eq!(entry.sha1.len(), 40);
    let mut details: Details = net::get_json(&entry.url, &[])?;
    let java = details.java_version.map_or(8, |j| j.major_version);

    let (url, checksum, build) = match kind {
        Kind::Vanilla => {
            let file = details
                .downloads
                .remove("server")
                .with_context(|| format!("Mojang doesn't offer a server for {version}"))?;
            (file.url, Some(Checksum::Sha1(file.sha1)), None)
        }
        Kind::Paper => {
            let mut build = best_build(paper_builds(version)?)
                .with_context(|| format!("Paper doesn't offer a server for {version}"))?;
            let file = build
                .downloads
                .remove("server:default")
                .context("Paper's download is missing")?;
            (file.url, Some(Checksum::Sha256(file.checksums.sha256)), Some(build.id.to_string()))
        }
        Kind::Fabric => {
            let (loader, installer) = (fabric_part("loader")?, fabric_part("installer")?);
            // Fabric builds this file on request and publishes no checksum for it.
            (format!("{FABRIC}/loader/{version}/{loader}/{installer}/server/jar"), None, Some(loader))
        }
    };

    Ok(Download {
        url,
        build,
        checksum,
        java,
        log4j: log4j(kind, &entry.release_time),
        modern_properties: entry.release_time.as_str() >= V1_14,
    })
}

fn log4j(kind: Kind, released: &str) -> Log4j {
    match kind {
        _ if released >= V1_18_1 => Log4j::Fixed,
        // Paper and Fabric patched their old versions; the flag is an extra precaution.
        Kind::Paper | Kind::Fabric => Log4j::Flag,
        Kind::Vanilla if released >= V1_17 => Log4j::Flag,
        // Mojang's official fixes for older servers.
        Kind::Vanilla if released >= V1_12 => Log4j::Config {
            url: "https://launcher.mojang.com/v1/objects/02937d122c86ce73319ef9975b58896fc1b491d1/log4j2_112-116.xml",
            sha1: "02937d122c86ce73319ef9975b58896fc1b491d1",
        },
        Kind::Vanilla => Log4j::Config {
            url: "https://launcher.mojang.com/v1/objects/dd2b723346a8dcd48e7f4d245f6bf09e98db9696/log4j2_17-111.xml",
            sha1: "dd2b723346a8dcd48e7f4d245f6bf09e98db9696",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_vanilla_servers_get_the_log4shell_fix() {
        let config = |t| matches!(log4j(Kind::Vanilla, t), Log4j::Config { .. });
        assert!(config("2014-09-02T08:24:35+00:00"), "1.8");
        assert!(config("2021-01-14T16:05:32+00:00"), "1.16.5");
        assert_eq!(log4j(Kind::Vanilla, "2021-07-06T12:01:34+00:00"), Log4j::Flag, "1.17.1");
        assert_eq!(log4j(Kind::Vanilla, "2021-12-10T08:23:00+00:00"), Log4j::Fixed, "1.18.1");
    }
}
