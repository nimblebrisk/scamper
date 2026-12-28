//! Downloads real servers and Java. Slow and needs the internet, so it only runs
//! when asked: `cargo test --test live -- --ignored`
//!
//! Minecraft's EULA is a person's to accept, so these go as far as each server
//! gets without it: Java runs, the server loads, then declines to continue.

mod common;

use std::sync::Arc;

use common::{Home, wait_for};
use scamper::core::catalog::{self, Kind, Stability};
use scamper::core::server::{Config, Server, Status};
use scamper::core::{install, process};

fn try_server(home: &Home, kind: Kind, version: &str) -> Arc<Server> {
    let dir = home.0.servers().join(format!("{kind:?}-{version}").to_lowercase());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("server.properties"), "motd=Test\nserver-port=41050\n").unwrap();
    let config = Config {
        name: "Test".into(),
        kind,
        version: version.into(),
        memory_mb: 1024,
        eula_accepted: false,
        installed: false,
        java: 0,
        jvm_args: vec![],
    };
    let server = Arc::new(Server::new(dir, config, Arc::new(|| {})));
    install::spawn(home.0.clone(), server.clone());
    let status = wait_for(&server, 300, |s| !matches!(s, Status::Installing { .. }));
    assert_eq!(status, Status::Stopped, "{kind:?} {version} should install");

    process::start(home.0.clone(), server.clone());
    let status = wait_for(&server, 180, |s| matches!(s, Status::Crashed(_)));
    let log = server.live(|l| l.log.iter().map(|x| x.text.clone()).collect::<Vec<_>>().join("\n"));
    println!("--- {kind:?} {version}, Java {}\n{log}\n", server.config().java);
    assert!(matches!(&status, Status::Crashed(why) if why.contains("EULA")), "{status:?}\n{log}");
    server
}

fn newest(kind: Kind) -> String {
    let versions = catalog::versions(kind).unwrap();
    println!("{kind:?}: {:?}", &versions[..4]);
    versions.into_iter().find(|v| v.stability == Stability::Stable).unwrap().id
}

#[test]
#[ignore]
fn vanilla() {
    let home = Home::new("live-vanilla");
    let server = try_server(&home, Kind::Vanilla, &newest(Kind::Vanilla));
    println!("{}", std::fs::read_to_string(server.properties_path()).unwrap());
}

#[test]
#[ignore]
fn paper() {
    let home = Home::new("live-paper");
    try_server(&home, Kind::Paper, &newest(Kind::Paper));
}

#[test]
#[ignore]
fn fabric() {
    let home = Home::new("live-fabric");
    try_server(&home, Kind::Fabric, &newest(Kind::Fabric));
}

/// Needs Java 8 and Mojang's Log4Shell fix.
#[test]
#[ignore]
fn vanilla_1_12_2() {
    let home = Home::new("live-old");
    let server = try_server(&home, Kind::Vanilla, "1.12.2");
    assert!(server.dir.join("log4j2-fix.xml").exists());
}
