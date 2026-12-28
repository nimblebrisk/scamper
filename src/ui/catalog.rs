//! Loads version lists in the background and remembers them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::core::catalog::{self, Kind, Version};
use crate::core::{Notify, lock};

#[derive(Clone)]
pub enum Load {
    Loading,
    Ready(Arc<Vec<Version>>),
    Failed(String),
}

#[derive(Clone)]
pub struct Catalog {
    loads: Arc<Mutex<HashMap<Kind, Load>>>,
    /// Newest builds. `None` while we're finding out, or if that failed.
    builds: Arc<Mutex<HashMap<(Kind, String), Option<String>>>>,
    notify: Notify,
}

impl Catalog {
    pub fn new(notify: Notify) -> Self {
        Self { loads: Arc::default(), builds: Arc::default(), notify }
    }

    /// The versions for `kind`, fetching them if this is the first time.
    pub fn get(&self, kind: Kind) -> Load {
        let mut loads = lock(&self.loads);
        if let Some(load) = loads.get(&kind) {
            return load.clone();
        }
        loads.insert(kind, Load::Loading);
        let this = self.clone();
        std::thread::spawn(move || {
            let load = match catalog::versions(kind) {
                Ok(versions) => Load::Ready(Arc::new(versions)),
                Err(e) => Load::Failed(format!("{e:#}")),
            };
            this.set(kind, load);
        });
        Load::Loading
    }

    /// The newest build of Paper or Fabric for a Minecraft version, once it's known.
    pub fn build(&self, kind: Kind, version: &str) -> Option<String> {
        let key = (kind, version.to_owned());
        let mut builds = lock(&self.builds);
        if let Some(build) = builds.get(&key) {
            return build.clone();
        }
        builds.insert(key, None);
        let (this, version) = (self.clone(), version.to_owned());
        std::thread::spawn(move || {
            if let Ok(Some(build)) = catalog::newest_build(kind, &version) {
                this.set_build(kind, &version, build);
            }
        });
        None
    }

    pub fn set_build(&self, kind: Kind, version: &str, build: String) {
        lock(&self.builds).insert((kind, version.to_owned()), Some(build));
        (self.notify)();
    }

    pub fn set(&self, kind: Kind, load: Load) {
        lock(&self.loads).insert(kind, load);
        (self.notify)();
    }

    pub fn retry(&self, kind: Kind) {
        lock(&self.loads).remove(&kind);
    }
}
