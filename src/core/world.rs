//! Bringing in a world from single player or another server.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use zip::ZipArchive;

/// What a world says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    pub name: String,
    /// The Minecraft version it was last opened in, from 1.9 on.
    pub version: Option<String>,
}

/// Where in a folder or zip file the world is.
enum Source {
    Folder(PathBuf),
    /// The path inside the zip, which is empty if the world isn't in a folder.
    Zip(ZipArchive<BufReader<File>>, PathBuf),
}

const LEVEL: &str = "level.dat";
const NOT_A_WORLD: &str = "There's no Minecraft world in there. Choose the folder that has a level.dat file in it.";

impl Source {
    fn open(path: &Path) -> Result<Self> {
        if path.is_dir() {
            if path.join(LEVEL).is_file() {
                return Ok(Self::Folder(path.to_owned()));
            }
            // Perhaps the folder around it was chosen instead.
            let mut inside: Vec<PathBuf> = fs::read_dir(path)?
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.join(LEVEL).is_file())
                .collect();
            return match inside.len() {
                0 => bail!(NOT_A_WORLD),
                1 => Ok(Self::Folder(inside.remove(0))),
                n => bail!("There are {n} worlds in there. Choose the folder of just one."),
            };
        }
        let file = File::open(path).with_context(|| format!("Couldn't open {}", path.display()))?;
        let mut zip = ZipArchive::new(BufReader::new(file)).context("That file isn't a zip file")?;
        let mut found: Vec<PathBuf> = Vec::new();
        for i in 0..zip.len() {
            if let Some(name) = zip.by_index(i)?.enclosed_name()
                && name.file_name().is_some_and(|n| n == LEVEL)
            {
                found.push(name.parent().unwrap_or(Path::new("")).to_owned());
            }
        }
        let shallowest = found.iter().map(|p| p.components().count()).min();
        found.retain(|p| Some(p.components().count()) == shallowest);
        match found.len() {
            0 => bail!(NOT_A_WORLD),
            1 => Ok(Self::Zip(zip, found.remove(0))),
            n => bail!("There are {n} worlds in that file. Unzip it and choose the folder of just one."),
        }
    }

    fn level(&mut self) -> Result<Vec<u8>> {
        // A real one is a few kilobytes.
        const LIMIT: u64 = 32 * 1024 * 1024;
        let mut bytes = Vec::new();
        match self {
            Self::Folder(dir) => File::open(dir.join(LEVEL))?.take(LIMIT).read_to_end(&mut bytes)?,
            Self::Zip(zip, dir) => {
                let index = (0..zip.len()).find(|i| {
                    zip.by_index(*i).ok().and_then(|f| f.enclosed_name()) == Some(dir.join(LEVEL))
                });
                zip.by_index(index.context(NOT_A_WORLD)?)?.take(LIMIT).read_to_end(&mut bytes)?
            }
        };
        Ok(bytes)
    }
}

/// Check that there's a world to import, and say what it is.
pub fn inspect(path: &Path) -> Result<World> {
    let mut source = Source::open(path)?;
    let bytes = source.level()?;
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        bail!("That looks like a world from Minecraft Bedrock Edition. These servers need one from Java Edition.");
    }
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .take(64 * 1024 * 1024)
        .read_to_end(&mut data)
        .context("The world's level.dat file is damaged")?;
    let text = |path: &[&str]| find_text(&data, path);
    let folder = match &source {
        Source::Folder(dir) => dir.file_name(),
        Source::Zip(_, dir) => dir.file_name().or(path.file_stem()),
    };
    Ok(World {
        name: text(&["Data", "LevelName"])
            .filter(|n| !n.trim().is_empty())
            .or(folder.map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default(),
        version: text(&["Data", "Version", "Name"]),
    })
}

/// Copy a world to `dest`. Until it has all arrived, it isn't there at all.
pub fn import(
    path: &Path,
    dest: &Path,
    report: impl FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<()> {
    if dest.exists() {
        bail!("The server already has a world");
    }
    let name = dest.file_name().context("Bad world name")?.to_string_lossy();
    let part = dest.with_file_name(format!("{name}.part"));
    let _ = fs::remove_dir_all(&part);
    let result = match Source::open(path)? {
        Source::Folder(dir) => copy_folder(&dir, &part, report, cancel),
        Source::Zip(mut zip, dir) => unzip(&mut zip, &dir, &part, report, cancel),
    };
    if let Err(e) = result.and_then(|()| Ok(fs::rename(&part, dest)?)) {
        let _ = fs::remove_dir_all(&part);
        return Err(e);
    }
    Ok(())
}

fn copy_folder(from: &Path, to: &Path, mut report: impl FnMut(u64, Option<u64>), cancel: &AtomicBool) -> Result<()> {
    let files = files_in(from, |_| true)?;
    let total = files.iter().map(|f| f.size).sum();
    let mut done = 0;
    for file in files {
        if file.is_lock() {
            continue;
        }
        let dest = to.join(&file.name);
        fs::create_dir_all(dest.parent().context("Bad file path")?)?;
        copy(&mut File::open(&file.path)?, &mut File::create(dest)?, cancel, |n| {
            done += n;
            report(done, Some(total));
        })
        .with_context(|| format!("Couldn't copy {}", file.path.display()))?;
    }
    Ok(())
}

/// Take everything under `dir` in the zip out to `to`.
pub fn unzip(
    zip: &mut ZipArchive<BufReader<File>>,
    dir: &Path,
    to: &Path,
    mut report: impl FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<()> {
    let mut total = 0;
    for i in 0..zip.len() {
        total += zip.by_index(i)?.size();
    }
    let mut done = 0;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        // `enclosed_name` refuses anything that would land outside the folder.
        let name = file.enclosed_name().context("The zip file has an unsafe file name in it")?;
        let Ok(name) = name.strip_prefix(dir) else { continue };
        if file.is_symlink() || name.file_name().is_some_and(|n| n == "session.lock") {
            continue;
        }
        let dest = to.join(name);
        if file.is_dir() {
            fs::create_dir_all(dest)?;
            continue;
        }
        fs::create_dir_all(dest.parent().context("Bad file path")?)?;
        copy(&mut file, &mut File::create(&dest)?, cancel, |n| {
            done += n;
            report(done, Some(total));
        })
        .with_context(|| format!("Couldn't unpack {}", dest.display()))?;
    }
    Ok(())
}

/// Copy a file in pieces. Reading a zip to its end also checks it isn't damaged.
pub fn copy(from: &mut impl Read, to: &mut impl Write, cancel: &AtomicBool, mut moved: impl FnMut(u64)) -> Result<()> {
    let mut buf = vec![0; 128 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        match from.read(&mut buf)? {
            0 => return Ok(()),
            n => {
                to.write_all(&buf[..n])?;
                moved(n as u64);
            }
        }
    }
}

pub struct Entry {
    pub path: PathBuf,
    /// Its place inside the folder.
    pub name: PathBuf,
    pub size: u64,
}

impl Entry {
    /// Held by a running server, and of no use to anyone else.
    pub fn is_lock(&self) -> bool {
        self.name.file_name().is_some_and(|n| n == "session.lock")
    }
}

/// Every file under a folder. `keep` is asked about each thing directly inside it.
/// Follows links, since people keep worlds on other disks.
pub fn files_in(root: &Path, keep: impl Fn(&str) -> bool) -> Result<Vec<Entry>> {
    /// Deeper than any real server, so a link that leads back to itself comes to an end.
    const DEEPEST: usize = 40;
    let mut files = Vec::new();
    let mut folders = VecDeque::from([(root.to_owned(), PathBuf::new(), 0)]);
    while let Some((folder, name, depth)) = folders.pop_front() {
        if depth > DEEPEST {
            bail!("{} contains a link back to itself", root.display());
        }
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            // Removed since we listed the folder it was in.
            Err(e) if depth > 0 && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("Couldn't open {}", folder.display())),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let name = name.join(entry.file_name());
            if depth == 0 && !keep(&entry.file_name().to_string_lossy()) {
                continue;
            }
            match fs::metadata(&path) {
                Ok(m) if m.is_dir() => folders.push_back((path, name, depth + 1)),
                Ok(m) if m.is_file() => files.push(Entry { path, name, size: m.len() }),
                _ => {}
            }
        }
    }
    Ok(files)
}

/// Look up one piece of text in Minecraft's NBT format, or `None` if it isn't there.
fn find_text(data: &[u8], path: &[&str]) -> Option<String> {
    let mut nbt = Nbt(data);
    // The outermost tag is a compound, usually with an empty name.
    (nbt.byte()? == 10).then_some(())?;
    nbt.text()?;
    nbt.find(path)
}

struct Nbt<'a>(&'a [u8]);

impl<'a> Nbt<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn length(&mut self) -> Option<usize> {
        i32::from_be_bytes(self.take(4)?.try_into().ok()?).try_into().ok()
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let length = u16::from_be_bytes(self.take(2)?.try_into().ok()?);
        self.take(length.into())
    }

    /// Search the compound we're in.
    fn find(&mut self, path: &[&str]) -> Option<String> {
        let (wanted, rest) = path.split_first()?;
        loop {
            let kind = self.byte()?;
            if kind == 0 {
                return None;
            }
            let name = self.text()?;
            match (name == wanted.as_bytes(), kind) {
                (true, 10) if !rest.is_empty() => return self.find(rest),
                (true, 8) if rest.is_empty() => return Some(String::from_utf8_lossy(self.text()?).into_owned()),
                _ => self.skip(kind, 0)?,
            }
        }
    }

    fn skip(&mut self, kind: u8, depth: usize) -> Option<()> {
        // Minecraft's own limit.
        if depth > 512 {
            return None;
        }
        match kind {
            1 => self.take(1),
            2 => self.take(2),
            3 | 5 => self.take(4),
            4 | 6 => self.take(8),
            7 => {
                let n = self.length()?;
                self.take(n)
            }
            8 => self.text(),
            9 => {
                let kind = self.byte()?;
                for _ in 0..self.length()? {
                    self.skip(kind, depth + 1)?;
                }
                return Some(());
            }
            10 => loop {
                match self.byte()? {
                    0 => return Some(()),
                    kind => {
                        self.text()?;
                        self.skip(kind, depth + 1)?;
                    }
                }
            },
            11 | 12 => {
                let n = self.length()?;
                self.take(n.checked_mul(if kind == 11 { 4 } else { 8 })?)
            }
            _ => None,
        }
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(kind: u8, name: &str, value: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend((name.len() as u16).to_be_bytes());
        out.extend(name.as_bytes());
        out.extend(value);
        out
    }

    fn text(value: &str) -> Vec<u8> {
        [&(value.len() as u16).to_be_bytes()[..], value.as_bytes()].concat()
    }

    fn level() -> Vec<u8> {
        let version = [tag(3, "Id", &[0; 4]), tag(8, "Name", &text("1.21.11")), vec![0]].concat();
        let data = [
            tag(9, "List", &[&[8, 0, 0, 0, 2][..], &text("a"), &text("b")].concat()),
            tag(12, "Longs", &[&[0, 0, 0, 1][..], &[7; 8]].concat()),
            // The same names somewhere else shouldn't confuse it.
            tag(10, "Player", &[tag(8, "LevelName", &text("wrong")), vec![0]].concat()),
            tag(10, "Version", &version),
            tag(8, "LevelName", &text("Our Base")),
            vec![0],
        ]
        .concat();
        [tag(10, "", &tag(10, "Data", &data)), vec![0]].concat()
    }

    #[test]
    fn reads_a_worlds_name_and_version() {
        let data = level();
        assert_eq!(find_text(&data, &["Data", "LevelName"]).as_deref(), Some("Our Base"));
        assert_eq!(find_text(&data, &["Data", "Version", "Name"]).as_deref(), Some("1.21.11"));
        assert_eq!(find_text(&data, &["Data", "Missing"]), None);
        // Cut short anywhere, it should give up rather than panic.
        for end in 0..data.len() {
            let _ = find_text(&data[..end], &["Data", "LevelName"]);
        }
    }
}
