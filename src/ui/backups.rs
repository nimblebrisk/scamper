//! The Backups tab.

use std::sync::Arc;

use chrono::{DateTime, Local};
use eframe::egui::{
    Align, CentralPanel, ComboBox, DragValue, Frame, Layout, Margin, RichText, Role, ScrollArea, Ui,
    WidgetInfo, pos2,
};

use super::app::dialog;
use super::server::Action;
use super::theme::*;
use super::widgets::*;
use crate::core::backup::{self, Backup, Kind};
use crate::core::server::{Server, Status};

const HOW_OFTEN: &[(u32, &str)] =
    &[(0, "Never"), (1, "Every hour"), (3, "Every 3 hours"), (6, "Every 6 hours"), (12, "Every 12 hours"), (24, "Every day")];

#[derive(Default)]
pub struct BackupsPage {
    list: Vec<Backup>,
    /// The server's count of changes when `list` was read.
    seen: Option<u64>,
    restoring: Option<Backup>,
}

impl BackupsPage {
    /// Look again, in case files were added or removed outside Scamper.
    pub fn reload(&mut self) {
        self.seen = None;
    }

    pub fn show(&mut self, ui: &mut Ui, server: &Arc<Server>, status: &Status) -> Option<Action> {
        let changes = server.live(|l| l.backups_changed);
        if self.seen != Some(changes) {
            self.seen = Some(changes);
            self.list = backup::list(server);
        }
        let mut action = None;
        CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(680.0));
                    action = self.contents(ui, server, status);
                });
            });
        });
        self.restore_dialog(ui, server).or(action)
    }

    fn contents(&mut self, ui: &mut Ui, server: &Arc<Server>, status: &Status) -> Option<Action> {
        let mut action = None;
        let job = server.live(|l| l.job.clone());
        let ready = job.is_none() && matches!(status, Status::Running | Status::Stopped | Status::Crashed(_));
        ui.horizontal(|ui| {
            let now = ui.add_enabled_ui(ready, |ui| button(ui, Look::Primary, None, "Back up now")).inner;
            if now.clicked()
                && let Err(e) = backup::start(server, Kind::Manual)
            {
                action = Some(Action::Failed(format!("{e:#}")));
            }
            if button(ui, Look::Quiet, Some(Icon::Folder), "Open folder").clicked() {
                action = open_folder(&backup::folder(server));
            }
        });
        if let Some(job) = &job {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{}…", job.step)).color(MUTED));
            progress(ui, job.progress);
        } else {
            hint(ui, "Includes worlds, settings, and plugins or mods. Players can keep playing meanwhile.");
        }

        ui.add_space(16.0);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            section(ui, "Automatic backups");
            if let Err(e) = schedule(ui, server) {
                action = Some(Action::Failed(format!("{e:#}")));
            }
        });

        ui.add_space(20.0);
        section(ui, "Your backups");
        if self.list.is_empty() {
            hint(ui, "None yet.");
            return action;
        }
        let can_restore = job.is_none() && status.can_start();
        if !can_restore && status.is_live() {
            hint(ui, "Stop the server to restore one.");
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut delete = None;
        for backup in &self.list {
            match row(ui, backup, can_restore) {
                Some(Wish::Restore) => self.restoring = Some(backup.clone()),
                Some(Wish::Delete) => delete = Some(backup.clone()),
                None => {}
            }
        }
        if let Some(backup) = delete
            && let Err(e) = backup::delete(server, &backup)
        {
            action = Some(Action::Failed(format!("{e:#}")));
        }
        action
    }

    fn restore_dialog(&mut self, ui: &mut Ui, server: &Server) -> Option<Action> {
        let backup = self.restoring.clone()?;
        let mut action = None;
        let mut close = false;
        let modal = dialog("restore").show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(format!("Go back to {}?", when(backup.made))).font(semibold(17.0)));
            let text = format!(
                "{}'s worlds, settings, and plugins or mods will go back to how they were. Scamper backs up how they are now first, so you can undo this.",
                server.config().name
            );
            ui.label(RichText::new(text).color(MUTED));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if button(ui, Look::Primary, None, "Restore backup").clicked() {
                    action = Some(Action::Restore(backup.path.clone()));
                    close = true;
                }
                close |= button(ui, Look::Quiet, None, "Cancel").clicked();
            });
        });
        if close || modal.should_close() {
            self.restoring = None;
        }
        action
    }
}

/// These apply at once, as there's nothing to restart.
fn schedule(ui: &mut Ui, server: &Server) -> anyhow::Result<()> {
    let config = server.config();
    let (mut hours, mut keep) = (config.backup_hours, config.backup_keep);
    setting(ui, "How often", "Once someone has played, while the server runs or when it stops.", |ui| {
        let shown = HOW_OFTEN.iter().find(|(h, _)| *h == hours);
        let shown = shown.map_or(format!("Every {hours} hours"), |(_, name)| (*name).to_owned());
        let combo = ComboBox::from_id_salt("how often").width(150.0).selected_text(shown);
        let r = combo.show_ui(ui, |ui| {
            for (value, name) in HOW_OFTEN {
                ui.selectable_value(&mut hours, *value, *name);
            }
        });
        r.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "How often"));
    });
    if hours > 0 {
        setting(ui, "How many to keep", "The oldest automatic ones are deleted. Ones you made yourself stay.", |ui| {
            ui.add_sized([90.0, 32.0], DragValue::new(&mut keep).range(1..=100));
        });
    }
    if (hours, keep) != (config.backup_hours, config.backup_keep) {
        server.update_config(|c| (c.backup_hours, c.backup_keep) = (hours, keep))?;
    }
    Ok(())
}

enum Wish {
    Restore,
    Delete,
}

fn row(ui: &mut Ui, backup: &Backup, can_restore: bool) -> Option<Wish> {
    let mut wish = None;
    let kind = match backup.kind {
        Kind::Manual => "Made by you",
        Kind::Automatic => "Automatic",
        Kind::Update => "Before an update",
        Kind::Restore => "Before restoring another",
    };
    let made = when(backup.made);
    let about = format!("{kind}  ·  {}", backup::size_text(backup.size));
    let rect = list_row(ui, 54.0, &format!("{made}, {about}"));
    let width = rect.width() - 180.0;
    clipped_text(ui, pos2(rect.left(), rect.top() + 18.0), width, &made, medium(14.0), TEXT);
    clipped_text(ui, pos2(rect.left(), rect.top() + 37.0), width, &about, regular(12.5), MUTED);
    on_the_right(ui, rect, |ui| {
        if icon_button(ui, Icon::Trash, &format!("Delete backup from {made}")).clicked() {
            wish = Some(Wish::Delete);
        }
        let restore = ui.add_enabled_ui(can_restore, |ui| button(ui, Look::Secondary, None, "Restore"));
        if restore.inner.clicked() {
            wish = Some(Wish::Restore);
        }
    });
    hairline(ui);
    wish
}

/// `Today at 14:30`, `Yesterday at 09:05` or `3 March 2027 at 18:20`.
pub fn when(time: DateTime<Local>) -> String {
    let days = Local::now().date_naive().signed_duration_since(time.date_naive()).num_days();
    let day = match days {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => time.format("%-d %B %Y").to_string(),
    };
    format!("{day} at {}", time.format("%H:%M"))
}

pub fn open_folder(folder: &std::path::Path) -> Option<Action> {
    let opened = std::fs::create_dir_all(folder).and_then(|()| open::that_detached(folder));
    opened.err().map(|e| Action::Failed(format!("Couldn't open {}: {e}", folder.display())))
}

/// Lay out controls against the right edge of a row that's already been placed.
pub fn on_the_right(ui: &mut Ui, row: eframe::egui::Rect, controls: impl FnOnce(&mut Ui)) {
    let layout = Layout::right_to_left(Align::Center);
    let mut child = ui.new_child(eframe::egui::UiBuilder::new().max_rect(row).layout(layout));
    child.spacing_mut().item_spacing.x = 6.0;
    controls(&mut child);
}
