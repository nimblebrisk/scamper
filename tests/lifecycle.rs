//! Drives a stand-in server through everything a real one does.

mod common;

use std::io::{BufRead, BufReader};
use std::sync::Arc;

use common::{Home, fake_java, wait_for};
use scamper::core::log::Level;
use scamper::core::manager::Manager;
use scamper::core::process;
use scamper::core::server::Status;

fn setup(name: &str) -> Home {
    // SAFETY: every test sets the same value, before starting any threads of its own.
    unsafe { std::env::set_var("SCAMPER_JAVA", fake_java()) };
    Home::new(name)
}

#[test]
fn starts_tracks_players_and_stops() {
    let home = setup("run");
    let server = home.ready_server("Run", 41001);
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    assert!(server.dir.join("scamper.pid").exists());

    process::command(&server, "/join Steve");
    process::command(&server, "join Alex");
    process::command(&server, "leave Steve");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while server.live(|l| l.players != ["Alex"]) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(server.live(|l| l.log.iter().any(|x| x.level == Level::Command && x.text == "join Steve")));

    process::stop(&server);
    assert_eq!(server.status(), Status::Stopping);
    wait_for(&server, 10, |s| *s == Status::Stopped);
    assert!(server.live(|l| l.players.is_empty()));
    assert!(!server.dir.join("scamper.pid").exists());
}

#[test]
fn restarts() {
    let home = setup("restart");
    let server = home.ready_server("Restart", 41002);
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    process::restart(&server);
    wait_for(&server, 10, |s| *s == Status::Starting);
    wait_for(&server, 10, |s| *s == Status::Running);
    process::stop(&server);
    wait_for(&server, 10, |s| *s == Status::Stopped);
}

#[test]
fn explains_a_crash_and_can_start_again() {
    let home = setup("crash");
    let server = home.ready_server("Crash", 41003);
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    process::command(&server, "crash");
    match wait_for(&server, 10, |s| matches!(s, Status::Crashed(_))) {
        Status::Crashed(why) => assert!(why.contains("ran out of memory"), "{why}"),
        _ => unreachable!(),
    }
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    process::command(&server, "vanish");
    match wait_for(&server, 10, |s| matches!(s, Status::Crashed(_))) {
        Status::Crashed(why) => assert!(why.contains("stopped unexpectedly"), "{why}"),
        _ => unreachable!(),
    }
}

#[test]
fn force_stops_a_frozen_server() {
    let home = setup("hang");
    let server = home.ready_server("Hang", 41004);
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    process::command(&server, "hang");
    process::stop(&server);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(server.status(), Status::Stopping);
    process::kill(&server);
    wait_for(&server, 10, |s| *s == Status::Stopped);
}

#[test]
fn notices_a_port_in_use() {
    let home = setup("port");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let server = home.ready_server("Port", port);
    process::start(home.0.clone(), server.clone());
    match wait_for(&server, 10, |s| matches!(s, Status::Crashed(_))) {
        Status::Crashed(why) => assert!(why.contains(&port.to_string()), "{why}"),
        _ => unreachable!(),
    }
}

#[test]
fn missing_program_file_can_be_set_up_again() {
    let home = setup("jar");
    let server = home.ready_server("Jar", 41006);
    std::fs::remove_file(server.dir.join("server.jar")).unwrap();
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| matches!(s, Status::NotInstalled(Some(_))));
}

/// Scamper crashed, but the server it started is still going.
#[test]
fn finds_and_stops_a_leftover_server() {
    let home = setup("leftover");
    let server = home.ready_server("Leftover", 41007);
    let mut orphan = std::process::Command::new(fake_java())
        .arg("-Dscamper.server=leftover")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Once it has said something, the OS certainly knows its command line.
    let mut output = BufReader::new(orphan.stdout.take().unwrap());
    output.read_line(&mut String::new()).unwrap();
    std::fs::write(server.dir.join("scamper.pid"), orphan.id().to_string()).unwrap();

    let manager = Manager::open(home.0.clone(), Arc::new(|| {})).unwrap();
    let found = manager.servers[0].clone();
    assert_eq!(found.status(), Status::Detached(orphan.id()));
    // Collect the process when it exits, as the OS would for a real orphan.
    let reaper = std::thread::spawn(move || orphan.wait());
    process::stop_leftover(found.clone(), match found.status() {
        Status::Detached(pid) => pid,
        _ => unreachable!(),
    });
    wait_for(&found, 10, |s| *s == Status::Stopped);
    reaper.join().unwrap().unwrap();
}

/// The recorded process ID now belongs to an unrelated program.
#[test]
fn leaves_other_programs_alone() {
    let home = setup("reuse");
    let server = home.ready_server("Reuse", 41008);
    std::fs::write(server.dir.join("scamper.pid"), std::process::id().to_string()).unwrap();
    let manager = Manager::open(home.0.clone(), Arc::new(|| {})).unwrap();
    assert_eq!(manager.servers[0].status(), Status::Stopped);
    assert!(!server.dir.join("scamper.pid").exists());
}

#[test]
fn starts_again_after_a_crash_if_asked_to() {
    let home = setup("again");
    let server = home.ready_server("Again", 41009);
    server.update_config(|c| c.restart_after_crash = true).unwrap();
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);

    // Called off the first time.
    process::command(&server, "crash");
    wait_for(&server, 10, |s| matches!(s, Status::Crashed(_)));
    while server.live(|l| l.restart_at).is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    server.cancel_restart();
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);

    process::command(&server, "crash");
    wait_for(&server, 10, |s| matches!(s, Status::Crashed(_)));
    wait_for(&server, 20, |s| *s == Status::Running);
    process::stop(&server);
    wait_for(&server, 10, |s| *s == Status::Stopped);
    assert_eq!(server.live(|l| l.restart_at), None, "stopping it isn't a crash");
}

#[test]
fn backs_up_by_itself_once_someone_has_played() {
    let home = setup("schedule");
    let server = home.ready_server("Schedule", 41010);
    let backups = scamper::core::backup::folder(&server);
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(backups.join("2026-01-01 10.00.00 automatic.zip"), "").unwrap();
    let count = || std::fs::read_dir(&backups).unwrap().count();
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    std::thread::sleep(std::time::Duration::from_secs(11));
    assert_eq!(count(), 1, "nobody has played, so nothing has changed");
    process::command(&server, "join Steve");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while count() < 2 || server.live(|l| l.job.is_some()) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    process::stop(&server);
    wait_for(&server, 10, |s| *s == Status::Stopped);
}

#[test]
fn backs_up_a_short_game_when_it_stops() {
    let home = setup("short");
    let server = home.ready_server("Short", 41011);
    let count = || std::fs::read_dir(scamper::core::backup::folder(&server)).map_or(0, |d| d.count());
    let play = |players: bool| {
        process::start(home.0.clone(), server.clone());
        wait_for(&server, 10, |s| *s == Status::Running);
        if players {
            process::command(&server, "join Steve");
            while server.live(|l| l.players.is_empty()) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    };
    let stop = || {
        process::stop(&server);
        wait_for(&server, 10, |s| *s == Status::Stopped);
    };
    play(false);
    stop();
    assert!(server.live(|l| l.job.is_none()), "nobody played");

    // Restarting is no time for a backup, but doesn't forget that one is needed.
    play(true);
    process::restart(&server);
    wait_for(&server, 10, |s| *s == Status::Starting);
    assert_eq!(count(), 0);
    wait_for(&server, 10, |s| *s == Status::Running);
    stop();
    // Such a small backup may be done already, but there's never a gap before it.
    assert!(server.live(|l| l.job.is_some()) || count() == 1);
    common::wait_for_job(&server, 10);
    assert_eq!((count(), server.live(|l| l.problem.clone())), (1, None));

    // The next one isn't due for a day.
    play(true);
    stop();
    assert!(server.live(|l| l.job.is_none()));
    assert_eq!(count(), 1);
}

/// Something that never gets going would only fail again.
#[test]
fn does_not_retry_a_server_that_never_started() {
    let home = setup("hopeless");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = home.ready_server("Hopeless", taken.local_addr().unwrap().port());
    server.update_config(|c| c.restart_after_crash = true).unwrap();
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| matches!(s, Status::Crashed(_)));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(server.live(|l| l.restart_at), None);
}
