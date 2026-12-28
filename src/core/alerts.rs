//! Desktop notifications, for when Scamper isn't the window being looked at.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static JOINS: AtomicBool = AtomicBool::new(false);
static PROBLEMS: AtomicBool = AtomicBool::new(false);
static LOOKING: AtomicBool = AtomicBool::new(true);

pub fn allow(joins: bool, problems: bool) {
    JOINS.store(joins, Relaxed);
    PROBLEMS.store(problems, Relaxed);
}

/// Whether Scamper's window has the person's attention, so needn't call for it.
pub fn set_looking(looking: bool) {
    LOOKING.store(looking, Relaxed);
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
    use mac_usernotifications::{Notification, blocking, check_bundle};

    pub fn send(title: &str, text: &str) {
        // Only an app bundle may notify, so not a copy started with `cargo run`.
        if check_bundle().is_ok() && blocking::request_auth().unwrap_or(false) {
            let _ = Notification::new().title(title).message(text).send_blocking();
        }
    }
}

#[cfg(windows)]
mod system {
    use std::sync::Once;

    use tauri_winrt_notification::Toast;

    const APP: &str = "nimblebrisk.Scamper";

    pub fn send(title: &str, text: &str) {
        static NAMED: Once = Once::new();
        NAMED.call_once(introduce);
        let _ = Toast::new(APP).title(title).text1(text).show();
    }

    /// Tell Windows what to call us, for this user only.
    fn introduce() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let key = format!(r"HKCU\Software\Classes\AppUserModelId\{APP}");
        let _ = std::process::Command::new("reg")
            .args(["add", &key, "/v", "DisplayName", "/d", "Scamper", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}
