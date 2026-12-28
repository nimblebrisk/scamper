// Don't open a console window next to the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, IconData, ViewportBuilder};
use scamper::core::paths::Paths;
use scamper::ui::{App, SMALLEST_WINDOW, WINDOW, block_pixels};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Scamper")
            .with_app_id("scamper")
            .with_inner_size(WINDOW)
            .with_min_inner_size(SMALLEST_WINDOW)
            .with_icon(app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Scamper",
        options,
        Box::new(|cc| {
            Ok(match Paths::discover().and_then(|paths| App::new(&cc.egui_ctx, paths)) {
                Ok(app) => Box::new(app) as Box<dyn eframe::App>,
                Err(e) => Box::new(CouldNotOpen(format!("{e:#}"))),
            })
        }),
    )
}

/// Shown when even the data folder can't be used, so the problem isn't silent.
struct CouldNotOpen(String);

impl eframe::App for CouldNotOpen {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Scamper couldn't start");
            ui.label(&self.0);
        });
    }
}

fn app_icon() -> IconData {
    // An empty icon means the app bundle's own, which has the shape macOS expects.
    if cfg!(target_os = "macos") {
        return IconData::default();
    }
    const SCALE: usize = 16;
    const SIDE: usize = 8 * SCALE;
    let pixels = block_pixels("scamper");
    let rgba = (0..SIDE * SIDE)
        .flat_map(|i| pixels[(i / SIDE / SCALE) * 8 + (i % SIDE) / SCALE].to_array())
        .collect();
    IconData { rgba, width: SIDE as u32, height: SIDE as u32 }
}
