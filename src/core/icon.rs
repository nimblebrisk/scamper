//! The picture shown next to a server in Minecraft's multiplayer list.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use image::{ImageFormat, ImageReader, imageops::FilterType};

use super::paths;
use super::server::{Server, write_atomic};

/// Minecraft insists on exactly this size.
const SIZE: u32 = 64;

pub fn path(server: &Server) -> PathBuf {
    server.dir.join("server-icon.png")
}

/// Use any ordinary picture, cut to a square around its middle.
pub fn set(server: &Server, picture: &Path) -> Result<()> {
    let picture = ImageReader::open(picture)
        .with_context(|| format!("Couldn't open {}", picture.display()))?
        .with_guessed_format()?
        .decode()
        .context("That picture can't be used. Try a PNG or JPEG.")?;
    let filter = if picture.width() < SIZE { FilterType::Nearest } else { FilterType::Lanczos3 };
    let mut png = Cursor::new(Vec::new());
    picture.resize_to_fill(SIZE, SIZE, filter).into_rgba8().write_to(&mut png, ImageFormat::Png)?;
    write_atomic(&path(server), png.get_ref())
}

pub fn remove(server: &Server) -> Result<()> {
    paths::trash(&path(server)).context("Couldn't remove the picture")
}

/// The picture's size and colours, if there is one.
pub fn load(server: &Server) -> Option<([usize; 2], Vec<u8>)> {
    let picture = ImageReader::open(path(server)).ok()?.with_guessed_format().ok()?.decode().ok()?.into_rgba8();
    Some(([picture.width() as usize, picture.height() as usize], picture.into_raw()))
}
