use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Where Scamper keeps everything it downloads and creates.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// The usual per-user data folder for this OS, or `SCAMPER_HOME` if it is set.
    pub fn discover() -> Result<Self> {
        if let Some(home) = std::env::var_os("SCAMPER_HOME") {
            return Ok(Self { root: home.into() });
        }
        let dirs = directories::ProjectDirs::from("", "", "Scamper")
            .context("Couldn't find your home folder")?;
        Ok(Self {
            root: dirs.data_local_dir().to_path_buf(),
        })
    }

    pub fn servers(&self) -> PathBuf {
        self.root.join("servers")
    }

    /// Preferences for Scamper itself.
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub fn runtimes(&self) -> PathBuf {
        self.root.join("java")
    }
}

/// Move a file or folder to the trash.
pub fn trash(path: &Path) -> Result<(), trash::Error> {
    #[allow(unused_mut)]
    let mut trash = trash::TrashContext::new();
    // The default asks Finder to do it, which needs the person's permission and
    // holds everything up until they answer.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        trash.set_delete_method(DeleteMethod::NsFileManager);
    }
    trash.delete(path)
}
