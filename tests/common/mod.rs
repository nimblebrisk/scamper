#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use scamper::core::catalog::Kind;
use scamper::core::paths::Paths;
use scamper::core::server::{Config, Server, Status};

/// The stand-in server, which Cargo builds alongside the tests.
pub fn fake_java() -> PathBuf {
    let name = format!("examples/fake_server{}", std::env::consts::EXE_SUFFIX);
    let me = std::env::current_exe().unwrap();
    me.ancestors()
        .map(|dir| dir.join(&name))
        .find(|exe| exe.is_file())
        .expect("run `cargo build --example fake_server` first")
}

/// A private data folder, removed when dropped.
pub struct Home(pub Paths);

impl Home {
    pub fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("scamper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("servers")).unwrap();
        Self(Paths { root })
    }

    /// A server that looks fully set up, listening on a port nobody uses.
    pub fn ready_server(&self, name: &str, port: u16) -> Arc<Server> {
        let dir = self.0.servers().join(name.to_lowercase());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("server.jar"), b"").unwrap();
        std::fs::write(
            dir.join("server.properties"),
            format!(
                "motd={name}\nserver-port={port}\ngamemode=survival\ndifficulty=normal\nhardcore=false\nmax-players=20\nwhite-list=false\nonline-mode=true\nview-distance=10\n"
            ),
        )
        .unwrap();
        let config = Config {
            name: name.into(),
            kind: Kind::Paper,
            version: "26.4".into(),
            memory_mb: 4096,
            eula_accepted: true,
            installed: true,
            java: 25,
            jvm_args: vec![],
        };
        let server = Arc::new(Server::new(dir, config, Arc::new(|| {})));
        server.update_config(|_| {}).unwrap();
        server
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0.root);
    }
}

pub fn wait_for(server: &Server, seconds: u64, want: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let status = server.status();
        if want(&status) {
            return status;
        }
        assert!(Instant::now() < deadline, "timed out; status is {status:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
