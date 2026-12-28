//! Finds and downloads the right Java for each Minecraft version, so nobody has
//! to install it themselves. Runtimes come from Eclipse Temurin (adoptium.net).

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::net::{self, Checksum};
use super::paths::Paths;

#[derive(Deserialize)]
struct Asset {
    binary: Binary,
}
#[derive(Deserialize)]
struct Binary {
    package: Package,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    link: String,
    checksum: String,
}

/// Java 16 only ever served Minecraft 1.17 and is no longer maintained; 17 runs it fine.
pub fn supported_major(major: u32) -> u32 {
    if major == 16 { 17 } else { major }
}

fn os() -> Result<&'static str> {
    Ok(match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "mac",
        "windows" => "windows",
        other => bail!("Java downloads aren't available for {other}"),
    })
}

/// Architectures to try, best first. Windows and macOS can both run x64 programs
/// on ARM, which covers the versions Temurin doesn't build natively.
fn arches() -> Result<Vec<&'static str>> {
    Ok(match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", _) => vec!["x64"],
        ("aarch64", "macos" | "windows") => vec!["aarch64", "x64"],
        ("aarch64", _) => vec!["aarch64"],
        (other, _) => bail!("Java downloads aren't available for {other} processors"),
    })
}

fn java_in(home: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    [home.join("bin").join(exe), home.join("Contents/Home/bin").join(exe)]
        .into_iter()
        .find(|p| p.is_file())
}

/// The Java we already downloaded for this major version, if any.
pub fn find(paths: &Paths, major: u32) -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("SCAMPER_JAVA") {
        return Some(custom.into());
    }
    java_in(&paths.runtimes().join(supported_major(major).to_string()))
}

pub fn install(
    paths: &Paths,
    major: u32,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf> {
    if let Some(java) = find(paths, major) {
        return Ok(java);
    }
    let major = supported_major(major);
    let os = os()?;

    let mut package = None;
    for arch in arches()? {
        let url = format!(
            "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture={arch}&image_type=jre&os={os}&vendor=eclipse"
        );
        let assets: Vec<Asset> = net::get_json(&url, &[])?;
        if let Some(asset) = assets.into_iter().next() {
            package = Some(asset.binary.package);
            break;
        }
    }
    let package =
        package.with_context(|| format!("Java {major} isn't available for this computer"))?;
    // The name becomes a file name, so don't let it point anywhere else.
    if package.name.contains(['/', '\\']) {
        bail!("Unexpected Java download name");
    }

    // Each install works in its own folder, so two servers being set up at once
    // can't trip over each other.
    let work = paths.runtimes().join(format!(
        ".{major}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    remove_abandoned(&paths.runtimes());
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let result = (|| {
        let archive = work.join(&package.name);
        net::download(
            &package.link,
            &archive,
            Some(&Checksum::Sha256(package.checksum)),
            cancel,
            progress,
        )?;

        let unpacked = work.join("unpacked");
        extract(&archive, &unpacked).context("Couldn't unpack Java")?;
        let home = fs::read_dir(&unpacked)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| java_in(p).is_some())
            .context("The Java download didn't contain Java")?;

        let dest = paths.runtimes().join(major.to_string());
        if java_in(&dest).is_none() {
            let _ = fs::remove_dir_all(&dest);
            fs::rename(&home, &dest)?;
        }
        java_in(&dest).context("Java didn't install correctly")
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

/// Clear out downloads that never finished because Scamper was closed. Recent ones
/// are left alone, since another Scamper window may still be working on them.
fn remove_abandoned(runtimes: &Path) {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    for entry in fs::read_dir(runtimes).into_iter().flatten().flatten() {
        let unfinished = entry.file_name().to_string_lossy().starts_with('.');
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if unfinished && age.is_some_and(|a| a > DAY) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn extract(archive: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    let file = File::open(archive)?;
    if archive.extension().is_some_and(|e| e == "zip") {
        zip::ZipArchive::new(file)?.extract(dest)?;
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)))
            .unpack(dest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_16_is_replaced_by_17() {
        assert_eq!(supported_major(16), 17);
        assert_eq!(supported_major(8), 8);
        assert_eq!(supported_major(25), 25);
    }
}
