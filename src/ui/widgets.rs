//! The handful of custom controls Scamper uses.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Layout, Painter, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, Role, pos2, vec2,
};

use super::theme::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// The one main action on screen.
    Primary,
    Secondary,
    /// No background until hovered.
    Quiet,
    Danger,
}

#[derive(Clone, Copy)]
pub enum Icon {
    Play,
    Stop,
    Restart,
    Plus,
    Folder,
    Copy,
    Check,
    Trash,
    More,
    Search,
    Gear,
}

pub fn icon(painter: &Painter, center: Pos2, kind: Icon, color: Color32) {
    let line = Stroke::new(1.5, color);
    let at = |x: f32, y: f32| pos2(center.x + x, center.y + y);
    match kind {
        Icon::Play => {
            let points = vec![at(-3.5, -5.0), at(5.0, 0.0), at(-3.5, 5.0)];
            painter.add(Shape::convex_polygon(points, color, Stroke::new(1.0, color)));
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_center_size(center, vec2(9.0, 9.0)), 1.5, color);
        }
        Icon::Restart => {
            let angle = |i: i32| (-50.0 + i as f32 * 14.0).to_radians();
            let arc = (0..=20).map(|i| at(angle(i).cos() * 5.0, angle(i).sin() * 5.0)).collect();
            painter.line(arc, line);
            painter.line(vec![at(3.4, -7.0), at(3.6, -3.6), at(0.2, -3.6)], line);
        }
        Icon::Plus => {
            painter.line_segment([at(-5.0, 0.0), at(5.0, 0.0)], line);
            painter.line_segment([at(0.0, -5.0), at(0.0, 5.0)], line);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    at(-6.5, -4.5),
                    at(-2.0, -4.5),
                    at(-0.5, -2.5),
                    at(6.5, -2.5),
                    at(6.5, 5.0),
                    at(-6.5, 5.0),
                ],
                line,
            ));
        }
        Icon::Copy => {
            let square = |x: f32, y: f32| Rect::from_min_size(at(x, y), vec2(7.5, 7.5));
            painter.rect_stroke(square(-2.0, -2.0), 1.5, line, StrokeKind::Middle);
            painter.line(vec![at(-2.5, 2.0), at(-5.0, 2.0), at(-5.0, -5.0), at(2.0, -5.0), at(2.0, -2.5)], line);
        }
        Icon::Check => {
            painter.line(vec![at(-5.0, 0.0), at(-1.5, 3.5), at(5.0, -3.5)], line);
        }
        Icon::Trash => {
            painter.line_segment([at(-6.0, -3.5), at(6.0, -3.5)], line);
            painter.line(vec![at(-2.0, -3.5), at(-2.0, -6.0), at(2.0, -6.0), at(2.0, -3.5)], line);
            painter.line(vec![at(-4.5, -3.5), at(-4.0, 6.0), at(4.0, 6.0), at(4.5, -3.5)], line);
        }
        Icon::Search => {
            painter.circle_stroke(at(-1.5, -1.5), 4.2, line);
            painter.line_segment([at(1.6, 1.6), at(5.5, 5.5)], line);
        }
        Icon::Gear => {
            painter.circle_stroke(center, 3.6, line);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                painter.line_segment([at(cos * 4.2, sin * 4.2), at(cos * 6.6, sin * 6.6)], line);
            }
        }
        Icon::More => {
            for x in [-4.5, 0.0, 4.5] {
                painter.circle_filled(at(x, 0.0), 1.4, color);
            }
        }
    }
}

pub fn button(ui: &mut Ui, look: Look, glyph: Option<Icon>, label: &str) -> Response {
    let (text, fill, hover) = match look {
        Look::Primary => (ON_ACCENT, ACCENT, ACCENT_HOVER),
        Look::Secondary => (TEXT, RAISED, HOVER),
        Look::Quiet => (MUTED, Color32::TRANSPARENT, RAISED),
        Look::Danger => (RED, tint(RED, BG, 0.12), tint(RED, BG, 0.22)),
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), medium(14.0), text);
    let lead = if glyph.is_some() { 22.0 } else { 0.0 };
    let size = vec2(galley.size().x + lead + 28.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));

    if ui.is_rect_visible(rect) {
        let hot = response.hovered() || response.has_focus();
        let (fill, text) = match (hot, look) {
            (true, Look::Quiet) => (hover, TEXT),
            (true, _) => (hover, text),
            (false, _) => (fill, text),
        };
        ui.painter().rect_filled(rect, RADIUS, fill);
        focus_ring(ui, rect, &response);
        if let Some(glyph) = glyph {
            icon(ui.painter(), pos2(rect.left() + 21.0, rect.center().y), glyph, text);
        }
        let at = pos2(rect.left() + 14.0 + lead, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley_with_override_text_color(at, galley, text);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A button that's only a picture. `label` says what it does, on hover and to
/// screen readers.
pub fn icon_button(ui: &mut Ui, glyph: Icon, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter().rect_filled(rect, RADIUS, HOVER);
    }
    focus_ring(ui, rect, &response);
    icon(ui.painter(), rect.center(), glyph, if hot { TEXT } else { MUTED });
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label)
}

pub fn focus_ring(ui: &Ui, rect: Rect, response: &Response) {
    if response.has_focus() {
        let ring = Stroke::new(1.5, ACCENT);
        ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same(10), ring, StrokeKind::Outside);
    }
}

/// An on/off switch.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 24.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let (enabled, now) = (ui.is_enabled(), *on);
    response.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, now, label));
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let track = tint(ACCENT, Color32::from_rgb(0x45, 0x4b, 0x57), t);
    ui.painter().rect_filled(rect, CornerRadius::same(12), track);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    let knob = tint(ON_ACCENT, Color32::WHITE, t);
    ui.painter().circle_filled(pos2(x, rect.center().y), 8.0, knob);
    focus_ring(ui, rect, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A labelled checkbox-free choice between tabs, underlined when selected.
pub fn tab(ui: &mut Ui, selected: bool, label: &str) -> Response {
    let color = if selected { TEXT } else { MUTED };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), medium(14.0), color);
    let size = vec2(galley.size().x, 36.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
    let color = if response.hovered() || response.has_focus() { TEXT } else { color };
    let at = rect.center() - galley.size() / 2.0;
    ui.painter().galley_with_override_text_color(at, galley, color);
    if selected {
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.right_bottom());
        ui.painter().rect_filled(line, 1.0, ACCENT);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn progress(ui: &mut Ui, fraction: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, RAISED);
    if let Some(f) = fraction {
        let mut bar = rect;
        bar.set_width((rect.width() * f.clamp(0.0, 1.0)).max(6.0));
        ui.painter().rect_filled(bar, 3.0, ACCENT);
    }
}

pub fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE);
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).font(semibold(14.0)));
}

pub fn hint(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).small().color(FAINT))
}

/// A full-width message with a coloured edge.
pub fn notice(ui: &mut Ui, color: Color32, text: &str) {
    let frame = egui::Frame::new()
        .fill(tint(color, BG, 0.1))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::symmetric(14, 10));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).color(tint(color, TEXT, 0.45)));
    });
}

/// One setting: its name and an explanation on the left, the control on the right.
pub fn setting(ui: &mut Ui, label: &str, about: &str, control: impl FnOnce(&mut Ui)) {
    const CONTROL: f32 = 230.0;
    let width = ui.available_width();
    let left = (width - CONTROL - 16.0).max(120.0);
    let title = ui.painter().layout(label.to_owned(), medium(14.0), TEXT, left);
    let about = (!about.is_empty())
        .then(|| ui.painter().layout(about.to_owned(), regular(12.5), FAINT, left));

    // Measure the text first so it can be centred against the control.
    let text = title.size().y + about.as_ref().map_or(0.0, |g| g.size().y + 2.0);
    let (row, _) = ui.allocate_exact_size(vec2(width, (text + 20.0).max(52.0)), Sense::hover());
    let mut at = pos2(row.left(), row.center().y - text / 2.0);
    let below = title.size().y + 2.0;
    ui.painter().galley(at, title, TEXT);
    if let Some(about) = about {
        at.y += below;
        ui.painter().galley(at, about, FAINT);
    }
    let area = Rect::from_min_max(pos2(row.right() - CONTROL, row.top()), row.max);
    let layout = Layout::right_to_left(Align::Center);
    // A separate child, so a short control can't shrink the row.
    control(&mut ui.new_child(egui::UiBuilder::new().max_rect(area).layout(layout)));
    ui.spacing_mut().item_spacing.y = 0.0;
    hairline(ui);
}

/// Room for one row of a list. `about` is what a screen reader says, since rows
/// paint their text themselves.
pub fn list_row(ui: &mut Ui, height: f32, about: &str) -> Rect {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, about));
    rect
}

/// Every server gets its own little block, worked out from its name.
pub fn block(painter: &Painter, rect: Rect, seed: &str) {
    let pixels = block_pixels(seed);
    let size = rect.width() / 8.0;
    for (i, color) in pixels.iter().enumerate() {
        let min = rect.min + vec2((i % 8) as f32 * size, (i / 8) as f32 * size);
        // Overlap very slightly so no gaps show at fractional scales.
        painter.rect_filled(Rect::from_min_size(min, vec2(size + 0.2, size + 0.2)), 0.0, *color);
    }
}

fn block_pixels(seed: &str) -> [Color32; 64] {
    // (body, cap): the cap covers the top like grass over soil.
    const MATERIALS: &[([u8; 3], [u8; 3])] = &[
        ([0x7a, 0x55, 0x3c], [0x6b, 0xa3, 0x4c]), // soil and grass
        ([0x74, 0x7a, 0x86], [0x8d, 0x94, 0xa1]), // stone
        ([0xb8, 0x6b, 0x4b], [0x5f, 0xb8, 0x9b]), // weathering copper
        ([0x6e, 0x55, 0x9c], [0xa9, 0x86, 0xd6]), // amethyst
        ([0xc9, 0xb0, 0x7c], [0xde, 0xcb, 0x9c]), // sand
        ([0x6e, 0x33, 0x33], [0x9c, 0x40, 0x3b]), // nether
        ([0x3f, 0x6f, 0x9e], [0xbf, 0xdb, 0xec]), // ice and snow
        ([0x8a, 0x6a, 0x3f], [0xb8, 0x90, 0x55]), // timber
    ];
    // FNV-1a, then xorshift: simple, and the same on every computer.
    let mut state = seed
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as u32
    };
    let (body, cap) = MATERIALS[next() as usize % MATERIALS.len()];
    let edge: [u32; 8] = std::array::from_fn(|_| 2 + next() % 2);
    std::array::from_fn(|i| {
        let base = if ((i / 8) as u32) < edge[i % 8] { cap } else { body };
        let shade = 0.86 + (next() % 5) as f32 * 0.065;
        let [r, g, b] = base.map(|c| (f32::from(c) * shade).min(255.0) as u8);
        Color32::from_rgb(r, g, b)
    })
}

/// Text cut off with an ellipsis if it doesn't fit.
pub fn clipped_text(ui: &Ui, at: Pos2, width: f32, text: &str, font: egui::FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.painter().layout_job(job);
    let rect = Align2::LEFT_CENTER.anchor_size(at, galley.size());
    ui.painter().galley(rect.min, galley, color);
}
