//! Desktop notifications, for when Scamper isn't the window being looked at.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static JOINS: AtomicBool = AtomicBool::new(false);
static PROBLEMS: AtomicBool = AtomicBool::new(false);
static LOOKING: AtomicBool = AtomicBool::new(true);
static BLOCKED: AtomicBool = AtomicBool::new(false);

pub fn allow(joins: bool, problems: bool) {
    JOINS.store(joins, Relaxed);
    PROBLEMS.store(problems, Relaxed);
    check();
}

/// Get the system's permission, if it wants to be asked and there's something to
/// notify about. Do this while the person is looking: a request that only comes
/// with the first notification is easily missed, and that notification with it.
pub fn ask() {
    if JOINS.load(Relaxed) || PROBLEMS.load(Relaxed) {
        std::thread::spawn(|| {
            system::ask();
            BLOCKED.store(system::blocked(), Relaxed);
        });
    }
}

/// Whether the person has told the system not to show Scamper's notifications,
/// as far as we can tell.
pub fn blocked() -> bool {
    BLOCKED.load(Relaxed)
}

fn check() {
    std::thread::spawn(|| BLOCKED.store(system::blocked(), Relaxed));
}

/// Whether Scamper's window has the person's attention, so needn't call for it.
pub fn set_looking(looking: bool) {
    let before = LOOKING.swap(looking, Relaxed);
    if looking && !before {
        // They may be back from changing the system's settings.
        check();
    }
}

pub fn joined(player: &str, server: &str) {
    if JOINS.load(Relaxed) {
        send(format!("{player} joined"), server.to_owned());
    }
}

pub fn problem(title: String, why: &str) {
    if PROBLEMS.load(Relaxed) {
        send(title, why.to_owned());
    }
}

/// Failing to notify isn't worth bothering anyone about.
fn send(title: String, text: String) {
    if !LOOKING.load(Relaxed) {
        std::thread::spawn(move || system::send(&title, &text));
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::collections::HashMap;

    pub fn ask() {}

    pub fn blocked() -> bool {
        false
    }

    pub fn send(title: &str, text: &str) {
        const NAME: &str = "org.freedesktop.Notifications";
        // Some desktops read the text as HTML.
        let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::from([("desktop-entry", "scamper".into())]);
        let actions: Vec<&str> = Vec::new();
        let message = ("Scamper", 0u32, "", title, text.as_str(), actions, hints, -1i32);
        if let Ok(bus) = zbus::blocking::Connection::session() {
            let _ = bus.call_method(Some(NAME), "/org/freedesktop/Notifications", Some(NAME), "Notify", &message);
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use mac_usernotifications::{AuthorizationStatus, Notification, blocking};

    // These all fail outside an app bundle, such as in a copy started with
    // `cargo run`: macOS doesn't let those notify.

    pub fn ask() {
        let _ = blocking::request_auth();
    }

    pub fn blocked() -> bool {
        status() == Some(AuthorizationStatus::Denied)
    }

    fn status() -> Option<AuthorizationStatus> {
        blocking::get_notification_settings().ok().map(|s| s.authorization_status)
    }

    pub fn send(title: &str, text: &str) {
        if let Some(AuthorizationStatus::Authorized | AuthorizationStatus::Provisional) = status() {
            // Not the notification's own `send_blocking`: it gives up if the window
            // happens to be redrawing, as it does when a server crashes.
            if let Err(e) = blocking::send(Notification::new().title(title).message(text)) {
                eprintln!("Couldn't show a notification: {e}");
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::OsStr;
    use std::sync::Once;

    use tauri_winrt_notification::Toast;

    use crate::core::paths::Paths;

    const APP: &str = "nimblebrisk.Scamper";

    pub fn ask() {}

    pub fn blocked() -> bool {
        false
    }

    pub fn send(title: &str, text: &str) {
        static NAMED: Once = Once::new();
        NAMED.call_once(introduce);
        let _ = Toast::new(APP).title(title).text1(text).show();
    }

    /// Tell Windows our name and icon, for this user only.
    fn introduce() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let key = format!(r"HKCU\Software\Classes\AppUserModelId\{APP}");
        let set = |name: &str, value: &OsStr| {
            let _ = std::process::Command::new("reg")
                .args(["add", &key, "/v", name, "/f", "/d"])
                .arg(value)
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        };
        set("DisplayName", "Scamper".as_ref());
        // Windows wants the picture as a file.
        if let Ok(paths) = Paths::discover() {
            let icon = paths.root.join("scamper.png");
            if std::fs::write(&icon, include_bytes!("../../assets/icons/scamper.png")).is_ok() {
                set("IconUri", icon.as_os_str());
            }
        }
    }
}
