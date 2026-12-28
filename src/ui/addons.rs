//! The Plugins or Mods tab.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::{
    CentralPanel, Frame, Margin, RichText, Role, ScrollArea, Sense, TextEdit, Ui, WidgetInfo, pos2, vec2,
};

use super::backups::{on_the_right, open_folder};
use super::server::Action;
use super::task::{Task, finish};
use super::theme::*;
use super::widgets::*;
use crate::core::addons::{self, Installed, Project};
use crate::core::server::{Server, Status};

#[derive(Default)]
pub struct AddonsPage {
    installed: Vec<Installed>,
    /// Installed files are listed at once, and their details filled in when they arrive.
    details: Option<Task<Result<Vec<Installed>>>>,
    text: String,
    /// When the text last changed, until it's been searched for.
    typed: Option<Instant>,
    searching: Option<Task<Result<Vec<Project>>>>,
    found: Option<Result<Vec<Project>, String>>,
    /// What's being changed, and the work itself.
    changing: Option<(String, Option<Task<Result<()>>>)>,
    /// Changes made while the server runs only count after a restart.
    needs_restart: bool,
}

impl AddonsPage {
    pub fn reload(&mut self, ui: &Ui, server: &Arc<Server>) {
        let before = std::mem::replace(&mut self.installed, addons::files(server));
        for item in &mut self.installed {
            // Keep showing what we knew while asking again.
            item.known = before.iter().find(|b| b.path == item.path).and_then(|b| b.known.clone());
        }
        let server = server.clone();
        self.details = Some(Task::new(ui.ctx(), move || addons::look_up(&server)));
    }

    fn search(&mut self, ui: &Ui, server: &Server) {
        let config = server.config();
        let text = self.text.clone();
        self.typed = None;
        self.searching = Some(Task::new(ui.ctx(), move || addons::search(config.kind, &config.version, &text)));
    }

    fn change(&mut self, ui: &Ui, what: String, work: impl FnOnce() -> Result<()> + Send + 'static) {
        self.changing = Some((what, Some(Task::new(ui.ctx(), work))));
    }

    pub fn show(&mut self, ui: &mut Ui, server: &Arc<Server>, status: &Status) -> Option<Action> {
        let mut action = None;
        if !status.is_live() {
            self.needs_restart = false;
        }
        // Not being able to look things up only means fewer details.
        if let Some(Ok(all)) = finish(&mut self.details) {
            self.installed = all;
        }
        if let Some(found) = finish(&mut self.searching) {
            self.found = Some(found.map_err(|e| format!("{e:#}")));
        }
        if let Some((_, task)) = &mut self.changing
            && let Some(result) = finish(task)
        {
            self.changing = None;
            self.needs_restart |= status.is_live();
            self.reload(ui, server);
            if let Err(e) = result {
                action = Some(Action::Failed(format!("{e:#}")));
            }
        }
        const PAUSE: Duration = Duration::from_millis(400);
        match self.typed {
            Some(t) if t.elapsed() >= PAUSE => self.search(ui, server),
            Some(t) => ui.ctx().request_repaint_after(PAUSE.saturating_sub(t.elapsed())),
            None if self.found.is_none() && self.searching.is_none() => self.search(ui, server),
            None => {}
        }

        CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(680.0));
                    if self.needs_restart && self.changing.is_none() {
                        ui.horizontal(|ui| {
                            ui.label("Restart the server to use the changes.");
                            if *status == Status::Running
                                && button(ui, Look::Secondary, Some(Icon::Restart), "Restart now").clicked()
                            {
                                self.needs_restart = false;
                                action = Some(Action::Restart);
                            }
                        });
                        ui.add_space(8.0);
                    }
                    let Some((folder, what)) = server.config().kind.addons() else { return };
                    self.show_installed(ui, server, status, what);
                    if button(ui, Look::Quiet, Some(Icon::Folder), "Open folder").clicked() {
                        action = open_folder(&server.dir.join(folder));
                    }
                    ui.add_space(18.0);
                    self.show_search(ui, server, what);
                });
            });
        });
        action
    }

    fn show_installed(&mut self, ui: &mut Ui, server: &Arc<Server>, status: &Status, what: &str) {
        let running = status.is_live();
        section(ui, "Installed");
        if self.installed.is_empty() {
            hint(ui, "Nothing yet. Find something below, or put files in the folder yourself.");
            return;
        }
        let newer: Vec<Installed> =
            self.installed.iter().filter(|i| i.known.as_ref().is_some_and(|k| k.newer().is_some())).cloned().collect();
        if running {
            hint(ui, &format!("Stop the server to update, turn off or remove {}.", what.to_lowercase()));
        } else if newer.len() > 1 && self.changing.is_none() {
            let label = format!("Update all {}", newer.len());
            if button(ui, Look::Secondary, None, &label).clicked() {
                let server = server.clone();
                self.change(ui, "all".into(), move || newer.iter().try_for_each(|i| addons::update(&server, i)));
            }
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for item in self.installed.clone() {
                self.installed_row(ui, server, &item, !running && self.changing.is_none());
            }
        });
    }

    fn installed_row(&mut self, ui: &mut Ui, server: &Arc<Server>, item: &Installed, enabled: bool) {
        let title = item.title();
        let rect = list_row(ui, 54.0, &title);
        let width = rect.width() - 230.0;
        clipped_text(ui, pos2(rect.left(), rect.top() + 18.0), width, &title, medium(14.0), if item.on { TEXT } else { FAINT });
        let newer = item.known.as_ref().and_then(|k| k.newer());
        let about = match (&item.known, newer) {
            (Some(k), Some(new)) => format!("{}  →  {new}", k.version),
            (Some(k), None) => k.version.clone(),
            (None, _) => "Added by hand".to_owned(),
        };
        clipped_text(ui, pos2(rect.left(), rect.top() + 37.0), width, &about, regular(12.5), MUTED);
        let busy = self.changing.as_ref().is_some_and(|(what, _)| *what == title || (what == "all" && newer.is_some()));
        let mut result = None;
        on_the_right(ui, rect, |ui| {
            if busy {
                ui.label(RichText::new("Updating…").color(MUTED));
                return;
            }
            ui.add_enabled_ui(enabled, |ui| {
                if icon_button(ui, Icon::Trash, &format!("Remove {title}")).clicked() {
                    result = Some(addons::remove(item));
                }
                let mut on = item.on;
                if toggle(ui, &mut on, &format!("Use {title}")).changed() {
                    result = Some(addons::switch(item, on));
                }
                if newer.is_some() && button(ui, Look::Secondary, None, "Update").clicked() {
                    let (server, item) = (server.clone(), item.clone());
                    self.change(ui, title.clone(), move || addons::update(&server, &item));
                }
            });
        });
        hairline(ui);
        if let Some(result) = result {
            // Already finished, but this way every result is handled in one place.
            self.change(ui, title, move || result);
        }
    }

    fn show_search(&mut self, ui: &mut Ui, server: &Arc<Server>, what: &str) {
        let config = server.config();
        section(ui, &format!("Find {}", what.to_lowercase()));
        let search = TextEdit::singleline(&mut self.text)
            .hint_text(RichText::new(format!("Search {} for Minecraft {}", what.to_lowercase(), config.version)).color(FAINT))
            .margin(Margin::symmetric(12, 9))
            .desired_width(f32::INFINITY);
        let search = ui.add(search);
        search.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search"));
        if search.changed() {
            self.typed = Some(Instant::now());
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            hint(ui, "From");
            ui.hyperlink_to(RichText::new("modrinth.com").small(), "https://modrinth.com");
            let warning = format!("·  {what} can do anything on this computer that you can, so choose ones you trust.");
            hint(ui, &warning);
        });
        ui.add_space(4.0);

        let found = match &self.found {
            None => {
                ui.label(RichText::new("Searching…").color(MUTED));
                return;
            }
            Some(Err(why)) => {
                notice(ui, RED, why);
                if button(ui, Look::Secondary, Some(Icon::Restart), "Try again").clicked() {
                    self.found = None;
                }
                return;
            }
            Some(Ok(found)) => found.clone(),
        };
        if found.is_empty() {
            ui.label(RichText::new(format!("Nothing found for Minecraft {}.", config.version)).color(MUTED));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for project in &found {
            self.found_row(ui, server, project);
        }
    }

    fn found_row(&mut self, ui: &mut Ui, server: &Arc<Server>, project: &Project) {
        let rect = list_row(ui, 62.0, &project.description);
        let text = vec2(rect.width() - 130.0, rect.height());
        let area = eframe::egui::Rect::from_min_size(rect.min, text);
        let link = ui.interact(area, ui.scope_id().with(("project", &project.id)), Sense::click());
        link.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("About {}", project.title)));
        let color = if link.hovered() || link.has_focus() { ACCENT } else { TEXT };
        clipped_text(ui, pos2(rect.left(), rect.top() + 20.0), text.x, &project.title, medium(14.0), color);
        let about = format!("{} downloads  ·  {}", count(project.downloads), project.description);
        clipped_text(ui, pos2(rect.left(), rect.top() + 40.0), text.x, &about, regular(12.5), MUTED);
        if link.on_hover_cursor(eframe::egui::CursorIcon::PointingHand).clicked() {
            ui.ctx().open_url(eframe::egui::OpenUrl::new_tab(project.page()));
        }

        let have = self.installed.iter().any(|i| i.known.as_ref().is_some_and(|k| k.project == project.id));
        let mut install = false;
        on_the_right(ui, rect, |ui| match &self.changing {
            Some((what, _)) if *what == project.title => {
                ui.label(RichText::new("Installing…").color(MUTED));
            }
            _ if have => {
                ui.label(RichText::new("Installed").color(MUTED));
            }
            changing => {
                ui.add_enabled_ui(changing.is_none(), |ui| {
                    let b = button(ui, Look::Secondary, None, "Install");
                    b.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Install {}", project.title)));
                    install = b.clicked();
                });
            }
        });
        hairline(ui);
        if install {
            let (server, id) = (server.clone(), project.id.clone());
            self.change(ui, project.title.clone(), move || addons::install(&server, &id).map(|_| ()));
        }
    }
}

fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{} K", n / 1_000),
        _ => format!("{:.1} M", n as f64 / 1e6),
    }
}
