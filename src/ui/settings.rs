//! The Settings tab. Shows friendly names for the `server.properties` people
//! actually change, and only the ones this version of the server has.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use directories::UserDirs;
use eframe::egui::{
    ComboBox, CentralPanel, DragValue, Frame, Layout, Align, Margin, Panel, RichText, ScrollArea, TextEdit, Ui,
    WidgetInfo, Role,
};

use super::app::dialog;
use super::create::memory_slider;
use super::icons;
use super::server::Action;
use super::task::{Task, choose, finish, start_in};
use super::update::{Check, Offers};
use super::theme::*;
use super::widgets::*;
use crate::core::icon;
use crate::core::manager::Manager;
use crate::core::properties::Properties;
use crate::core::server::{Config, Server, Status};

pub struct SettingsPage {
    saved: Properties,
    config: Config,
    /// Changed properties that haven't been saved yet.
    edits: BTreeMap<&'static str, String>,
    name: String,
    memory_gb: f32,
    restart_after_crash: bool,
    picking: Option<Task<Option<PathBuf>>>,
    needs_restart: bool,
    confirm_delete: bool,
}

const GAME_MODES: &[(&str, &str)] = &[
    ("survival", "Survival"),
    ("creative", "Creative"),
    ("adventure", "Adventure"),
    ("spectator", "Spectator"),
];
const DIFFICULTIES: &[(&str, &str)] =
    &[("peaceful", "Peaceful"), ("easy", "Easy"), ("normal", "Normal"), ("hard", "Hard")];

impl SettingsPage {
    pub fn new(server: &Server) -> Self {
        let config = server.config();
        Self {
            saved: server.properties().unwrap_or_default(),
            name: config.name.clone(),
            memory_gb: config.memory_mb as f32 / 1024.0,
            restart_after_crash: config.restart_after_crash,
            picking: None,
            config,
            edits: BTreeMap::new(),
            needs_restart: false,
            confirm_delete: false,
        }
    }

    fn dirty(&self) -> bool {
        !self.edits.is_empty()
            || self.name.trim() != self.config.name
            || (self.memory_gb * 1024.0) as u32 != self.config.memory_mb
            || self.restart_after_crash != self.config.restart_after_crash
    }

    /// Pick up changes made on disk, unless that would throw away someone's edits.
    pub fn reload(&mut self, server: &Server) {
        if !server.status().is_live() {
            self.needs_restart = false;
        }
        if !self.dirty() {
            let fresh = Self::new(server);
            let picking = self.picking.take();
            *self = Self { needs_restart: self.needs_restart, confirm_delete: self.confirm_delete, picking, ..fresh };
        }
    }

    fn get(&self, key: &str) -> &str {
        self.edits.get(key).map(String::as_str).or(self.saved.get(key)).unwrap_or_default()
    }

    fn set(&mut self, key: &'static str, value: String) {
        if self.saved.get(key) == Some(value.as_str()) {
            self.edits.remove(key);
        } else {
            self.edits.insert(key, value);
        }
    }

    fn save(&mut self, server: &Server) -> Result<Option<Action>> {
        // Start from what's on disk now: the server may have changed other lines.
        let mut properties = server.properties()?;
        for (key, value) in &self.edits {
            properties.set(key, value.clone());
        }
        properties.save(&server.properties_path())?;
        let name = self.name.trim();
        let renamed = !name.is_empty() && name != self.config.name;
        let name = if renamed { name.to_owned() } else { self.config.name.clone() };
        let memory_mb = (self.memory_gb * 1024.0) as u32;
        server.update_config(|c| {
            c.name = name;
            c.memory_mb = memory_mb;
            c.restart_after_crash = self.restart_after_crash;
        })?;
        let running = server.status().is_live();
        let matters = !self.edits.is_empty() || memory_mb != self.config.memory_mb;
        let restart = self.needs_restart || (running && matters);
        *self = Self::new(server);
        self.needs_restart = restart;
        Ok(Some(Action::Renamed))
    }

    pub fn show(&mut self, ui: &mut Ui, server: &Server, status: &Status, manager: &Manager, offers: &Offers) -> Option<Action> {
        let mut action = self.picked_icon(ui, server);
        if self.dirty() || self.needs_restart {
            let bar = Frame::new().fill(RAISED).inner_margin(Margin::symmetric(28, 12));
            Panel::bottom("save").show_separator_line(false).frame(bar).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dirty = self.dirty();
                    ui.label(if dirty { "You have unsaved changes" } else { "Saved. Restart the server to use the new settings." });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !dirty {
                            if *status == Status::Running
                                && button(ui, Look::Primary, Some(Icon::Restart), "Restart now").clicked()
                            {
                                self.needs_restart = false;
                                action = Some(Action::Restart);
                            }
                            return;
                        }
                        if button(ui, Look::Primary, None, "Save").clicked() {
                            action = match self.save(server) {
                                Ok(done) => done,
                                Err(e) => Some(Action::Failed(format!("{e:#}"))),
                            };
                        }
                        if button(ui, Look::Quiet, None, "Discard").clicked() {
                            let restart = self.needs_restart;
                            *self = Self::new(server);
                            self.needs_restart = restart;
                        }
                    });
                });
            });
        }
        CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(680.0));
                    if let Some(a) = self.fields(ui, server, manager, offers) {
                        action = Some(a);
                    }
                    ui.add_space(26.0);
                    if let Some(a) = self.delete_section(ui, server, status) {
                        action = Some(a);
                    }
                });
            });
        });
        action
    }

    fn picked_icon(&mut self, ui: &Ui, server: &Server) -> Option<Action> {
        let picture = finish(&mut self.picking)??;
        let result = icon::set(server, &picture);
        icons::refresh(ui.ctx(), server);
        self.needs_restart |= server.status().is_live();
        result.err().map(|e| Action::Failed(format!("{e:#}")))
    }

    fn icon_row(&mut self, ui: &mut Ui, server: &Server) -> Option<Action> {
        let mut action = None;
        setting(ui, "Icon", "Shown here and in Minecraft's multiplayer list. Any picture works.", |ui| {
            if button(ui, Look::Secondary, None, "Choose picture").clicked() {
                self.picking = Some(choose(ui.ctx(), |d| {
                    start_in(d, UserDirs::picture_dir).set_title("Choose a picture").add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "gif"]).pick_file()
                }));
            }
            if icon::path(server).is_file() && icon_button(ui, Icon::Trash, "Remove icon").clicked() {
                action = icon::remove(server).err().map(|e| Action::Failed(format!("{e:#}")));
                icons::refresh(ui.ctx(), server);
                self.needs_restart |= server.status().is_live();
            }
        });
        action
    }

    fn version_row(&self, ui: &mut Ui, offers: &Offers) -> Option<Action> {
        let mut action = None;
        let config = &self.config;
        let build = config.build.as_ref().map(|b| format!(", build {b}")).unwrap_or_default();
        let about = format!("{} {}{build}", config.kind.label(), config.version);
        setting(ui, "Minecraft version", &about, |ui| {
            let text = match offers.check {
                _ if !offers.is_empty() => {
                    if button(ui, Look::Secondary, None, "Choose an update").clicked() {
                        action = Some(Action::AskUpdate);
                    }
                    return;
                }
                Check::NotAsked => {
                    if button(ui, Look::Secondary, None, "Check for updates").clicked() {
                        action = Some(Action::CheckUpdates);
                    }
                    return;
                }
                Check::Looking => "Checking for updates…",
                Check::Failed => "Couldn't check for updates",
                Check::Done => "Up to date",
            };
            ui.label(RichText::new(text).color(MUTED));
        });
        action
    }

    fn fields(&mut self, ui: &mut Ui, server: &Server, manager: &Manager, offers: &Offers) -> Option<Action> {
        ui.spacing_mut().item_spacing.y = 0.0;
        section(ui, "General");
        setting(ui, "Name", "Only shown in Scamper.", |ui| {
            let field = TextEdit::singleline(&mut self.name).char_limit(48).margin(Margin::symmetric(10, 7));
            let r = ui.add(field.desired_width(f32::INFINITY));
            r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Name"));
        });
        self.text(ui, "motd", "Message", "Shown under the server in Minecraft's multiplayer list.");
        let icon = self.icon_row(ui, server);
        let update = self.version_row(ui, offers);
        let total = manager.total_memory_mb as f32 / 1024.0;
        setting(ui, "Memory", "More helps with many players, mods or plugins.", |ui| {
            ui.spacing_mut().slider_width = 130.0;
            memory_slider(ui, &mut self.memory_gb, total);
        });
        setting(ui, "Start again after a crash", "Waits 10 seconds first, and gives up after a few tries.", |ui| {
            toggle(ui, &mut self.restart_after_crash, "Start again after a crash");
        });

        ui.add_space(22.0);
        section(ui, "Game");
        self.choice(ui, "gamemode", "Game mode", "For players joining for the first time.", GAME_MODES);
        self.choice(ui, "difficulty", "Difficulty", "", DIFFICULTIES);
        self.switch(ui, "hardcore", "Hardcore", "Players who die can only spectate.");
        self.switch(ui, "pvp", "Player combat", "Players can hurt each other.");
        self.number(ui, "view-distance", "View distance", "In chunks. Lower is easier on your computer.", 3, 32);
        self.number(ui, "simulation-distance", "Simulation distance", "How far away mobs and crops stay active, in chunks.", 3, 32);

        ui.add_space(22.0);
        section(ui, "Who can join");
        self.number(ui, "max-players", "Player limit", "", 1, 1000);
        self.switch(ui, "white-list", "Allowlist", "Only players you've added can join.");
        self.switch(ui, "online-mode", "Verify accounts", "Turning this off lets anyone join under any name, including yours.");
        self.number(ui, "server-port", "Port", "25565 is Minecraft's usual one. Each server needs its own.", 1024, 65535);
        let port = self.get("server-port").to_owned();
        let clash = manager.servers.iter().find(|s| s.id != server.id && s.port().to_string() == port);
        if let Some(other) = clash {
            let text = format!("{} uses this port too, so they can't run at the same time.", other.config().name);
            ui.label(RichText::new(text).small().color(AMBER));
        }

        if !self.saved.has("simulation-distance") {
            ui.add_space(10.0);
            hint(ui, "More settings may appear after the server's first start.");
        }
        icon.or(update)
    }

    fn switch(&mut self, ui: &mut Ui, key: &'static str, label: &str, about: &str) {
        if !self.saved.has(key) {
            return;
        }
        let mut on = self.get(key).eq_ignore_ascii_case("true");
        setting(ui, label, about, |ui| {
            if toggle(ui, &mut on, label).changed() {
                self.set(key, on.to_string());
            }
        });
    }

    fn number(&mut self, ui: &mut Ui, key: &'static str, label: &str, about: &str, min: u32, max: u32) {
        if !self.saved.has(key) {
            return;
        }
        let mut value: u32 = self.get(key).trim().parse().unwrap_or(min);
        setting(ui, label, about, |ui| {
            // Leave out-of-range values from hand-edited files alone until touched.
            let field = DragValue::new(&mut value).range(min..=max).clamp_existing_to_range(false);
            let r = ui.add_sized([90.0, 32.0], field);
            if r.changed() {
                self.set(key, value.to_string());
            }
        });
    }

    fn text(&mut self, ui: &mut Ui, key: &'static str, label: &str, about: &str) {
        if !self.saved.has(key) {
            return;
        }
        let mut value = self.get(key).to_owned();
        setting(ui, label, about, |ui| {
            let field = TextEdit::singleline(&mut value).margin(Margin::symmetric(10, 7));
            let r = ui.add(field.desired_width(f32::INFINITY));
            r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, label));
            if r.changed() {
                self.set(key, value);
            }
        });
    }

    fn choice(&mut self, ui: &mut Ui, key: &'static str, label: &str, about: &str, options: &[(&str, &str)]) {
        if !self.saved.has(key) {
            return;
        }
        // Before 1.14 these were numbers, in the same order as our lists.
        let current = self.get(key).to_owned();
        let index = current.parse::<usize>().ok();
        let shown = match index {
            Some(i) => options.get(i),
            None => options.iter().find(|(v, _)| *v == current),
        }
        .map_or(current.clone(), |(_, name)| (*name).to_owned());
        setting(ui, label, about, |ui| {
            let combo = ComboBox::from_id_salt(key).width(150.0).selected_text(shown.clone());
            let r = combo.show_ui(ui, |ui| {
                for (i, (value, name)) in options.iter().enumerate() {
                    if ui.selectable_label(*name == shown, *name).clicked() {
                        self.set(key, if index.is_some() { i.to_string() } else { (*value).to_owned() });
                    }
                }
            });
            r.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, label));
        });
    }

    pub fn delete_section(&mut self, ui: &mut Ui, server: &Server, status: &Status) -> Option<Action> {
        let idle = matches!(status, Status::Stopped | Status::Crashed(_) | Status::NotInstalled(_));
        section(ui, "Delete server");
        hint(ui, if idle { "Moves the server, its worlds and its backups to your computer's trash." } else { "Stop the server first." });
        let pressed = ui
            .add_enabled_ui(idle, |ui| button(ui, Look::Danger, Some(Icon::Trash), "Delete server").clicked())
            .inner;
        self.confirm_delete |= pressed;
        if !self.confirm_delete {
            return None;
        }

        let mut action = None;
        let mut close = false;
        let modal = dialog("delete").show(ui.ctx(), |ui| {
            ui.set_width(360.0);
            ui.label(RichText::new(format!("Delete {}?", server.config().name)).font(semibold(17.0)));
            ui.label(RichText::new("Its worlds, settings and backups go to your computer's trash, where you can still get them back.").color(MUTED));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if button(ui, Look::Danger, None, "Move to trash").clicked() {
                    action = Some(Action::Delete);
                    close = true;
                }
                close |= button(ui, Look::Quiet, None, "Cancel").clicked();
            });
        });
        if close || modal.should_close() {
            self.confirm_delete = false;
        }
        action
    }
}
