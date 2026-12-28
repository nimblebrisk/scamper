//! Backups, restoring, importing worlds and editing player lists.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{Home, fake_java, wait_for, wait_for_job};
use scamper::core::backup::{self, Kind};
use scamper::core::manager::Manager;
use scamper::core::players::{self, List};
use scamper::core::server::{Server, Status};
use scamper::core::{icon, process, world};

fn setup(name: &str) -> Home {
    // SAFETY: every test sets the same value, before starting any threads of its own.
    unsafe { std::env::set_var("SCAMPER_JAVA", fake_java()) };
    Home::new(name)
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn back_up(server: &Arc<Server>, kind: Kind) {
    backup::start(server, kind).unwrap();
    wait_for_job(server, 20);
    assert_eq!(server.live(|l| l.problem.clone()), None);
}

#[test]
fn restores_everything_to_how_it_was() {
    let home = setup("restore");
    let server = home.ready_server("Restore", 41201);
    let dir = &server.dir;
    write(&dir.join("world/region/r.0.0.mca"), "good house");
    write(&dir.join("world/session.lock"), "x");
    write(&dir.join("plugins/Shop/config.yml"), "price: 1");
    write(&dir.join("logs/latest.log"), "old log");

    // While it's running, as it usually would be.
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    back_up(&server, Kind::Manual);
    let said = |text: &str| server.live(|l| l.log.iter().any(|x| x.text.contains(text)));
    std::thread::sleep(Duration::from_millis(200));
    assert!(said("saving is now disabled") && said("Saved the game") && said("saving is now enabled"));
    assert!(backup::restore(&server, backup::list(&server)[0].path.clone()).is_err(), "not while it's running");
    process::stop(&server);
    wait_for(&server, 10, |s| *s == Status::Stopped);

    // A griefer visits, a plugin arrives, and the server is updated.
    write(&dir.join("world/region/r.0.0.mca"), "crater");
    write(&dir.join("world/region/r.9.9.mca"), "more craters");
    write(&dir.join("plugins/Bad.jar"), "bad");
    write(&dir.join("logs/latest.log"), "new log");
    server.update_config(|c| (c.version, c.name) = ("26.4".into(), "Renamed".into())).unwrap();

    let made = backup::list(&server);
    assert_eq!(made.len(), 1);
    backup::restore(&server, made[0].path.clone()).unwrap();
    assert_eq!(server.status(), Status::Installing);
    wait_for_job(&server, 20);
    assert_eq!((server.status(), server.live(|l| l.problem.clone())), (Status::Stopped, None));

    assert_eq!(read(&dir.join("world/region/r.0.0.mca")), "good house");
    assert!(!dir.join("world/region/r.9.9.mca").exists());
    assert!(!dir.join("plugins/Bad.jar").exists());
    assert_eq!(read(&dir.join("plugins/Shop/config.yml")), "price: 1");
    assert_eq!(read(&dir.join("logs/latest.log")), "new log", "logs aren't part of it");
    assert!(dir.join("server.jar").exists() && !dir.join(".scamper-restore").exists());
    let config = server.config();
    assert_eq!((config.version.as_str(), config.name.as_str()), ("26.3", "Renamed"));

    // And it can be undone.
    let undo = backup::list(&server).into_iter().find(|b| b.kind == Kind::Restore).unwrap();
    backup::restore(&server, undo.path).unwrap();
    wait_for_job(&server, 20);
    assert_eq!(read(&dir.join("world/region/r.0.0.mca")), "crater");
    assert!(dir.join("plugins/Bad.jar").exists());
    assert_eq!(server.config().version, "26.4");
}

/// The oldest one that's kept would be cleared out to make room for the new one.
#[test]
fn restoring_the_oldest_backup_works() {
    let home = setup("oldest");
    let server = home.ready_server("Oldest", 41208);
    let level = server.dir.join("world/region/r.0.0.mca");
    write(&level, "long ago");
    back_up(&server, Kind::Update);
    write(&level, "now");
    let oldest = backup::folder(&server).join("2026-01-01 10.00.00 before update.zip");
    fs::rename(&backup::list(&server)[0].path, &oldest).unwrap();
    for day in 2..=3 {
        write(&backup::folder(&server).join(format!("2026-01-0{day} 10.00.00 before update.zip")), "");
    }
    backup::restore(&server, oldest).unwrap();
    wait_for_job(&server, 20);
    assert_eq!(server.live(|l| l.problem.clone()), None);
    assert_eq!(read(&level), "long ago");
    assert_eq!(backup::list(&server).len(), 3, "cleared out afterwards");
}

#[test]
fn a_damaged_backup_changes_nothing() {
    let home = setup("damaged");
    let server = home.ready_server("Damaged", 41202);
    let level = server.dir.join("world/region/r.0.0.mca");
    write(&level, &"some blocks ".repeat(5000));
    back_up(&server, Kind::Manual);
    let path = backup::list(&server)[0].path.clone();
    let mut bytes = fs::read(&path).unwrap();
    // Find the world's data and spoil part of it.
    let name = b"world/region/r.0.0.mca";
    let at = bytes.windows(name.len()).position(|w| w == name).unwrap() + name.len() + 60;
    bytes[at..at + 20].fill(0x55);
    fs::write(&path, bytes).unwrap();
    fs::write(&level, "now").unwrap();

    backup::restore(&server, path).unwrap();
    wait_for_job(&server, 20);
    assert!(server.live(|l| l.problem.clone()).unwrap().contains("nothing has changed"));
    assert_eq!((read(&level).as_str(), server.status()), ("now", Status::Stopped));
}

/// The computer lost power while files were being swapped.
#[test]
fn an_interrupted_restore_is_undone() {
    let home = setup("interrupted");
    let server = home.ready_server("Interrupted", 41203);
    let (dir, area) = (server.dir.clone(), server.dir.join(".scamper-restore"));
    // The world was set aside and the backup's put in place. `plugins` came only from
    // the backup, and `extra` hadn't been moved in yet.
    write(&area.join("old/world/level.dat"), "current");
    write(&dir.join("world/level.dat"), "from backup");
    write(&dir.join("plugins/A.jar"), "from backup");
    write(&area.join("new/extra/x"), "from backup");
    write(&area.join("incoming.json"), r#"["world","plugins","extra"]"#);
    write(&dir.join("scamper-backups/2026-01-01 10.00.00 manual.zip.part"), "half");

    let manager = Manager::open(home.0.clone(), Arc::new(|| {})).unwrap();
    assert!(manager.problems.is_empty(), "{:?}", manager.problems);
    assert_eq!(read(&dir.join("world/level.dat")), "current");
    assert!(!dir.join("plugins").exists() && !dir.join("extra").exists() && !area.exists());
    assert!(dir.join("server.jar").exists(), "this had not been moved yet");
    assert_eq!(fs::read_dir(dir.join("scamper-backups")).unwrap().count(), 0);
}

#[test]
fn stopping_the_server_abandons_its_backup() {
    let home = setup("abandon");
    let server = home.ready_server("Abandon", 41204);
    // Big enough to still be going when it's told to stop.
    let blocks: Vec<u8> = (0..60_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    for i in 0..5 {
        fs::create_dir_all(server.dir.join("world/region")).unwrap();
        fs::write(server.dir.join(format!("world/region/r.{i}.0.mca")), &blocks).unwrap();
    }
    process::start(home.0.clone(), server.clone());
    wait_for(&server, 10, |s| *s == Status::Running);
    backup::start(&server, Kind::Manual).unwrap();
    while server.live(|l| l.job.as_ref().and_then(|j| j.progress)).is_none() {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(backup::start(&server, Kind::Manual).is_err(), "one at a time");
    process::stop(&server);
    wait_for_job(&server, 5);
    assert!(server.live(|l| l.problem.clone()).unwrap().contains("stopped before"));
    assert_eq!(fs::read_dir(backup::folder(&server)).unwrap().count(), 0, "nothing half-finished is left");
    wait_for(&server, 10, |s| *s == Status::Stopped);
}

#[test]
fn only_old_automatic_backups_are_cleared_out() {
    let home = setup("prune");
    let server = home.ready_server("Prune", 41205);
    server.update_config(|c| c.backup_keep = 2).unwrap();
    for day in 1..=4 {
        for kind in ["automatic", "manual", "before update"] {
            write(&backup::folder(&server).join(format!("2026-01-0{day} 10.00.00 {kind}.zip")), "");
        }
    }
    write(&backup::folder(&server).join("my favourite.zip"), "");
    back_up(&server, Kind::Automatic);
    let left = backup::list(&server);
    let count = |kind| left.iter().filter(|b| b.kind == kind).count();
    assert_eq!((count(Kind::Automatic), count(Kind::Update)), (2, 3));
    assert_eq!(count(Kind::Manual), 5, "including the renamed one");
    assert_eq!(left.iter().find(|b| b.kind == Kind::Automatic).unwrap().made.date_naive(), chrono::Local::now().date_naive());
}

fn level(version: &str) -> Vec<u8> {
    fn text(name: &str, value: &str) -> Vec<u8> {
        let part = |s: &str| [&(s.len() as u16).to_be_bytes()[..], s.as_bytes()].concat();
        [vec![8], part(name), part(value)].concat()
    }
    let open = |name: &str| [&[10, 0, name.len() as u8][..], name.as_bytes()].concat();
    let nbt = [open(""), open("Data"), text("LevelName", "Our Base"), open("Version"), text("Name", version), vec![0; 3]];
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&nbt.concat()).unwrap();
    gz.finish().unwrap()
}

#[test]
fn imports_worlds_from_folders_and_zips() {
    let home = setup("import");
    let root = &home.0.root;
    let save = root.join("saves/Base");
    write(&save.join("region/r.0.0.mca"), "blocks");
    write(&save.join("session.lock"), "x");
    fs::write(save.join("level.dat"), level("1.21.11")).unwrap();

    let zip = root.join("base.zip");
    let mut out = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
    let plain = zip::write::SimpleFileOptions::default();
    for name in ["readme.txt", "Base/level.dat", "Base/region/r.0.0.mca", "Base/old/level.dat"] {
        out.start_file(name, plain).unwrap();
        out.write_all(&if name.ends_with(".dat") { level("1.21.11") } else { b"blocks".to_vec() }).unwrap();
    }
    out.finish().unwrap();

    let cancel = Default::default();
    // The folder itself, the one around it, and a zip.
    for (i, from) in [&save, &root.join("saves"), &zip].into_iter().enumerate() {
        let found = world::inspect(from).unwrap();
        assert_eq!((found.name.as_str(), found.version.as_deref()), ("Our Base", Some("1.21.11")));
        let dest = root.join(format!("copy{i}/world"));
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        world::import(from, &dest, |_, _| {}, &cancel).unwrap();
        assert_eq!(read(&dest.join("region/r.0.0.mca")), "blocks");
        assert!(dest.join("level.dat").exists() && !dest.join("session.lock").exists());
        assert!(!dest.join("readme.txt").exists());
        assert!(world::import(from, &dest, |_, _| {}, &cancel).is_err(), "never over an existing world");
    }

    fs::write(save.join("level.dat"), b"\x0a\0\0\0bedrock").unwrap();
    assert!(world::inspect(&save).unwrap_err().to_string().contains("Bedrock"));
    assert!(world::inspect(&home.0.servers()).is_err());

    // A file that tries to land somewhere else.
    let sneaky = root.join("sneaky.zip");
    let mut out = zip::ZipWriter::new(fs::File::create(&sneaky).unwrap());
    for name in ["level.dat", "../../evil.txt"] {
        out.start_file(name, plain).unwrap();
        out.write_all(&level("1.21.11")).unwrap();
    }
    out.finish().unwrap();
    assert!(world::import(&sneaky, &root.join("copy3/world"), |_, _| {}, &cancel).is_err());
    assert!(!root.join("evil.txt").exists() && !root.join("copy3/world").exists());
}

#[test]
fn edits_player_lists_of_a_stopped_server() {
    let home = setup("lists");
    let server = home.ready_server("Lists", 41206);
    write(
        &server.dir.join("banned-players.json"),
        r#"[{"uuid":"a","name":"Griefer","created":"2026-01-01","source":"Server","expires":"forever","reason":"Banned by an operator."},
            {"uuid":"b","name":"Alex","created":"2026-01-01","source":"Server","expires":"forever","reason":"Stole a cat"}]"#,
    );
    write(&server.dir.join("whitelist.json"), "");
    let banned = players::read(&server, List::Banned);
    assert_eq!(banned.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Alex", "Griefer"]);
    assert_eq!((banned[0].reason.as_deref(), &banned[1].reason), (Some("Stole a cat"), &None));
    players::remove(&server, List::Banned, "griefer").unwrap();
    let text = read(&server.dir.join("banned-players.json"));
    assert!(!text.contains("Griefer") && text.contains("Stole a cat") && text.contains("expires"), "{text}");

    assert!(players::read(&server, List::Allowed).is_empty());
    assert!(!players::allowlist_is_on(&server));
    players::set_allowlist(&server, true).unwrap();
    assert!(players::allowlist_is_on(&server));
    assert!(players::add(&server, List::Allowed, "not a name; stop").is_err());

    // A damaged file must not be mistaken for an empty one and written over.
    write(&server.dir.join("ops.json"), "[{");
    assert!(players::remove(&server, List::Operators, "Alex").is_err());
    assert_eq!(read(&server.dir.join("ops.json")), "[{");
}

#[test]
fn makes_an_icon_the_right_size() {
    let home = setup("icon");
    let server = home.ready_server("Icon", 41207);
    let picture = home.0.root.join("photo.jpg");
    image::RgbImage::from_pixel(300, 100, image::Rgb([200, 30, 30])).save_with_format(&picture, image::ImageFormat::Jpeg).unwrap();
    icon::set(&server, &picture).unwrap();
    let (size, colors) = icon::load(&server).unwrap();
    assert_eq!((size, colors.len()), ([64, 64], 64 * 64 * 4));
    write(&picture, "not a picture");
    assert!(icon::set(&server, &picture).is_err());
    assert_eq!(icon::load(&server).unwrap().0, [64, 64], "the old one stays");
}
