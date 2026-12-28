//! The Players tab: the allowlist, operators and bans.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    CentralPanel, Frame, Key, Margin, RichText, Role, ScrollArea, TextEdit, Ui, WidgetInfo, pos2,
};

use super::backups::on_the_right;
use super::server::Action;
use super::task::{Task, finish};
use super::theme::*;
use super::widgets::*;
use crate::core::players::{self, List, Player};
use crate::core::server::{Server, Status};

#[derive(Default)]
pub struct PlayersPage {
    read: Option<Instant>,
    allowlist: bool,
    allowed: Vec<Player>,
    operators: Vec<Player>,
    banned: Vec<Player>,
    allow: String,
    promote: String,
    adding: Option<Task<anyhow::Result<()>>>,
}

impl PlayersPage {
    pub fn reload(&mut self) {
        self.read = None;
    }

    pub fn show(&mut self, ui: &mut Ui, server: &Arc<Server>, status: &Status) -> Option<Action> {
        // The server writes these files itself, a moment after being told to.
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        if self.read.is_none_or(|t| t.elapsed() >= LOOK_AGAIN) {
            self.read = Some(Instant::now());
            self.allowlist = players::allowlist_is_on(server);
            self.allowed = players::read(server, List::Allowed);
            self.operators = players::read(server, List::Operators);
            self.banned = players::read(server, List::Banned);
        }
        if *status == Status::Running {
            ui.ctx().request_repaint_after(LOOK_AGAIN);
        }

        let mut result = Ok(());
        if let Some(done) = finish(&mut self.adding) {
            self.reload();
            result = done;
        }
        CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(680.0));
                    let changed = self.contents(ui, server, status);
                    if changed.is_err() {
                        result = changed;
                    }
                });
            });
        });
        result.err().map(|e| Action::Failed(format!("{e:#}")))
    }

    fn contents(&mut self, ui: &mut Ui, server: &Arc<Server>, status: &Status) -> anyhow::Result<()> {
        let mut result = Ok(());
        let ready = *status == Status::Running || status.can_start();
        if !ready {
            hint(ui, "You can make changes once the server has finished starting or stopping.");
            ui.add_space(8.0);
        }
        ui.add_enabled_ui(ready, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            section(ui, "Allowlist");
            let mut on = self.allowlist;
            setting(ui, "Only let these players join", "Turn this on before friends outside your home can connect.", |ui| {
                if toggle(ui, &mut on, "Only let these players join").changed() {
                    self.allowlist = on;
                    result = players::set_allowlist(server, on);
                }
            });
            let mut removed = None;
            for player in &self.allowed {
                if row(ui, player, "Remove") {
                    removed = Some((List::Allowed, player.name.clone()));
                }
            }
            if self.allowlist && self.allowed.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Nobody is on the list, so only operators can join.").small().color(AMBER));
            }
            self.adding_field(ui, server, List::Allowed);

            ui.add_space(24.0);
            section(ui, "Operators");
            hint(ui, "They can use every command in the game, including banning people. Choose only people you trust.");
            ui.add_space(4.0);
            for player in &self.operators {
                if row(ui, player, "Remove operator") {
                    removed = Some((List::Operators, player.name.clone()));
                }
            }
            self.adding_field(ui, server, List::Operators);

            ui.add_space(24.0);
            section(ui, "Banned players");
            if self.banned.is_empty() {
                hint(ui, "Nobody is banned.");
            }
            for player in &self.banned {
                if row(ui, player, "Unban") {
                    removed = Some((List::Banned, player.name.clone()));
                }
            }
            if let Some((list, name)) = removed {
                result = players::remove(server, list, &name);
                self.reload_soon(ui);
            }
        });
        result
    }

    fn adding_field(&mut self, ui: &mut Ui, server: &Arc<Server>, list: List) {
        ui.add_space(10.0);
        let busy = self.adding.is_some();
        let (text, hint, label) = match list {
            List::Operators => (&mut self.promote, "Minecraft name", "New operator"),
            _ => (&mut self.allow, "Minecraft name", "Player to allow"),
        };
        let mut wanted = None;
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                let field = TextEdit::singleline(text)
                    .hint_text(RichText::new(hint).color(FAINT))
                    .margin(Margin::symmetric(10, 8))
                    .desired_width(240.0);
                let field = ui.add(field);
                field.widget_info(|| WidgetInfo::labeled(Role::TextInput, !busy, label));
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let name = text.trim().to_owned();
                let press = match list {
                    List::Operators => "Make operator",
                    _ => "Add to allowlist",
                };
                let pressed = ui.add_enabled_ui(!name.is_empty(), |ui| button(ui, Look::Secondary, None, press)).inner;
                if !name.is_empty() && (entered || pressed.clicked()) {
                    text.clear();
                    wanted = Some(name);
                }
            });
        });
        if let Some(name) = wanted {
            let server = server.clone();
            self.adding = Some(Task::new(ui.ctx(), move || players::add(&server, list, &name)));
            self.reload_soon(ui);
        }
    }

    fn reload_soon(&mut self, ui: &Ui) {
        self.read = None;
        ui.ctx().request_repaint_after(Duration::from_millis(1100));
    }
}

fn row(ui: &mut Ui, player: &Player, undo: &str) -> bool {
    let height = if player.reason.is_some() { 54.0 } else { 44.0 };
    let rect = list_row(ui, height, &player.name);
    let width = rect.width() - 170.0;
    let middle = rect.center().y;
    match &player.reason {
        Some(reason) => {
            clipped_text(ui, pos2(rect.left(), middle - 9.0), width, &player.name, medium(14.0), TEXT);
            clipped_text(ui, pos2(rect.left(), middle + 10.0), width, reason, regular(12.5), MUTED);
        }
        None => clipped_text(ui, pos2(rect.left(), middle), width, &player.name, medium(14.0), TEXT),
    }
    let mut pressed = false;
    on_the_right(ui, rect, |ui| {
        let b = button(ui, Look::Quiet, None, undo);
        b.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{undo} {}", player.name)));
        pressed = b.clicked();
    });
    hairline(ui);
    pressed
}
