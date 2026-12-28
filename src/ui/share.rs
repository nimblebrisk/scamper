//! The "Invite friends" window: ways for people to reach a server.

use std::sync::Arc;

use eframe::egui::{Context, Frame, Margin, RichText, Role, ScrollArea, TextEdit, Ui, WidgetInfo};

use super::app::dialog;
use super::theme::*;
use super::widgets::*;
use crate::core::players;
use crate::core::server::{Server, Status};
use crate::core::sharing::{self, Router};

pub struct Share {
    allowlist: bool,
    tailscale: Option<String>,
    address: String,
    /// Asked to open the router while anyone could join.
    confirm: bool,
}

pub enum Outcome {
    Open,
    Closed,
    Failed(String),
}

/// How friends type an address: Minecraft assumes port 25565.
pub fn with_port(host: &str, port: u16) -> String {
    if port == 25565 { host.to_owned() } else { format!("{host}:{port}") }
}

impl Share {
    pub fn new(server: &Server) -> Self {
        Self {
            allowlist: players::allowlist_is_on(server),
            tailscale: sharing::tailscale_ip().map(|ip| ip.to_string()),
            address: server.config().public_address,
            confirm: false,
        }
    }

    pub fn show(&mut self, ctx: &Context, server: &Arc<Server>, lan: Option<&str>) -> Outcome {
        let mut result = Ok(());
        let mut close = false;
        let modal = dialog("share").show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(RichText::new("Invite friends").font(semibold(17.0)));
            let tallest = (ui.ctx().content_rect().height() - 150.0).max(200.0);
            // Full height from the start, or it visibly grows as it opens.
            ScrollArea::vertical().max_height(tallest).min_scrolled_height(tallest).show(ui, |ui| {
                // Leaves room for the scroll bar.
                Frame::new().inner_margin(Margin { right: 14, ..Margin::ZERO }).show(ui, |ui| {
                    result = self.contents(ui, server, lan);
                });
            });
            ui.add_space(6.0);
            close = button(ui, Look::Primary, None, "Done").clicked();
        });
        if let Err(e) = result {
            return Outcome::Failed(format!("{e:#}"));
        }
        if close || modal.should_close() { Outcome::Closed } else { Outcome::Open }
    }

    fn contents(&mut self, ui: &mut Ui, server: &Arc<Server>, lan: Option<&str>) -> anyhow::Result<()> {
        let mut result = Ok(());
        let port = server.port();
        let version = server.config().version;
        ui.label(RichText::new(format!("They need Minecraft: Java Edition {version}, and an address that reaches this computer. In Minecraft they choose Multiplayer, then Add Server.")).color(MUTED));
        ui.add_space(6.0);

        if self.allowlist {
            hint(ui, "The allowlist is on. Add your friends in the Players tab so they can join.");
        } else {
            card(ui, |ui| {
                ui.label(RichText::new("The allowlist is off, so anyone who finds the address can join. Turn it on before letting in friends from outside your home.").color(AMBER));
                if button(ui, Look::Secondary, None, "Turn on the allowlist").clicked() {
                    result = players::set_allowlist(server, true);
                    self.allowlist = result.is_ok();
                }
            });
        }

        ui.add_space(8.0);
        section(ui, "In your home");
        match lan {
            Some(ip) => copyable(ui, &with_port(ip, port)),
            None => {
                hint(ui, "This computer isn't connected to a network.");
            }
        }

        ui.add_space(8.0);
        section(ui, "Anywhere else");
        hint(ui, "Choose whichever suits you. You only need one.");
        self.router(ui, server, &mut result);
        self.playit(ui, server, port, &mut result);
        self.tailscale(ui, port);
        result
    }

    fn router(&mut self, ui: &mut Ui, server: &Arc<Server>, result: &mut anyhow::Result<()>) {
        let mut on = server.config().open_router;
        let running = server.status() == Status::Running;
        let state = server.live(|l| l.router.clone());
        let mut open = None;
        card(ui, |ui| {
            setting(ui, "Open your router", "Free, and nothing to install. Works with many home routers.", |ui| {
                if toggle(ui, &mut on, "Open your router").changed() {
                    self.confirm = on && !self.allowlist;
                    open = (!self.confirm).then_some(on);
                }
            });
            ui.add_space(6.0);
            if self.confirm {
                ui.label(RichText::new("The allowlist is off. Anyone on the internet could join while the server runs.").color(AMBER));
                ui.horizontal(|ui| {
                    if button(ui, Look::Danger, None, "Open it anyway").clicked() {
                        self.confirm = false;
                        open = Some(true);
                    }
                    if button(ui, Look::Quiet, None, "Cancel").clicked() {
                        self.confirm = false;
                    }
                });
                return;
            }
            match state {
                Router::Open(address) => {
                    copyable(ui, &address);
                    hint(ui, "This is your home's internet address, so share it only with friends.");
                }
                Router::Working if on => {
                    hint(ui, "Asking your router…");
                }
                Router::Failed(why) if on => {
                    ui.label(RichText::new(why).small().color(AMBER));
                    if running && button(ui, Look::Secondary, Some(Icon::Restart), "Try again").clicked() {
                        sharing::open_router(server.clone());
                    }
                }
                _ if on && !running => {
                    hint(ui, "The address appears here once the server is running.");
                }
                _ => {
                    hint(ui, "It's only open while the server runs.");
                }
            }
        });
        if let Some(on) = open {
            *result = server.update_config(|c| c.open_router = on);
            if on {
                sharing::open_router(server.clone());
            }
        }
    }

    fn playit(&mut self, ui: &mut Ui, server: &Server, port: u16, result: &mut anyhow::Result<()>) {
        card(ui, |ui| {
            ui.label(RichText::new("Use playit.gg").font(medium(14.0)));
            hint(ui, "A free service that works with any router and hides your home's address. You install its app and make an account.");
            ui.label("1.  Install the app from their website, then follow its steps to connect it to your account.");
            if button(ui, Look::Secondary, None, "Open playit.gg").clicked() {
                ui.ctx().open_url(eframe::egui::OpenUrl::new_tab("https://playit.gg/download"));
            }
            ui.label(format!("2.  Add a Minecraft Java tunnel there, with the local port {port}."));
            let label = ui.label("3.  Paste the address it gives you, so Scamper can show it on the server's page.");
            let field = TextEdit::singleline(&mut self.address)
                .hint_text(RichText::new("example.joinmc.link").color(FAINT))
                .margin(Margin::symmetric(10, 8))
                .char_limit(253)
                .desired_width(f32::INFINITY);
            let field = ui.add(field).labelled_by(label.id);
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "playit.gg address"));
            if field.changed() {
                let address = self.address.trim().to_owned();
                *result = server.update_config(|c| c.public_address = address);
            }
        });
    }

    fn tailscale(&self, ui: &mut Ui, port: u16) {
        card(ui, |ui| {
            ui.label(RichText::new("Use Tailscale").font(medium(14.0)));
            hint(ui, "A free private network, and the safest choice for a few close friends. Each of them installs it too.");
            match &self.tailscale {
                Some(ip) => {
                    ui.label("Tailscale is running on this computer. Share it with your friends' accounts, then give them this address:");
                    copyable(ui, &with_port(ip, port));
                }
                None => {
                    ui.label("Install it here, invite your friends to share this computer, then come back for the address.");
                    if button(ui, Look::Secondary, None, "Open tailscale.com").clicked() {
                        ui.ctx().open_url(eframe::egui::OpenUrl::new_tab("https://tailscale.com/download"));
                    }
                }
            }
        });
    }
}

fn card(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let frame = Frame::new().fill(BG).corner_radius(RADIUS).inner_margin(Margin::symmetric(14, 12));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        contents(ui);
    });
}

fn copyable(ui: &mut Ui, address: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(address).font(mono(14.0)));
        if icon_button(ui, Icon::Copy, &format!("Copy {address}")).clicked() {
            ui.ctx().copy_text(address.to_owned());
        }
    });
}
