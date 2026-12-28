//! Colours, type and spacing. Everything visual starts here.

use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, Theme, vec2,
};

// Surfaces, darkest to lightest: deepslate.
pub const SIDEBAR: Color32 = Color32::from_rgb(0x12, 0x14, 0x18);
pub const BG: Color32 = Color32::from_rgb(0x18, 0x1a, 0x1f);
pub const RAISED: Color32 = Color32::from_rgb(0x23, 0x26, 0x2d);
pub const HOVER: Color32 = Color32::from_rgb(0x2d, 0x31, 0x39);
pub const LINE: Color32 = Color32::from_rgb(0x2c, 0x30, 0x38);

pub const TEXT: Color32 = Color32::from_rgb(0xe9, 0xeb, 0xee);
pub const MUTED: Color32 = Color32::from_rgb(0x9f, 0xa6, 0xb2);
pub const FAINT: Color32 = Color32::from_rgb(0x7f, 0x87, 0x95);

/// Oxidised copper: running, and the main thing to press.
pub const ACCENT: Color32 = Color32::from_rgb(0x62, 0xc9, 0xa8);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x7a, 0xd8, 0xba);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x0c, 0x20, 0x1a);
pub const AMBER: Color32 = Color32::from_rgb(0xe6, 0xb6, 0x66);
pub const RED: Color32 = Color32::from_rgb(0xf0, 0x86, 0x76);

pub const RADIUS: CornerRadius = CornerRadius::same(8);

/// `color` laid over `under` at the given strength, 0 to 1.
pub fn tint(color: Color32, under: Color32, amount: f32) -> Color32 {
    under.lerp_to_gamma(color, amount)
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn apply(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, regular(12.5)),
            (TextStyle::Body, regular(14.0)),
            (TextStyle::Button, medium(14.0)),
            (TextStyle::Heading, semibold(22.0)),
            (TextStyle::Monospace, mono(13.0)),
        ]
        .into();
        style.interaction.selectable_labels = false;
        style.animation_time = 0.1;

        let s = &mut style.spacing;
        s.item_spacing = vec2(8.0, 8.0);
        // Always hint that there's more to scroll to, not only while the pointer is over it.
        s.scroll.dormant_handle_opacity = 0.4;
        s.button_padding = vec2(12.0, 7.0);
        s.interact_size.y = 32.0;
        s.menu_margin = Margin::same(6);
        s.icon_width = 18.0;
        s.icon_width_inner = 10.0;
        s.combo_height = 280.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = RAISED;
        v.window_stroke = Stroke::new(1.0, HOVER);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = RADIUS;
        v.extreme_bg_color = SIDEBAR;
        v.faint_bg_color = RAISED;
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = AMBER;
        v.error_fg_color = RED;
        v.selection.bg_fill = tint(ACCENT, BG, 0.35);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.slider_trailing_fill = true;
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        v.window_shadow = v.popup_shadow;

        let w = &mut v.widgets;
        for (state, fill, text) in [
            (&mut w.noninteractive, BG, TEXT),
            (&mut w.inactive, RAISED, TEXT),
            (&mut w.hovered, HOVER, TEXT),
            (&mut w.active, HOVER, TEXT),
            (&mut w.open, HOVER, TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = RADIUS;
            state.expansion = 0.0;
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        // Outlines keep text fields and checkboxes visible against the background.
        w.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x3a, 0x3f, 0x49));
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x55, 0x5c, 0x69));
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.open.bg_stroke = w.hovered.bg_stroke;
    });
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        ("geist", &include_bytes!("../../assets/fonts/Geist-Regular.ttf")[..]),
        ("geist-medium", &include_bytes!("../../assets/fonts/Geist-Medium.ttf")[..]),
        ("geist-semibold", &include_bytes!("../../assets/fonts/Geist-SemiBold.ttf")[..]),
        ("geist-mono", &include_bytes!("../../assets/fonts/GeistMono-Regular.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    // egui's own fonts stay on as fallbacks for symbols and emoji.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, name) in [
        (FontFamily::Proportional, "geist"),
        (FontFamily::Name("medium".into()), "geist-medium"),
        (FontFamily::Name("semibold".into()), "geist-semibold"),
    ] {
        let mut list = vec![name.to_owned()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
        list.insert(0, "geist-mono".into());
    }
    fonts
}
