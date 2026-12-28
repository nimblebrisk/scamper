//! One server's page: header, tabs, console and how to join.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, CentralPanel, Color32, CursorIcon, Frame, Key, Layout, Margin, Modifiers, Panel, Rect,
    RichText, ScrollArea, Sense, TextEdit, TextFormat, Ui, WidgetInfo, Role, pos2, vec2,
};

use super::addons::AddonsPage;
use super::backups::{BackupsPage, open_folder};
use super::catalog::Catalog;
use super::icons;
use super::players::PlayersPage;
use super::settings::SettingsPage;
use super::share::{Outcome, Share, with_port};
use super::theme::*;
use super::update::{self, Answer, Offers};
use super::widgets::*;
use crate::core::log::{Level, LogLine, is_player_name};
use crate::core::manager::Manager;
use crate::core::server::{Server, Status};
use crate::core::process;
use crate::core::sharing::{self, Router};

/// Something the page wants done, handled by the app.
pub enum Action {
    Start,
    Stop,
    Restart,
    Kill,
    StopLeftover(u32),
    Install,
    /// Give up on what's being done to its files.
    Cancel,
    Update(String),
    Restore(PathBuf),
    /// These two are handled by the page itself.
    AskUpdate,
    CheckUpdates,
    Renamed,
    Delete,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Console,
    Players,
    Addons,
    Backups,
    Settings,
}

pub struct ServerPage {
    pub server: Arc<Server>,
    tab: Tab,
    settings: SettingsPage,
    players: PlayersPage,
    addons: AddonsPage,
    backups: BackupsPage,
    share: Option<Share>,
    /// The version chosen in the update window, while it's open.
    updating: Option<String>,
    check_updates: bool,
    /// What to look for in the console, while searching.
    find: Option<String>,
    command: String,
    history: Vec<String>,
    /// Position in `history` while pressing the up arrow.
    recall: Option<usize>,
    invite: String,
    copied: Option<(String, Instant)>,
    lan: Option<String>,
    tailscale: Option<String>,
    /// Port, player limit and allowlist, refreshed when the status changes.
    facts: Facts,
    seen: Option<Status>,
}

#[derive(Default)]
struct Facts {
    port: u16,
    max_players: u32,
    allowlist: bool,
}

pub fn status_text(status: &Status) -> (&'static str, Color32) {
    match status {
        Status::NotInstalled(None) => ("Not set up", FAINT),
        Status::NotInstalled(Some(_)) => ("Setup failed", RED),
        Status::Installing => ("Setting up", AMBER),
        Status::Stopped => ("Stopped", FAINT),
        Status::Starting => ("Starting", AMBER),
        Status::Running => ("Running", ACCENT),
        Status::Stopping => ("Stopping", AMBER),
        Status::Crashed(_) => ("Stopped with an error", RED),
        Status::Detached(_) => ("Running in background", AMBER),
    }
}

impl ServerPage {
    pub fn new(server: Arc<Server>) -> Self {
        Self {
            settings: SettingsPage::new(&server),
            server,
            tab: Tab::Console,
            players: PlayersPage::default(),
            addons: AddonsPage::default(),
            backups: BackupsPage::default(),
            share: None,
            updating: None,
            check_updates: false,
            find: None,
            command: String::new(),
            history: Vec::new(),
            recall: None,
            invite: String::new(),
            copied: None,
            lan: None,
            tailscale: None,
            facts: Facts::default(),
            seen: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, manager: &Manager, catalog: &Catalog, look_for_updates: bool) -> Option<Action> {
        let status = self.server.status();
        let config = self.server.config();
        let offers = if config.installed && (look_for_updates || self.check_updates) {
            Offers::find(catalog, &config)
        } else {
            Offers::default()
        };
        let action = self.contents(ui, manager, &status, &offers);
        let action = self.windows(ui, &status, &offers).or(action)?;
        match action {
            Action::AskUpdate => {
                let first = offers.versions.first().map(|v| v.id.clone());
                self.updating = offers.suggested(&config).or(first);
                None
            }
            Action::CheckUpdates => {
                self.check_updates = true;
                None
            }
            other => Some(other),
        }
    }

    /// Whichever window is open over the page.
    fn windows(&mut self, ui: &mut Ui, status: &Status, offers: &Offers) -> Option<Action> {
        if let Some(share) = &mut self.share {
            match share.show(ui.ctx(), &self.server, self.lan.as_deref()) {
                Outcome::Open => {}
                Outcome::Closed => {
                    self.share = None;
                    self.refresh();
                }
                Outcome::Failed(why) => return Some(Action::Failed(why)),
            }
        }
        if let Some(choice) = &mut self.updating {
            match update::ask(ui.ctx(), &self.server.config(), offers, status, choice) {
                Answer::Waiting => {}
                Answer::No => self.updating = None,
                Answer::Update(version) => {
                    self.updating = None;
                    return Some(Action::Update(version));
                }
            }
        }
        None
    }

    fn contents(&mut self, ui: &mut Ui, manager: &Manager, status: &Status, offers: &Offers) -> Option<Action> {
        if self.seen.as_ref().map(std::mem::discriminant) != Some(std::mem::discriminant(status)) {
            self.seen = Some(status.clone());
            self.refresh();
        }

        let mut action = None;
        Panel::top("header")
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 0 }))
            .show(ui, |ui| action = self.header(ui, status, offers));

        if *status == Status::Installing {
            let job = self.server.live(|l| l.job.clone());
            let (step, progress) = job.map_or((String::new(), None), |j| (j.step, j.progress));
            CentralPanel::default().frame(Frame::new().inner_margin(28)).show(ui, |ui| {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(step).font(medium(15.0)));
                    if let Some(p) = progress {
                        ui.label(RichText::new(format!("{:.0}%", p * 100.0)).color(MUTED));
                    }
                });
                super::widgets::progress(ui, progress);
                if !self.server.config().installed {
                    hint(ui, "This only happens once per server.");
                }
            });
            return action;
        }
        if matches!(status, Status::NotInstalled(_)) {
            CentralPanel::default().frame(Frame::new().inner_margin(28)).show(ui, |ui| {
                ui.set_max_width(460.0);
                if let Some(a) = self.settings.delete_section(ui, &self.server, status) {
                    action = Some(a);
                }
            });
            return action;
        }

        match self.tab {
            Tab::Console => {
                Panel::right("rail")
                    .exact_size(248.0)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(Frame::new().inner_margin(Margin { left: 8, right: 10, top: 20, bottom: 20 }))
                    .show(ui, |ui| {
                        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                            // The rest of the right margin, where the scroll bar goes.
                            Frame::new().inner_margin(Margin { right: 18, ..Margin::ZERO }).show(ui, |ui| {
                                if let Some(a) = self.rail(ui, status) {
                                    action = Some(a);
                                }
                            });
                        });
                    });
                CentralPanel::default()
                    .frame(Frame::new().inner_margin(Margin { left: 28, right: 12, top: 20, bottom: 24 }))
                    .show(ui, |ui| self.console(ui, status));
            }
            Tab::Players => action = self.players.show(ui, &self.server, status).or(action),
            Tab::Addons => action = self.addons.show(ui, &self.server, status).or(action),
            Tab::Backups => action = self.backups.show(ui, &self.server, status).or(action),
            Tab::Settings => {
                let shown = self.settings.show(ui, &self.server, status, manager, offers);
                if let Some(a) = shown {
                    self.refresh();
                    action = Some(a);
                }
            }
        }
        action
    }

    fn refresh(&mut self) {
        let p = self.server.properties().unwrap_or_default();
        self.facts = Facts {
            port: self.server.port(),
            max_players: p.number("max-players", 20),
            allowlist: p.flag("white-list", false),
        };
        self.lan = sharing::lan_ip().map(|ip| ip.to_string());
        self.tailscale = sharing::tailscale_ip().map(|ip| ip.to_string());
        self.players.reload();
        self.settings.reload(&self.server);
    }

    fn header(&mut self, ui: &mut Ui, status: &Status, offers: &Offers) -> Option<Action> {
        let mut action = None;
        let config = self.server.config();
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
            icons::draw(ui, rect, &self.server.id);
            ui.add_space(6.0);

            // Lay the buttons out first so a long name shortens instead of pushing them off.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                action = self.controls(ui, status);
                if let Some(version) = offers.suggested(&config)
                    && matches!(status, Status::Stopped | Status::Crashed(_) | Status::Running)
                {
                    let newer = version != config.version;
                    let label = if newer { format!("Update to {version}") } else { "Update".to_owned() };
                    if button(ui, Look::Quiet, None, &label).clicked() {
                        action = Some(Action::AskUpdate);
                    }
                }
                ui.add_space(8.0);
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                let x = area.left();
                clipped_text(ui, pos2(x, area.top() + 14.0), area.width(), &config.name, semibold(21.0), TEXT);
                let (text, color) = status_text(status);
                let mut line = format!("{} {}  ·  {text}", config.kind.label(), config.version);
                if let Some(ready) = self.server.live(|l| l.ready_at)
                    && *status == Status::Running
                {
                    line += &format!(" for {}", duration(ready.elapsed()));
                }
                ui.painter().circle_filled(pos2(x + 4.0, area.top() + 38.5), 3.5, color);
                clipped_text(ui, pos2(x + 15.0, area.top() + 38.0), area.width() - 15.0, &line, regular(13.5), MUTED);
            });
        });

        match status {
            Status::Crashed(why) => {
                ui.add_space(6.0);
                notice(ui, RED, why);
            }
            Status::NotInstalled(Some(why)) => {
                ui.add_space(6.0);
                notice(ui, RED, why);
            }
            Status::Detached(_) => {
                ui.add_space(6.0);
                notice(
                    ui,
                    AMBER,
                    "Scamper closed unexpectedly while this server was running. Shut it down to manage it here again.",
                );
            }
            _ => {}
        }
        let restart_at = self.server.live(|l| l.restart_at);
        if let Some(at) = restart_at {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let left = at.saturating_duration_since(Instant::now()).as_secs() + 1;
                ui.label(format!("Starting again in {left} s"));
                if button(ui, Look::Quiet, None, "Don't start again").clicked() {
                    self.server.cancel_restart();
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }

        if !matches!(status, Status::NotInstalled(_) | Status::Installing) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 22.0;
                let addons = config.kind.addons().map(|(_, label)| (Tab::Addons, label));
                let all = [Some((Tab::Console, "Console")), Some((Tab::Players, "Players")), addons];
                let all = all.into_iter().chain([Some((Tab::Backups, "Backups")), Some((Tab::Settings, "Settings"))]);
                for (which, label) in all.flatten() {
                    if tab(ui, self.tab == which, label).clicked() && self.tab != which {
                        self.tab = which;
                        match which {
                            Tab::Console => {}
                            Tab::Players => self.players.reload(),
                            Tab::Addons => self.addons.reload(ui, &self.server),
                            Tab::Backups => self.backups.reload(),
                            Tab::Settings => self.settings.reload(&self.server),
                        }
                    }
                }
            });
            ui.spacing_mut().item_spacing.y = 0.0;
            hairline(ui);
        }
        // Below the tabs, so they don't move just as someone goes to click one.
        if let Some(problem) = self.server.live(|l| l.problem.clone()) {
            ui.add_space(12.0);
            notice(ui, RED, &problem);
            ui.add_space(4.0);
            if button(ui, Look::Quiet, None, "Dismiss").clicked() {
                self.server.dismiss_problem();
            }
        }
        action
    }

    /// Placed right to left, so the main button comes first.
    fn controls(&self, ui: &mut Ui, status: &Status) -> Option<Action> {
        match status {
            Status::Stopped | Status::Crashed(_) => {
                // Files mustn't change while they're being backed up.
                let free = self.server.live(|l| l.job.is_none());
                let start = ui.add_enabled_ui(free, |ui| button(ui, Look::Primary, Some(Icon::Play), "Start"));
                start.inner.clicked().then_some(Action::Start)
            }
            Status::Starting | Status::Running => {
                let stop = button(ui, Look::Secondary, Some(Icon::Stop), "Stop").clicked();
                let restart = *status == Status::Running
                    && button(ui, Look::Quiet, Some(Icon::Restart), "Restart").clicked();
                stop.then_some(Action::Stop).or(restart.then_some(Action::Restart))
            }
            Status::Stopping => {
                let since = self.server.live(|l| l.stopping_since);
                if since.is_some_and(|t| t.elapsed() > Duration::from_secs(15)) {
                    let force = button(ui, Look::Danger, None, "Force stop")
                        .on_hover_text("Stops at once. Anything not saved yet is lost.");
                    return force.clicked().then_some(Action::Kill);
                }
                if since.is_some() {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                ui.add_enabled_ui(false, |ui| button(ui, Look::Secondary, None, "Stopping…"));
                None
            }
            Status::Detached(pid) => button(ui, Look::Primary, Some(Icon::Stop), "Shut it down")
                .clicked()
                .then_some(Action::StopLeftover(*pid)),
            Status::NotInstalled(_) => button(ui, Look::Primary, Some(Icon::Restart), "Set up")
                .clicked()
                .then_some(Action::Install),
            Status::Installing => {
                button(ui, Look::Quiet, None, "Cancel").clicked().then_some(Action::Cancel)
            }
        }
    }

    fn console(&mut self, ui: &mut Ui, status: &Status) {
        let accepts = matches!(status, Status::Starting | Status::Running);
        Panel::bottom("command")
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin { top: 10, ..Margin::ZERO }))
            .show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if self.find.is_some() { "Stop searching" } else { "Search the console" };
                    let clicked = icon_button(ui, Icon::Search, label).clicked();
                    let shortcut = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F));
                    if clicked || (shortcut && self.find.is_none()) {
                        self.find = if self.find.is_some() { None } else { Some(String::new()) };
                    }
                    ui.add_enabled_ui(accepts, |ui| self.command_line(ui, accepts));
                });
            });
        if let Some(find) = &mut self.find {
            let mut close = false;
            Panel::top("find")
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin { bottom: 10, ..Margin::ZERO }))
                .show(ui, |ui| {
                    let field = TextEdit::singleline(find)
                        .hint_text(RichText::new("Show only lines with…").color(FAINT))
                        .margin(Margin::symmetric(14, 9))
                        .desired_width(f32::INFINITY);
                    let field = ui.add(field);
                    field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search the console for"));
                    if find.is_empty() && ui.memory(|m| m.focused().is_none()) {
                        field.request_focus();
                    }
                    let free = field.lost_focus() || ui.memory(|m| m.focused().is_none());
                    close = free && ui.input(|i| i.key_pressed(Key::Escape));
                });
            if close {
                self.find = None;
            }
        }
        let find = self.find.as_deref().map(str::to_lowercase).filter(|f| !f.trim().is_empty());

        let frame = Frame::new().fill(SIDEBAR).corner_radius(RADIUS).inner_margin(Margin::symmetric(14, 10));
        CentralPanel::default().frame(frame).show(ui, |ui| {
            // The lines to show, or all of them.
            let matching: Option<Vec<usize>> = find.map(|find| {
                self.server.live(|l| {
                    let lines = l.log.iter().enumerate();
                    lines.filter(|(_, line)| line.text.to_lowercase().contains(&find)).map(|(i, _)| i).collect()
                })
            });
            let total = matching.as_ref().map_or_else(|| self.server.live(|l| l.log.len()), Vec::len);
            if total == 0 {
                ui.centered_and_justified(|ui| {
                    let text = match status {
                        _ if matching.is_some() => "Nothing in the console matches that.",
                        Status::Starting => "Starting…",
                        Status::Detached(_) => "The console isn't available for a server started earlier.",
                        _ => "Press Start and the server's messages will show up here.",
                    };
                    ui.label(RichText::new(text).color(FAINT));
                });
                return;
            }
            ui.style_mut().interaction.selectable_labels = true;
            ui.spacing_mut().item_spacing.y = 3.0;
            let height = ui.text_style_height(&egui::TextStyle::Monospace);
            // Only the visible lines are laid out, so thousands cost nothing.
            ScrollArea::both().auto_shrink(false).stick_to_bottom(true).show_rows(ui, height, total, |ui, rows| {
                let lines: Vec<LogLine> = self.server.live(|l| match &matching {
                    Some(all) => all[rows].iter().filter_map(|i| l.log.get(*i)).cloned().collect(),
                    None => l.log.range(rows.start..rows.end.min(l.log.len())).cloned().collect(),
                });
                for line in &lines {
                    ui.add(egui::Label::new(console_line(line)).extend());
                }
            });
        });
    }

    fn command_line(&mut self, ui: &mut Ui, accepts: bool) {
        let hint = if accepts { "Type a command, such as: say Hello" } else { "Start the server to type commands" };
        let edit = TextEdit::singleline(&mut self.command)
            .font(mono(13.0))
            .hint_text(RichText::new(hint).font(mono(13.0)).color(FAINT))
            .margin(Margin::symmetric(14, 10))
            .desired_width(f32::INFINITY);
        let response = ui.add(edit);
        response.widget_info(|| WidgetInfo::labeled(Role::TextInput, accepts, "Command"));

        if response.has_focus() {
            let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
            let last = self.history.len().checked_sub(1);
            let next = match (up, down, self.recall) {
                (true, _, None) => last,
                (true, _, Some(i)) => Some(i.saturating_sub(1)),
                (_, true, Some(i)) if Some(i) < last => Some(i + 1),
                (_, true, Some(_)) => {
                    self.command.clear();
                    None
                }
                (_, _, same) => same,
            };
            if (up || down) && next != self.recall {
                self.recall = next;
                if let Some(i) = next {
                    self.command = self.history[i].clone();
                }
            }
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let command = std::mem::take(&mut self.command);
            if !command.trim().is_empty() {
                process::command(&self.server, &command);
                if self.history.last() != Some(&command) {
                    self.history.push(command);
                }
            }
            self.recall = None;
            response.request_focus();
        }
    }

    fn rail(&mut self, ui: &mut Ui, status: &Status) -> Option<Action> {
        ui.spacing_mut().interact_size.y = 20.0;
        let port = self.facts.port;
        section(ui, "Join address");
        self.address(ui, "On this computer", "localhost", port);
        if let Some(lan) = self.lan.clone() {
            self.address(ui, "On your home network", &lan, port);
        }
        // Friends elsewhere: whichever ways have been set up in the share window.
        if let Router::Open(address) = self.server.live(|l| l.router.clone()) {
            self.copy_row(ui, "On the internet", address);
        }
        let public = self.server.config().public_address;
        if !public.is_empty() {
            self.copy_row(ui, "Through playit.gg", public);
        }
        if let Some(ip) = self.tailscale.clone() {
            self.address(ui, "On Tailscale", &ip, port);
        }
        if button(ui, Look::Secondary, None, "Invite friends").clicked() {
            self.share = Some(Share::new(&self.server));
        }
        ui.add_space(18.0);

        let players = self.server.live(|l| l.players.clone());
        let running = *status == Status::Running;
        ui.horizontal(|ui| {
            section(ui, "Players");
            if running {
                let count = format!("{} of {}", players.len(), self.facts.max_players);
                ui.label(RichText::new(count).color(MUTED));
            }
        });
        if players.is_empty() {
            hint(ui, if running { "Nobody is online." } else { "Players show up here while the server runs." });
        }
        for name in &players {
            self.player(ui, name);
        }
        if running && self.facts.allowlist {
            let field = TextEdit::singleline(&mut self.invite)
                .hint_text(RichText::new("Add to allowlist").color(FAINT))
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY);
            let done = ui.add(field).lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if done && is_player_name(self.invite.trim()) {
                process::command(&self.server, &format!("whitelist add {}", self.invite.trim()));
                self.invite.clear();
            }
        }
        ui.add_space(18.0);

        if status.is_live() {
            section(ui, "Usage");
            let (memory, cpu) = self.server.live(|l| (l.memory, l.cpu));
            let gb = memory as f32 / 1024.0 / 1024.0 / 1024.0;
            fact(ui, "Memory", &format!("{gb:.1} GB"));
            fact(ui, "Processor", &format!("{cpu:.0}%"));
            ui.add_space(18.0);
        }

        section(ui, "Files");
        let mut failed = None;
        let mut open = |folder: PathBuf| failed = open_folder(&folder);
        ui.horizontal(|ui| {
            if button(ui, Look::Secondary, Some(Icon::Folder), "Server").clicked() {
                open(self.server.dir.clone());
            }
            if let Some((folder, label)) = self.server.config().kind.addons()
                && button(ui, Look::Secondary, Some(Icon::Folder), label).clicked()
            {
                open(self.server.dir.join(folder));
            }
        });
        failed
    }

    fn address(&mut self, ui: &mut Ui, label: &str, host: &str, port: u16) {
        self.copy_row(ui, label, with_port(host, port));
    }

    /// Click anywhere on the row to copy.
    fn copy_row(&mut self, ui: &mut Ui, label: &str, address: String) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Copy {address}")));
        ui.painter().rect_filled(rect, RADIUS, if response.hovered() { HOVER } else { RAISED });
        focus_ring(ui, rect, &response);
        let x = rect.left() + 12.0;
        clipped_text(ui, pos2(x, rect.top() + 14.0), 180.0, label, regular(12.5), MUTED);
        clipped_text(ui, pos2(x, rect.top() + 31.0), rect.width() - 44.0, &address, mono(13.0), TEXT);

        let copied = matches!(&self.copied, Some((a, t)) if *a == address && t.elapsed() < Duration::from_secs(2));
        let (glyph, color) = if copied { (Icon::Check, ACCENT) } else { (Icon::Copy, MUTED) };
        icon(ui.painter(), pos2(rect.right() - 18.0, rect.center().y), glyph, color);
        if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Copy").clicked() {
            ui.ctx().copy_text(address.clone());
            ui.ctx().request_repaint_after(Duration::from_secs(2));
            self.copied = Some((address, Instant::now()));
        }
    }

    fn player(&self, ui: &mut Ui, name: &str) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        ui.painter().circle_filled(pos2(rect.left() + 5.0, rect.center().y), 3.0, ACCENT);
        clipped_text(ui, pos2(rect.left() + 16.0, rect.center().y), rect.width() - 52.0, name, regular(14.0), TEXT);

        let spot = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(28.0, 26.0));
        let response = ui.interact(spot, ui.scope_id().with(("player", name)), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Options for {name}")));
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(spot, RADIUS, HOVER);
        }
        icon(ui.painter(), spot.center(), Icon::More, MUTED);
        egui::Popup::menu(&response).show(|ui| {
            for (label, command) in [
                ("Make operator", format!("op {name}")),
                ("Remove operator", format!("deop {name}")),
                ("Kick", format!("kick {name}")),
                ("Ban", format!("ban {name}")),
            ] {
                if ui.button(label).clicked() {
                    process::command(&self.server, &command);
                }
            }
        });
    }
}

fn fact(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(20.0);
        ui.label(RichText::new(label).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(value));
    });
}

fn console_line(line: &LogLine) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let format = |color| TextFormat::simple(mono(13.0), color);
    if !line.time.is_empty() {
        job.append(&line.time, 0.0, format(FAINT));
        job.append("  ", 0.0, format(FAINT));
    }
    let color = match line.level {
        Level::Info => Color32::from_rgb(0xc9, 0xce, 0xd6),
        Level::Warn => AMBER,
        Level::Error => RED,
        Level::Command => ACCENT,
        Level::Note => FAINT,
    };
    let text = if line.level == Level::Command { format!("> {}", line.text) } else { line.text.clone() };
    job.append(&text, 0.0, format(color));
    job
}

fn duration(d: Duration) -> String {
    let minutes = d.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "less than a minute".into(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}
