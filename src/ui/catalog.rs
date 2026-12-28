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
    notify: Notify,
}

impl Catalog {
    pub fn new(notify: Notify) -> Self {
        Self { loads: Arc::default(), notify }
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

    pub fn set(&self, kind: Kind, load: Load) {
        lock(&self.loads).insert(kind, load);
        (self.notify)();
    }

    pub fn retry(&self, kind: Kind) {
        lock(&self.loads).remove(&kind);
    }
}
