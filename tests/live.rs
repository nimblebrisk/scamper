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
use scamper::core::players::{self, List};
use scamper::core::{addons, backup, install, process};

fn try_server(home: &Home, kind: Kind, version: &str) -> Arc<Server> {
    let dir = home.0.servers().join(format!("{kind:?}-{version}").to_lowercase());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("server.properties"), "motd=Test\nserver-port=41050\n").unwrap();
    let config = Config::new("Test", kind, version, 1024);
    let server = Arc::new(Server::new(dir, config, Arc::new(|| {})));
    install::spawn(home.0.clone(), server.clone());
    let status = wait_for(&server, 300, |s| !matches!(s, Status::Installing));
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

/// The previous version of Paper, brought up to date.
#[test]
#[ignore]
fn updates_a_server() {
    let home = Home::new("live-update");
    let versions = catalog::versions(Kind::Paper).unwrap();
    let stable: Vec<_> = versions.iter().filter(|v| v.stability == Stability::Stable).collect();
    let (new, old) = (&stable[0].id, &stable[1].id);
    let server = try_server(&home, Kind::Paper, old);
    assert_eq!(server.config().build, catalog::newest_build(Kind::Paper, old).unwrap());

    install::update(home.0.clone(), server.clone(), new.clone()).unwrap();
    common::wait_for_job(&server, 300);
    assert_eq!(server.live(|l| l.problem.clone()), None);
    let config = server.config();
    assert_eq!((&config.version, server.status()), (new, Status::Stopped));
    assert_eq!(config.build, catalog::newest_build(Kind::Paper, new).unwrap());
    assert_eq!(backup::list(&server)[0].kind, backup::Kind::Update);

    // An update that can't work leaves the server alone.
    install::update(home.0.clone(), server.clone(), "0.0".into()).unwrap();
    common::wait_for_job(&server, 60);
    assert!(server.live(|l| l.problem.clone()).unwrap().contains("wasn't updated"));
    assert_eq!((server.config(), server.status()), (config, Status::Stopped));
}

#[test]
#[ignore]
fn finds_installs_and_updates_addons() {
    let home = Home::new("live-addons");
    let server = home.ready_server("Addons", 41051);
    for (kind, text) in [(Kind::Paper, "chunky"), (Kind::Fabric, "lithium")] {
        let version = newest(kind);
        server.update_config(|c| (c.kind, c.version) = (kind, version.clone())).unwrap();
        assert!(addons::search(kind, &version, "").unwrap().len() > 10);
        let found = addons::search(kind, &version, text).unwrap();
        println!("{kind:?} {version}: {:?}", found.iter().map(|p| &p.title).collect::<Vec<_>>());
        let project = found.iter().find(|p| p.slug == text).unwrap();
        let added = addons::install(&server, &project.id).unwrap();
        println!("added {added:?}");
        assert!(addons::install(&server, &project.id).is_err(), "it's there already");
        let all = addons::look_up(&server).unwrap();
        let item = all.iter().find(|i| i.known.as_ref().is_some_and(|k| k.project == project.id)).unwrap();
        assert_eq!((item.title(), item.on), (project.title.clone(), true));
        addons::switch(item, false).unwrap();
        assert!(!addons::files(&server).iter().any(|i| i.path == item.path));
        assert!(addons::look_up(&server).unwrap().iter().any(|i| !i.on && i.known.is_some()));
    }
}

/// Mojang is asked for the ID that goes with a name.
#[test]
#[ignore]
fn allows_a_player_while_stopped() {
    let home = Home::new("live-allow");
    let server = home.ready_server("Allow", 41052);
    players::add(&server, List::Allowed, "notch").unwrap();
    players::add(&server, List::Allowed, "Notch").unwrap();
    let text = std::fs::read_to_string(server.dir.join("whitelist.json")).unwrap();
    assert!(text.contains("069a79f4-44e9-4726-a5be-fca90e38aaf5"), "{text}");
    assert_eq!(players::read(&server, List::Allowed).len(), 1);
    assert!(players::add(&server, List::Allowed, "zz_nobody_9q7x_").is_err());
}

/// Asks this computer to stay awake, and shows one notification.
#[test]
#[ignore]
fn talks_to_the_desktop() {
    use scamper::core::{alerts, awake};
    let holding = || {
        let out = std::process::Command::new("systemd-inhibit").arg("--list").output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains("Scamper")
    };
    let soon = |want: bool| (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(30));
        holding() == want
    });
    let guard = awake::guard();
    assert!(!holding(), "not unless it's allowed");
    awake::allow(true);
    let linux = cfg!(target_os = "linux");
    assert!(!linux || soon(true));
    let second = awake::guard();
    drop(guard);
    assert!(!linux || holding(), "another server still runs");
    drop(second);
    assert!(!linux || soon(false));

    alerts::allow(true, true);
    alerts::set_looking(false);
    alerts::joined("Steve", "Test server");
    std::thread::sleep(std::time::Duration::from_secs(1));
}
