//! Choices for Scamper as a whole.

use std::time::Duration;

use eframe::egui::{Frame, Margin, RichText, ScrollArea, Ui};

use super::theme::*;
use super::widgets::*;
use crate::core::alerts;
use crate::core::prefs::Prefs;

/// Returns true if something was changed.
pub fn show(ui: &mut Ui, prefs: &mut Prefs) -> bool {
    let before = prefs.clone();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(40, 36)).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(600.0));
            ui.heading("Preferences");
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            switch(ui, &mut prefs.keep_awake, "Keep this computer awake", "Stops it going to sleep by itself while a server runs. Closing a laptop's lid still puts it to sleep.");
            switch(ui, &mut prefs.notify_joins, "Tell me when someone joins", "Shows a notification while you're using another window.");
            switch(ui, &mut prefs.notify_problems, "Tell me about problems", "Shows a notification if a server stops with an error or a backup fails.");
            if cfg!(target_os = "macos") {
                // The answer arrives in the background.
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            if alerts::blocked() && (prefs.notify_joins || prefs.notify_problems) {
                ui.add_space(12.0);
                notice(ui, AMBER, "macOS is blocking Scamper's notifications. You can allow them in System Settings, under Notifications.");
                ui.add_space(6.0);
                if button(ui, Look::Secondary, None, "Open System Settings").clicked() {
                    let _ = open::that_detached("x-apple.systempreferences:com.apple.Notifications-Settings.extension");
                }
                ui.add_space(12.0);
            }
            switch(ui, &mut prefs.check_updates, "Look for updates", "Checks online for newer versions of Scamper and your servers. Nothing is installed without asking.");
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new(concat!("Scamper ", env!("CARGO_PKG_VERSION"), " is free software. See")).color(MUTED));
                ui.hyperlink_to("its page on GitHub", env!("CARGO_PKG_REPOSITORY"));
            });
        });
    });
    *prefs != before
}

fn switch(ui: &mut Ui, on: &mut bool, label: &str, about: &str) {
    setting(ui, label, about, |ui| {
        toggle(ui, on, label);
    });
}
