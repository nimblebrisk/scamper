//! Clicks through the real interface without opening a window. Set
//! `SCAMPER_SCREENSHOTS=folder` to also save what each step looks like.

mod common;

use std::time::{Duration, Instant};

use common::{Home, fake_java};
use eframe::egui::{Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use scamper::core::catalog::{Kind, Stability, Version};
use scamper::core::process;
use scamper::core::server::Status;
use scamper::ui::{App, SMALLEST_WINDOW as SMALLEST};

type Window = Harness<'static, App>;

fn open(home: &Home) -> Window {
    open_sized(home, [1080.0, 700.0])
}

fn open_sized(home: &Home, size: [f32; 2]) -> Window {
    // SAFETY: every test sets the same value, before starting any threads of its own.
    unsafe { std::env::set_var("SCAMPER_JAVA", fake_java()) };
    let paths = home.0.clone();
    let mut window = Harness::builder().with_size(size).with_pixels_per_point(1.5).build_eframe(move |cc| {
        let app = App::new(&cc.egui_ctx, paths).unwrap();
        let version = |id: &str, stability| Version { id: id.into(), stability };
        app.preset_versions(
            Kind::Paper,
            vec![
                version("26.4.1", Stability::Beta),
                version("26.3", Stability::Stable),
                version("1.21.11", Stability::Stable),
            ],
        );
        app
    });
    window.run_steps(5);
    window
}

fn click(window: &mut Window, label: &str) {
    control(window, label).click();
    window.run_steps(5);
}

/// The control with this name, not the text next to it.
fn control<'a>(window: &'a Window, label: &'a str) -> egui_kittest::Node<'a> {
    let mut found = window.get_all_by_label(label).filter(|n| n.accesskit_node().role() != Role::Label);
    let node = found.next().unwrap_or_else(|| panic!("no control called {label}"));
    assert!(found.next().is_none(), "several controls are called {label}");
    node
}

fn shot(window: &mut Window, name: &str) {
    let Some(folder) = std::env::var_os("SCAMPER_SCREENSHOTS") else { return };
    window.run_steps(12);
    std::fs::create_dir_all(&folder).unwrap();
    let image = window.render().expect("render");
    image.save(std::path::Path::new(&folder).join(format!("{name}.png"))).unwrap();
}

fn until(window: &mut Window, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(window.state()) {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        window.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    window.run_steps(5);
}

fn status(app: &App, id: &str) -> Status {
    app.manager.get(id).unwrap().status()
}

#[test]
fn first_run_asks_for_a_name_and_the_eula() {
    let home = Home::new("ui-first");
    let mut window = open(&home);
    window.get_by_label("Set up your first server");
    shot(&mut window, "1-first-run");

    // Nothing filled in yet, so nothing should be created.
    click(&mut window, "Create server");
    assert!(window.state().manager.servers.is_empty());

    window.get_by_role_and_label(Role::TextInput, "Name").focus();
    window.run_steps(2);
    window.get_by_role_and_label(Role::TextInput, "Name").type_text("Friends SMP");
    window.run_steps(2);
    click(&mut window, "Create server");
    assert!(window.state().manager.servers.is_empty(), "the EULA wasn't accepted");
    shot(&mut window, "2-named");
}

#[test]
fn runs_a_server_from_start_to_stop() {
    let home = Home::new("ui-run");
    home.ready_server("Friends SMP", 41101);
    home.ready_server("Creative Plots", 41102);
    home.ready_server("Hardcore", 41103);
    let mut window = open(&home);
    let id = "friends smp";
    click(&mut window, "Open Friends SMP");
    shot(&mut window, "3-stopped");

    click(&mut window, "Start");
    until(&mut window, "running", |app| status(app, id) == Status::Running);

    window.get_by_label("Command").focus();
    window.run_steps(2);
    for command in ["join Steve", "join Alex", "say Welcome!", "hello"] {
        window.get_by_label("Command").type_text(command);
        window.run_steps(2);
        window.key_press(Key::Enter);
        window.run_steps(3);
    }
    until(&mut window, "players", |app| {
        app.manager.get("friends smp").unwrap().live(|l| l.players.len() == 2 && l.memory > 0)
    });
    window.get_by_label("Options for Steve");
    shot(&mut window, "4-running");
    click(&mut window, "Options for Steve");
    shot(&mut window, "5-player-menu");
    window.key_press(Key::Escape);
    window.run_steps(5);

    click(&mut window, "Stop");
    until(&mut window, "stopped", |app| status(app, id) == Status::Stopped);
    window.get_by_label("Start");
}

#[test]
fn settings_are_saved_and_other_lines_kept() {
    let home = Home::new("ui-settings");
    let server = home.ready_server("Friends", 41111);
    home.ready_server("Other", 41111);
    let path = server.properties_path();
    let text = std::fs::read_to_string(&path).unwrap() + "pvp=true\nmystery=kept\n";
    std::fs::write(&path, text).unwrap();

    let mut window = open(&home);
    click(&mut window, "Settings");
    click(&mut window, "Player combat");
    window.get_by_label("You have unsaved changes");
    shot(&mut window, "6-settings");
    assert!(std::fs::read_to_string(&path).unwrap().contains("pvp=true"), "nothing saved yet");

    click(&mut window, "Save");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("pvp=false") && saved.contains("mystery=kept"), "{saved}");
    assert!(window.query_by_label("You have unsaved changes").is_none());
}

#[test]
fn a_crash_is_explained() {
    let home = Home::new("ui-crash");
    home.ready_server("Friends", 41121);
    let mut window = open_sized(&home, SMALLEST);
    click(&mut window, "Start");
    until(&mut window, "running", |app| status(app, "friends") == Status::Running);
    process::command(window.state().manager.get("friends").unwrap(), "crash");
    until(&mut window, "crash", |app| matches!(status(app, "friends"), Status::Crashed(_)));
    window.get_by_label_contains("ran out of memory");
    shot(&mut window, "7-crash-small-window");
}

#[test]
fn deleting_asks_first() {
    let home = Home::new("ui-delete");
    let server = home.ready_server("Friends", 41131);
    let mut window = open(&home);
    click(&mut window, "Settings");
    control(&window, "Delete server").scroll_to_me();
    window.run_steps(20);
    click(&mut window, "Delete server");
    shot(&mut window, "8-delete");
    click(&mut window, "Cancel");
    assert!(server.dir.exists());
    assert_eq!(window.state().manager.servers.len(), 1);
}

#[test]
fn everything_fits_in_the_smallest_window() {
    fn assert_fits(window: &Window, labels: &[&str]) {
        for label in labels {
            let right = control(window, label).rect().right();
            assert!(right <= SMALLEST[0], "{label} runs off the edge, to {right}");
        }
    }

    let home = Home::new("ui-small");
    let mut window = open_sized(&home, SMALLEST);
    window.run_steps(5);
    assert_fits(&window, &["Name", "Fabric"]);
    shot(&mut window, "11-small-new-server");
    control(&window, "Create server").scroll_to_me();
    window.run_steps(20);
    assert!(control(&window, "Create server").rect().bottom() <= SMALLEST[1]);

    home.ready_server("Friends", 41161);
    let mut window = open_sized(&home, SMALLEST);
    click(&mut window, "Settings");
    assert_fits(&window, &["Name", "Hardcore", "Memory"]);
    shot(&mut window, "12-small-settings");
}

#[test]
fn small_screens_get_a_maximised_window() {
    use eframe::egui::{ViewportCommand, ViewportId, pos2, vec2};

    let home = Home::new("ui-screen");
    // A laptop, then a handheld PC with large text.
    for (screen, expected) in [(vec2(1440.0, 900.0), None), (vec2(1097.0, 617.0), Some(vec2(1057.0, 527.0)))] {
        let mut window = open(&home);
        window.input_mut().viewports.entry(ViewportId::ROOT).or_default().monitor_size = Some(screen);
        let mut commands = vec![];
        for _ in 0..4 {
            window.step();
            let sent = window.output().viewport_output.values().flat_map(|v| v.commands.clone());
            commands.push(sent.collect::<Vec<_>>());
        }
        // First a sensible size to go back to, then, once it's visible, maximised.
        let sized = commands.iter().position(|c| c.iter().any(|c| matches!(c, ViewportCommand::InnerSize(_))));
        let maximised = commands.iter().position(|c| c.contains(&ViewportCommand::Maximized(true)));
        match expected {
            None => assert!(sized.is_none() && maximised.is_none(), "{commands:?}"),
            Some(size) => {
                assert!(commands[sized.unwrap()].contains(&ViewportCommand::InnerSize(size)), "{commands:?}");
                let place = ViewportCommand::OuterPosition(pos2(20.0, 10.0));
                assert!(commands[sized.unwrap()].contains(&place), "{commands:?}");
                assert!(maximised.unwrap() > sized.unwrap(), "{commands:?}");
            }
        }
    }
}

/// Closing the window with a server running must save it first, then close.
#[test]
fn closing_the_window_stops_servers_first() {
    use eframe::egui::{ViewportCommand, ViewportEvent, ViewportId};

    fn sent(window: &Window, wanted: &ViewportCommand) -> bool {
        window.output().viewport_output.values().any(|v| v.commands.contains(wanted))
    }

    let home = Home::new("ui-close");
    home.ready_server("Friends", 41141);
    let mut window = open(&home);
    click(&mut window, "Start");
    until(&mut window, "running", |app| status(app, "friends") == Status::Running);

    window.input_mut().viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
    window.step();
    assert!(sent(&window, &ViewportCommand::CancelClose), "it should stay open while saving");
    assert_eq!(status(window.state(), "friends"), Status::Stopping);
    if let Some(root) = window.input_mut().viewports.get_mut(&ViewportId::ROOT) {
        root.events.clear();
    }
    window.step();
    shot(&mut window, "9-closing");

    let deadline = Instant::now() + Duration::from_secs(10);
    while !sent(&window, &ViewportCommand::Close) {
        assert!(Instant::now() < deadline, "never closed");
        std::thread::sleep(Duration::from_millis(10));
        window.step();
    }
    assert_eq!(status(window.state(), "friends"), Status::Stopped);
}

/// Cmd+Q on a Mac, which should save and close just like the window's own button.
#[test]
fn a_request_to_quit_closes_the_window_instead() {
    use eframe::egui::ViewportCommand;

    let home = Home::new("ui-ask");
    home.ready_server("Friends", 41181);
    let mut window = open(&home);
    let quit = window.state().quit_request(&window.ctx);
    assert!(!quit(), "nothing is running, so just quit");

    click(&mut window, "Start");
    until(&mut window, "running", |app| status(app, "friends") == Status::Running);
    assert!(quit(), "it should wait for the server");
    window.step();
    let closing = window.output().viewport_output.values().any(|v| v.commands.contains(&ViewportCommand::Close));
    assert!(closing, "the window should be asked to close");
    assert!(!quit(), "asking twice should always work");
}

/// The safety net, for when the app ends without its window being closed.
#[test]
fn quitting_without_closing_the_window_stops_servers_too() {
    use eframe::App as _;

    let home = Home::new("ui-quit");
    let server = home.ready_server("Friends", 41171);
    let mut window = open(&home);
    click(&mut window, "Start");
    until(&mut window, "running", |app| status(app, "friends") == Status::Running);
    window.state_mut().on_exit(None);
    assert_eq!(status(window.state(), "friends"), Status::Stopped);
    assert!(!server.dir.join("scamper.pid").exists());
}

/// Needs the internet: `cargo test --test ui -- --ignored`
#[test]
#[ignore]
fn shows_setup_progress() {
    let home = Home::new("ui-setup");
    let server = home.ready_server("Friends", 41151);
    let version = scamper::core::catalog::versions(Kind::Vanilla).unwrap().remove(0).id;
    server
        .update_config(|c| {
            c.installed = false;
            c.eula_accepted = false;
            c.kind = Kind::Vanilla;
            c.version = version;
        })
        .unwrap();
    let mut window = open(&home);
    click(&mut window, "Set up");
    until(&mut window, "progress", |app| {
        matches!(status(app, "friends"), Status::Installing { progress: Some(p), .. } if p > 0.3)
    });
    shot(&mut window, "10-setup");
    let deadline = Instant::now() + Duration::from_secs(90);
    while status(window.state(), "friends") != Status::Stopped {
        assert!(Instant::now() < deadline, "{:?}", status(window.state(), "friends"));
        std::thread::sleep(Duration::from_millis(50));
        window.step();
    }
}
