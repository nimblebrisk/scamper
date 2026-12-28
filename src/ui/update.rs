//! Moving a server to a newer version: what's on offer, and the window that asks.

use eframe::egui::{ComboBox, Context, RichText, Role, WidgetInfo};

use super::app::dialog;
use super::catalog::{Catalog, Load};
use super::theme::*;
use super::widgets::*;
use crate::core::catalog::{Kind, Stability, Version};
use crate::core::server::{Config, Status};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Check {
    #[default]
    NotAsked,
    Looking,
    Failed,
    Done,
}

/// Newer things than what's installed.
#[derive(Default)]
pub struct Offers {
    pub check: Check,
    /// Newest first.
    pub versions: Vec<Version>,
    /// A newer Paper or Fabric for the same Minecraft version.
    pub build: Option<String>,
}

impl Offers {
    /// What's known so far. Looks it up in the background the first time.
    pub fn find(catalog: &Catalog, config: &Config) -> Self {
        let load = catalog.get(config.kind);
        let check = match &load {
            Load::Loading => Check::Looking,
            Load::Failed(_) => Check::Failed,
            Load::Ready(_) => Check::Done,
        };
        let versions = match load {
            Load::Ready(all) => {
                let here = all.iter().position(|v| v.id == config.version);
                let snapshot = here.is_some_and(|i| all[i].stability == Stability::Snapshot);
                let newer = all[..here.unwrap_or(0)].iter();
                newer.filter(|v| snapshot || v.stability != Stability::Snapshot).cloned().collect()
            }
            _ => Vec::new(),
        };
        let build = catalog.build(config.kind, &config.version).filter(|b| config.build.as_ref() != Some(b));
        Self { check, versions, build }
    }

    /// Worth suggesting without being asked: finished versions only.
    pub fn suggested(&self, config: &Config) -> Option<String> {
        let stable = self.versions.iter().find(|v| v.stability == Stability::Stable);
        stable.map(|v| v.id.clone()).or(self.build.as_ref().map(|_| config.version.clone()))
    }

    pub fn is_empty(&self) -> bool {
        self.versions.is_empty() && self.build.is_none()
    }
}

pub enum Answer {
    Waiting,
    No,
    Update(String),
}

/// `choice` is the version selected so far.
pub fn ask(ctx: &Context, config: &Config, offers: &Offers, status: &Status, choice: &mut String) -> Answer {
    let mut answer = Answer::Waiting;
    let kind = config.kind.label();
    let modal = dialog("update").show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(format!("Update {}", config.name)).font(semibold(17.0)));
        let build = config.build.as_ref().map(|b| format!(", build {b}")).unwrap_or_default();
        ui.label(RichText::new(format!("It has {kind} {}{build} now.", config.version)).color(MUTED));
        ui.add_space(6.0);

        let label = |id: &str| {
            let version = offers.versions.iter().find(|v| v.id == id);
            match version {
                None => format!("{id}, newest build"),
                Some(v) if v.stability == Stability::Beta => format!("{id}  (beta)"),
                Some(_) => id.to_owned(),
            }
        };
        let combo = ComboBox::from_id_salt("update to").width(240.0).selected_text(label(choice)).show_ui(ui, |ui| {
            let same = offers.build.iter().map(|_| &config.version);
            for id in offers.versions.iter().map(|v| &v.id).chain(same) {
                if ui.selectable_label(choice == id, label(id)).clicked() {
                    *choice = id.clone();
                }
            }
        });
        combo.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "Update to"));
        ui.add_space(4.0);

        if *choice != config.version {
            ui.label(format!("Everyone who joins will need Minecraft {choice}. Worlds can't go back to an older version, so Scamper makes a backup first."));
            if let Some((_, what)) = config.kind.addons() {
                let what = what.to_lowercase();
                let text = format!("Some {what} may not work with it yet. Check for updates in the {} tab afterwards.", if config.kind == Kind::Paper { "Plugins" } else { "Mods" });
                ui.label(RichText::new(text).color(MUTED));
            }
            if offers.versions.iter().any(|v| v.id == *choice && v.stability != Stability::Stable) {
                ui.label(RichText::new("This version isn't finished. It may have bugs that damage worlds.").color(AMBER));
            }
        } else {
            ui.label(format!("Brings the latest fixes to {kind}. Players don't need to change anything. Scamper makes a backup first."));
        }
        if status.is_live() {
            ui.label(RichText::new("Stop the server first.").color(AMBER));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let go = ui.add_enabled_ui(status.can_start(), |ui| button(ui, Look::Primary, None, "Back up and update"));
            if go.inner.clicked() {
                answer = Answer::Update(choice.clone());
            }
            if button(ui, Look::Quiet, None, "Cancel").clicked() {
                answer = Answer::No;
            }
        });
    });
    match answer {
        Answer::Waiting if modal.should_close() => Answer::No,
        other => other,
    }
}
