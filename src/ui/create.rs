//! The "New server" page.

use std::path::PathBuf;

use directories::UserDirs;
use eframe::egui::{
    self, ComboBox, CursorIcon, RichText, ScrollArea, Sense, Slider, Stroke, StrokeKind, TextEdit,
    Ui, WidgetInfo, Role, pos2, vec2,
};

use super::catalog::{Catalog, Load};
use super::task::{Task, choose, finish, start_in};
use super::theme::*;
use super::widgets::*;
use crate::core::catalog::{Kind, Stability, Version};
use crate::core::manager::NewServer;
use crate::core::world::{self, World};

/// A world to start from, instead of a new one.
struct Import {
    path: PathBuf,
    world: Result<World, String>,
}

pub struct CreateForm {
    name: String,
    kind: Kind,
    /// `None` follows the recommended version.
    version: Option<String>,
    snapshots: bool,
    memory_gb: f32,
    eula: bool,
    seed: String,
    import: Option<Import>,
    choosing: Option<Task<Option<PathBuf>>>,
    pub error: Option<String>,
}

impl CreateForm {
    pub fn new(total_memory_mb: u32) -> Self {
        let half = total_memory_mb as f32 / 1024.0 / 2.0;
        Self {
            name: String::new(),
            kind: Kind::Paper,
            version: None,
            snapshots: false,
            memory_gb: (half.min(4.0) * 2.0).floor().max(2.0) / 2.0,
            eula: false,
            seed: String::new(),
            import: None,
            choosing: None,
            error: None,
        }
    }

    /// Returns the server to create once the person presses the button.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        catalog: &Catalog,
        first: bool,
        total_memory_mb: u32,
    ) -> Option<NewServer> {
        let mut created = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(40, 36)).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(600.0));
                ui.heading(if first { "Set up your first server" } else { "New server" });
                let intro = "Scamper downloads everything it needs, including Java.";
                ui.label(RichText::new(intro).color(MUTED));
                ui.add_space(20.0);
                created = self.fields(ui, catalog, total_memory_mb);
            });
        });
        created
    }

    fn fields(&mut self, ui: &mut Ui, catalog: &Catalog, total_mb: u32) -> Option<NewServer> {
        let label = ui.label(RichText::new("Name").font(medium(14.0)));
        ui.add(
            TextEdit::singleline(&mut self.name)
                .hint_text(RichText::new("Friends SMP").color(FAINT))
                .char_limit(48)
                .margin(egui::Margin::symmetric(12, 9))
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
        ui.add_space(14.0);

        ui.label(RichText::new("Type").font(medium(14.0)));
        ui.columns_const(|columns: &mut [Ui; 3]| {
            for (ui, kind) in columns.iter_mut().zip(Kind::ALL) {
                if kind_card(ui, kind, self.kind == kind).clicked() && self.kind != kind {
                    self.kind = kind;
                    self.version = None;
                    self.snapshots = false;
                }
            }
        });
        ui.add_space(14.0);

        ui.label(RichText::new("Minecraft version").font(medium(14.0)));
        let version = self.version_picker(ui, catalog);
        ui.add_space(14.0);

        ui.label(RichText::new("World").font(medium(14.0)));
        self.world_picker(ui, catalog, version.as_deref());
        ui.add_space(14.0);

        ui.label(RichText::new("Memory").font(medium(14.0)));
        let total_gb = total_mb as f32 / 1024.0;
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 90.0).max(100.0);
            memory_slider(ui, &mut self.memory_gb, total_gb);
        });
        if self.memory_gb > total_gb * 0.75 {
            let warning = "That leaves little for the rest of your computer.";
            ui.label(RichText::new(warning).small().color(AMBER));
        } else {
            hint(ui, &format!("This computer has {total_gb:.0} GB. 4 GB suits a small group of friends."));
        }
        ui.add_space(18.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.checkbox(&mut self.eula, "I accept the");
            ui.hyperlink_to("Minecraft EULA", "https://aka.ms/MinecraftEULA");
        });
        ui.add_space(10.0);

        if let Some(error) = &self.error {
            notice(ui, RED, error);
            ui.add_space(6.0);
        }

        let missing = if self.name.trim().is_empty() {
            Some("Give your server a name first")
        } else if version.is_none() {
            Some("Choose a version first")
        } else if self.import.as_ref().is_some_and(|i| i.world.is_err()) {
            Some("Choose a different world first")
        } else if !self.eula {
            Some("Mojang requires you to accept the EULA first")
        } else {
            None
        };
        let pressed = ui
            .horizontal(|ui| {
                let ready = missing.is_none();
                let create = ui.add_enabled_ui(ready, |ui| button(ui, Look::Primary, None, "Create server"));
                if let Some(missing) = missing {
                    ui.add_space(6.0);
                    hint(ui, missing);
                }
                create.inner.clicked()
            })
            .inner;
        if !pressed {
            return None;
        }
        Some(NewServer {
            name: self.name.trim().to_owned(),
            kind: self.kind,
            version: version?,
            memory_mb: (self.memory_gb * 1024.0) as u32,
            eula_accepted: self.eula,
            seed: self.seed.trim().to_owned(),
            world: self.import.as_ref().map(|i| i.path.clone()),
        })
    }

    fn world_picker(&mut self, ui: &mut Ui, catalog: &Catalog, version: Option<&str>) {
        if let Some(Some(path)) = finish(&mut self.choosing) {
            let world = world::inspect(&path).map_err(|e| format!("{e:#}"));
            self.import = Some(Import { path, world });
        }
        let Some(import) = &self.import else {
            let seed = TextEdit::singleline(&mut self.seed)
                .hint_text(RichText::new("Seed (leave empty for a random world)").color(FAINT))
                .margin(egui::Margin::symmetric(12, 9))
                .desired_width(f32::INFINITY);
            ui.add(seed).widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Seed"));
            ui.horizontal(|ui| {
                hint(ui, "Or use one you have:");
                if button(ui, Look::Secondary, Some(Icon::Folder), "World folder").clicked() {
                    let saves = saves_folder();
                    self.choosing = Some(choose(ui.ctx(), move |d| {
                        let d = d.set_title("Choose a world's folder");
                        match saves {
                            Some(saves) => d.set_directory(saves),
                            None => d,
                        }
                        .pick_folder()
                    }));
                }
                if button(ui, Look::Secondary, None, "Zip file").clicked() {
                    self.choosing = Some(choose(ui.ctx(), |d| {
                        start_in(d, UserDirs::download_dir).set_title("Choose a zip file with a world in it").add_filter("Zip files", &["zip"]).pick_file()
                    }));
                }
            });
            return;
        };

        match &import.world {
            Ok(world) => {
                let from = world.version.as_ref().map(|v| format!(", last played in Minecraft {v}")).unwrap_or_default();
                ui.label(format!("{}{from}", world.name));
                hint(ui, "Scamper makes a copy. Your original stays as it is.");
                // Only when we know both, as opening it in an older version ruins it.
                let place = |id: &str| match catalog.get(Kind::Vanilla) {
                    Load::Ready(all) => all.iter().position(|v| v.id == id),
                    _ => None,
                };
                if let (Some(theirs), Some(ours)) = (world.version.as_deref(), version)
                    && let (Some(theirs), Some(ours)) = (place(theirs), place(ours))
                    && theirs < ours
                {
                    ui.label(RichText::new("That's newer than the version you chose. Opening it there could damage the copy, so choose a newer version.").small().color(AMBER));
                }
            }
            Err(why) => notice(ui, RED, why),
        }
        if button(ui, Look::Quiet, None, "Use a new world instead").clicked() {
            self.import = None;
        }
    }

    fn version_picker(&mut self, ui: &mut Ui, catalog: &Catalog) -> Option<String> {
        let versions = match catalog.get(self.kind) {
            Load::Ready(versions) => versions,
            Load::Loading => {
                ui.label(RichText::new("Looking up versions…").color(MUTED));
                return None;
            }
            Load::Failed(why) => {
                notice(ui, RED, &why);
                if button(ui, Look::Secondary, Some(Icon::Restart), "Try again").clicked() {
                    catalog.retry(self.kind);
                }
                return None;
            }
        };

        let recommended = versions.iter().find(|v| v.stability == Stability::Stable);
        let current = self
            .version
            .as_ref()
            .and_then(|id| versions.iter().find(|v| v.id == *id))
            .or(recommended)
            .or(versions.first())?
            .clone();

        ui.horizontal(|ui| {
            let combo = ComboBox::from_id_salt("version").width(240.0).selected_text(&current.id);
            let opened = combo.show_ui(ui, |ui| {
                for v in versions.iter() {
                    if v.stability == Stability::Snapshot && !self.snapshots {
                        continue;
                    }
                    if ui.selectable_label(v.id == current.id, version_label(v, recommended)).clicked() {
                        self.version = Some(v.id.clone());
                    }
                }
            });
            opened.response.widget_info(|| {
                WidgetInfo::labeled(Role::ComboBox, true, "Minecraft version")
            });
            if versions.iter().any(|v| v.stability == Stability::Snapshot) {
                ui.add_space(8.0);
                ui.checkbox(&mut self.snapshots, "Show snapshots");
            }
        });
        match current.stability {
            Stability::Stable => {
                hint(ui, &format!("Everyone who joins needs to play on Minecraft {} too.", current.id));
            }
            Stability::Beta => {
                let text = format!(
                    "{} for {} is still in beta. It may have bugs, so don't use it for a world you'd hate to lose.",
                    self.kind.label(),
                    current.id
                );
                ui.label(RichText::new(text).small().color(AMBER));
            }
            Stability::Snapshot => {
                let text = "Snapshots are unfinished and can damage worlds.";
                ui.label(RichText::new(text).small().color(AMBER));
            }
        }
        Some(current.id)
    }
}

/// Where Minecraft keeps single-player worlds.
fn saves_folder() -> Option<PathBuf> {
    let dirs = directories::BaseDirs::new()?;
    let game = if cfg!(target_os = "macos") {
        dirs.data_dir().join("minecraft")
    } else if cfg!(windows) {
        dirs.data_dir().join(".minecraft")
    } else {
        dirs.home_dir().join(".minecraft")
    };
    Some(game.join("saves")).filter(|p| p.is_dir())
}

fn version_label(version: &Version, recommended: Option<&Version>) -> String {
    match version.stability {
        _ if Some(version) == recommended => format!("{}  (recommended)", version.id),
        Stability::Beta => format!("{}  (beta)", version.id),
        _ => version.id.clone(),
    }
}

pub fn memory_slider(ui: &mut Ui, gb: &mut f32, total_gb: f32) -> egui::Response {
    let max = total_gb.floor().max(2.0);
    ui.add(Slider::new(gb, 1.0..=max).step_by(0.5).fixed_decimals(1).suffix(" GB")).accessible_name("Memory")
}

fn kind_card(ui: &mut Ui, kind: Kind, selected: bool) -> egui::Response {
    let size = vec2(ui.available_width(), 84.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(Role::RadioButton, true, selected, kind.label())
    });
    let (fill, stroke) = match (selected, response.hovered()) {
        (true, _) => (tint(ACCENT, BG, 0.1), Stroke::new(1.5, ACCENT)),
        (false, true) => (HOVER, Stroke::new(1.0, HOVER)),
        (false, false) => (RAISED, Stroke::new(1.0, RAISED)),
    };
    ui.painter().rect(rect, RADIUS, fill, stroke, StrokeKind::Inside);
    focus_ring(ui, rect, &response);
    let left = rect.left() + 14.0;
    ui.painter().text(
        pos2(left, rect.top() + 13.0),
        egui::Align2::LEFT_TOP,
        kind.label(),
        semibold(15.0),
        TEXT,
    );
    let blurb = ui.painter().layout(kind.blurb().to_owned(), regular(12.5), MUTED, rect.width() - 28.0);
    ui.painter().galley(pos2(left, rect.top() + 36.0), blurb, MUTED);
    response.on_hover_cursor(CursorIcon::PointingHand)
}
