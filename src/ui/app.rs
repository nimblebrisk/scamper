//! The window: sidebar, current page, and what happens when it closes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::{
    self, CentralPanel, ColorImage, Context, CursorIcon, Frame, Id, Image, Margin, Modal, Panel, Rect,
    RichText, ScrollArea, Sense, TextureHandle, TextureOptions, Ui, ViewportCommand, WidgetInfo, Role,
    pos2, vec2,
};

use super::catalog::{Catalog, Load};
use super::create::CreateForm;
use super::server::{Action, ServerPage, status_text};
use super::theme::*;
use super::widgets::*;
use crate::core::catalog::{Kind, Version};
use crate::core::manager::Manager;
use crate::core::paths::Paths;
use crate::core::server::{Server, Status};
use crate::core::{Notify, process};

enum View {
    Create,
    Server(Box<ServerPage>),
}

/// The size Scamper opens at, if the screen has room.
pub const WINDOW: [f32; 2] = [1080.0, 700.0];
pub const SMALLEST_WINDOW: [f32; 2] = [880.0, 440.0];

/// Progress in checking the window against the screen.
enum Fit {
    Unchecked,
    Maximise { shown: bool },
    Done,
}

pub struct App {
    pub manager: Manager,
    catalog: Catalog,
    view: View,
    create: CreateForm,
    error: Option<String>,
    /// Set while we wait for servers to save before closing the window.
    closing: Option<Instant>,
    quit: bool,
    fit: Fit,
    logo: TextureHandle,
    /// Whether any server is running, for `quit_request`.
    running: Arc<AtomicBool>,
}

impl App {
    pub fn new(ctx: &Context, paths: Paths) -> Result<Self> {
        super::theme::apply(ctx);
        let repaint = ctx.clone();
        let notify: Notify = Arc::new(move || repaint.request_repaint());
        let manager = Manager::open(paths, notify.clone())?;
        let error = (!manager.problems.is_empty()).then(|| manager.problems.join("\n"));
        let view = match manager.servers.first() {
            Some(server) => View::Server(Box::new(ServerPage::new(server.clone()))),
            None => View::Create,
        };
        let app = Self {
            create: CreateForm::new(manager.total_memory_mb),
            catalog: Catalog::new(notify),
            manager,
            view,
            error,
            closing: None,
            quit: false,
            fit: Fit::Unchecked,
            logo: load_logo(ctx)?,
            running: Arc::default(),
        };
        #[cfg(target_os = "macos")]
        super::macos::before_quit(app.quit_request(ctx));
        Ok(app)
    }

    /// What to do when asked to quit without the window being closed. True means
    /// to wait: servers are running, so the window will save them and then close.
    /// Asking again quits right away, though `on_exit` still saves.
    pub fn quit_request(&self, ctx: &Context) -> impl Fn() -> bool + Send + Sync + use<> {
        let (ctx, running, asked) = (ctx.clone(), self.running.clone(), AtomicBool::new(false));
        move || {
            let wait = running.load(Relaxed) && !asked.swap(true, Relaxed);
            if wait {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            wait
        }
    }

    /// Supply a version list instead of downloading it.
    pub fn preset_versions(&self, kind: Kind, versions: Vec<Version>) {
        self.catalog.set(kind, Load::Ready(Arc::new(versions)));
    }

    /// Fill small screens, where part of the usual window would be out of reach.
    fn fit_to_screen(&mut self, ctx: &Context) {
        /// Room for a title bar and a taskbar, menu bar or dock.
        const SURROUNDINGS: f32 = 90.0;
        match self.fit {
            Fit::Unchecked => {
                // Not every system says how big the screen is.
                let Some(screen) = ctx.input(|i| i.viewport().monitor_size) else { return };
                let room = screen - vec2(40.0, SURROUNDINGS);
                if room.x >= WINDOW[0] && room.y >= WINDOW[1] {
                    self.fit = Fit::Done;
                    return;
                }
                // Where to go back to when it's no longer maximised.
                let size = room.min(WINDOW.into()).max(SMALLEST_WINDOW.into());
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                let left = ((screen.x - size.x) / 2.0).max(0.0);
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(left, 10.0)));
                self.fit = Fit::Maximise { shown: false };
                ctx.request_repaint();
            }
            // Windows forgets this if it's asked before the window has appeared.
            Fit::Maximise { shown: true } => {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
                self.fit = Fit::Done;
            }
            Fit::Maximise { shown: false } | Fit::Done => {}
        }
    }

    fn open(&mut self, id: &str) {
        if let Some(server) = self.manager.get(id) {
            self.view = View::Server(Box::new(ServerPage::new(server.clone())));
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        Panel::left("sidebar")
            .exact_size(244.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(SIDEBAR).inner_margin(Margin::same(12)))
            .show(ui, |ui| self.sidebar(ui));
        CentralPanel::default().frame(Frame::new().fill(BG)).show(ui, |ui| self.page(ui));

        let ctx = ui.ctx().clone();
        self.error_dialog(&ctx);
        self.closing_dialog(&ctx);
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            // A whole number of screen pixels to each drawn one, or the logo looks uneven.
            let drawn = self.logo.resolution_vec2();
            let pixels = ui.ctx().pixels_per_point();
            let scale = (26.0 * pixels / drawn.x).round().max(1.0) / pixels;
            ui.add(Image::new((self.logo.id(), drawn * scale)).alt_text("Scamper logo"));
            ui.label(RichText::new("Scamper").font(semibold(17.0)));
        });
        ui.add_space(10.0);

        let footer = 44.0;
        let list = ui.available_height() - footer;
        let mut open = None;
        ScrollArea::vertical().max_height(list).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for server in &self.manager.servers {
                let selected = matches!(&self.view, View::Server(p) if p.server.id == server.id);
                if server_row(ui, server, selected).clicked() && !selected {
                    open = Some(server.id.clone());
                }
            }
            if self.manager.servers.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    hint(ui, "Your servers will appear here.");
                });
            }
        });
        ui.add_space(6.0);
        if !self.manager.servers.is_empty() {
            let look = if matches!(self.view, View::Create) { Look::Secondary } else { Look::Quiet };
            if button(ui, look, Some(Icon::Plus), "New server").clicked() {
                self.view = View::Create;
            }
        }
        if let Some(id) = open {
            self.open(&id);
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        match &mut self.view {
            View::Create => {
                let first = self.manager.servers.is_empty();
                let total = self.manager.total_memory_mb;
                if let Some(new) = self.create.show(ui, &self.catalog, first, total) {
                    match self.manager.create(new) {
                        Ok(id) => {
                            self.create = CreateForm::new(total);
                            self.open(&id);
                        }
                        Err(e) => self.create.error = Some(format!("{e:#}")),
                    }
                }
            }
            View::Server(page) => {
                let Some(action) = page.show(ui, &self.manager) else { return };
                let server = page.server.clone();
                match action {
                    Action::Start => self.manager.start(&server),
                    Action::Stop => process::stop(&server),
                    Action::Restart => process::restart(&server),
                    Action::Kill => process::kill(&server),
                    Action::StopLeftover(pid) => process::stop_leftover(server, pid),
                    Action::Install => self.manager.install(&server),
                    Action::CancelInstall => self.manager.cancel_install(&server),
                    Action::Renamed => {
                        self.manager.servers.sort_by_key(|s| s.config().name.to_lowercase());
                    }
                    Action::Failed(why) => self.error = Some(why),
                    Action::Delete => match self.manager.delete(&server.id) {
                        Ok(()) => match self.manager.servers.first().map(|s| s.id.clone()) {
                            Some(id) => self.open(&id),
                            None => self.view = View::Create,
                        },
                        Err(e) => self.error = Some(format!("{e:#}")),
                    },
                }
            }
        }
    }

    fn error_dialog(&mut self, ctx: &Context) {
        let Some(error) = &self.error else { return };
        let mut close = false;
        let modal = dialog("error").show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new("Something went wrong").font(semibold(17.0)));
            ui.label(RichText::new(error).color(MUTED));
            ui.add_space(8.0);
            close = button(ui, Look::Secondary, None, "OK").clicked();
        });
        if close || modal.should_close() {
            self.error = None;
        }
    }

    /// Never drop a running server on the floor: save first, then close.
    pub fn handle_close(&mut self, ctx: &Context) {
        let asked = ctx.input(|i| i.viewport().close_requested());
        if asked && !self.quit && self.manager.live_count() > 0 {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.closing.is_none() {
                self.closing = Some(Instant::now());
                self.manager.stop_all();
            }
        }
        if self.closing.is_some() && !self.quit && self.manager.live_count() == 0 {
            self.quit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn closing_dialog(&mut self, ctx: &Context) {
        let Some(since) = self.closing else { return };
        dialog("closing").show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new("Saving your worlds").font(semibold(17.0)));
            let left = self.manager.live_count();
            let what = if left == 1 { "1 server is".into() } else { format!("{left} servers are") };
            ui.label(RichText::new(format!("{what} shutting down. Scamper will close when it's done.")).color(MUTED));
            if since.elapsed() > Duration::from_secs(20) {
                ui.add_space(8.0);
                ui.label(RichText::new("This is taking a while. Closing now loses anything not saved yet.").color(MUTED));
                if button(ui, Look::Danger, None, "Close anyway").clicked() {
                    self.manager.servers.iter().for_each(|s| process::kill(s));
                }
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        });
    }
}

fn load_logo(ctx: &Context) -> Result<TextureHandle> {
    let png = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icons/boot.png"))?;
    let size = [png.width as usize, png.height as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, &png.rgba);
    // Keep the drawing's pixels crisp.
    Ok(ctx.load_texture("logo", image, TextureOptions::NEAREST))
}

pub(super) fn dialog(id: &'static str) -> Modal {
    let frame = Frame::new().fill(RAISED).corner_radius(12).inner_margin(Margin::same(22));
    Modal::new(Id::unique(id)).frame(frame)
}

fn server_row(ui: &mut Ui, server: &Server, selected: bool) -> egui::Response {
    let name = server.config().name;
    let status = server.status();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(Role::Button, true, selected, format!("Open {name}"))
    });
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, RADIUS, if selected { HOVER } else { RAISED });
    }
    focus_ring(ui, rect.shrink(3.0), &response);

    let tile = Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), vec2(32.0, 32.0));
    block(ui.painter(), tile, &server.id);
    let left = rect.left() + 52.0;
    let width = rect.right() - left - 10.0;
    clipped_text(ui, pos2(left, rect.top() + 18.0), width, &name, medium(14.0), TEXT);

    let (text, color) = status_text(&status);
    let line = pos2(left, rect.top() + 35.0);
    let mut text = text.to_owned();
    if let Status::Running = status {
        let players = server.live(|l| l.players.len());
        if players > 0 {
            text = format!("{players} online");
        }
    }
    ui.painter().circle_filled(line + vec2(3.0, 0.5), 3.0, color);
    clipped_text(ui, line + vec2(13.0, 0.0), width - 13.0, &text, regular(12.5), MUTED);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.fit_to_screen(ctx);
        self.handle_close(ctx);
        self.running.store(self.manager.live_count() > 0, Relaxed);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
        // The window appears once its first frame has been drawn.
        if let Fit::Maximise { shown } = &mut self.fit {
            *shown = true;
            ui.ctx().request_repaint();
        }
    }

    /// The last chance to save, for when the app ends without its window being closed.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.manager.stop_all();
        let deadline = Instant::now() + Duration::from_secs(60);
        // A server that still hasn't stopped is left running, and offered again
        // next time, because ending it by force could lose part of a world.
        while self.manager.live_count() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
