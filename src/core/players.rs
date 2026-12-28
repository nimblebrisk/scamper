//! Who may join, who is in charge and who is banned. A running server is asked to
//! make changes. For a stopped one, Scamper changes its files.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use super::log::is_player_name;
use super::process;
use super::server::{Server, Status, write_atomic};
use super::net;

const PROFILES: &str = "https://api.mojang.com/users/profiles/minecraft/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Allowed,
    Operators,
    Banned,
}

impl List {
    fn file(self, server: &Server) -> PathBuf {
        server.dir.join(match self {
            List::Allowed => "whitelist.json",
            List::Operators => "ops.json",
            List::Banned => "banned-players.json",
        })
    }

    fn commands(self) -> (&'static str, &'static str) {
        match self {
            List::Allowed => ("whitelist add", "whitelist remove"),
            List::Operators => ("op", "deop"),
            List::Banned => ("ban", "pardon"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub name: String,
    /// Why they were banned, if anyone said.
    pub reason: Option<String>,
}

fn entries(server: &Server, list: List) -> Result<Vec<Value>> {
    let file = list.file(server);
    match std::fs::read(&file) {
        Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Ok(Vec::new()),
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("{} is damaged", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("Couldn't read {}", file.display())),
    }
}

fn name(entry: &Value) -> Option<&str> {
    entry.get("name")?.as_str().filter(|n| !n.is_empty())
}

/// In alphabetical order.
pub fn read(server: &Server, list: List) -> Vec<Player> {
    let mut players: Vec<Player> = entries(server, list)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            // What the server writes when nobody gave a reason.
            let reason = e.get("reason").and_then(Value::as_str).filter(|r| *r != "Banned by an operator.");
            Some(Player { name: name(e)?.to_owned(), reason: reason.map(str::to_owned) })
        })
        .collect();
    players.sort_by_key(|p| p.name.to_lowercase());
    players
}

pub fn remove(server: &Server, list: List, player: &str) -> Result<()> {
    match server.status() {
        Status::Running => process::command(server, &format!("{} {player}", list.commands().1)),
        Status::Stopped | Status::Crashed(_) => {
            let mut all = entries(server, list)?;
            all.retain(|e| !name(e).is_some_and(|n| n.eq_ignore_ascii_case(player)));
            save(server, list, &all)?;
        }
        _ => bail!("Wait until the server has finished starting or stopping"),
    }
    Ok(())
}

/// May take a moment: for a stopped server, Mojang has to be asked who this is.
pub fn add(server: &Arc<Server>, list: List, player: &str) -> Result<()> {
    if !is_player_name(player) {
        bail!("“{player}” isn't a Minecraft name");
    }
    match server.status() {
        Status::Running => {
            process::command(server, &format!("{} {player}", list.commands().0));
            return Ok(());
        }
        Status::Stopped | Status::Crashed(_) => {}
        _ => bail!("Wait until the server has finished starting or stopping"),
    }
    if !server.properties()?.flag("online-mode", true) {
        bail!("Start the server first. It has to add players itself while Verify accounts is off.");
    }

    #[derive(Deserialize)]
    struct Profile {
        id: String,
        name: String,
    }
    let profile: Profile = net::find_json(&format!("{PROFILES}{player}"))?
        .with_context(|| format!("Nobody in Minecraft: Java Edition is called {player}"))?;
    let id = with_dashes(&profile.id).context("Unexpected reply from Mojang")?;
    let mut all = entries(server, list)?;
    if all.iter().any(|e| e.get("uuid").and_then(Value::as_str) == Some(id.as_str())) {
        return Ok(());
    }
    let mut entry = json!({ "uuid": id, "name": profile.name });
    match list {
        List::Allowed => {}
        List::Operators => {
            entry["level"] = 4.into();
            entry["bypassesPlayerLimit"] = false.into();
        }
        List::Banned => bail!("Start the server to ban someone"),
    }
    all.push(entry);
    save(server, list, &all)
}

fn save(server: &Server, list: List, entries: &[Value]) -> Result<()> {
    write_atomic(&list.file(server), &serde_json::to_vec_pretty(entries)?)
}

fn with_dashes(id: &str) -> Option<String> {
    let plain = id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    plain.then(|| [&id[..8], &id[8..12], &id[12..16], &id[16..20], &id[20..]].join("-"))
}

pub fn allowlist_is_on(server: &Server) -> bool {
    server.properties().is_ok_and(|p| p.flag("white-list", false))
}

pub fn set_allowlist(server: &Server, on: bool) -> Result<()> {
    match server.status() {
        // The server updates its own file when told to.
        Status::Running => process::command(server, if on { "whitelist on" } else { "whitelist off" }),
        Status::Stopped | Status::Crashed(_) => {
            let mut properties = server.properties()?;
            properties.set("white-list", on.to_string());
            properties.save(&server.properties_path())?;
        }
        _ => bail!("Wait until the server has finished starting or stopping"),
    }
    Ok(())
}
