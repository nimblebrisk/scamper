//! Each server's picture, or its block if it hasn't got one.

use eframe::egui::{ColorImage, Context, CornerRadius, Id, Image, Rect, TextureHandle, TextureOptions, Ui, vec2};

use super::widgets::block;
use crate::core::icon;
use crate::core::server::Server;

fn key(id: &str) -> Id {
    Id::unique(("server icon", id))
}

/// Read the picture again, after it may have changed.
pub fn refresh(ctx: &Context, server: &Server) {
    let texture = icon::load(server).map(|(size, colors)| {
        let image = ColorImage::from_rgba_unmultiplied(size, &colors);
        ctx.load_texture(format!("icon {}", server.id), image, TextureOptions::LINEAR)
    });
    ctx.data_mut(|d| match texture {
        Some(texture) => {
            d.insert_temp(key(&server.id), texture);
        }
        None => d.remove::<TextureHandle>(key(&server.id)),
    });
}

pub fn draw(ui: &Ui, rect: Rect, id: &str) {
    match ui.ctx().data(|d| d.get_temp::<TextureHandle>(key(id))) {
        Some(texture) => Image::new((texture.id(), vec2(64.0, 64.0)))
            .corner_radius(CornerRadius::same(4))
            .paint_at(ui, rect),
        None => block(ui.painter(), rect, id),
    }
}
