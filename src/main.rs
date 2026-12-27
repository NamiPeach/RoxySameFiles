#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod style;
mod thumbs;
mod ui;

use eframe::egui;

fn main() -> eframe::Result {
    let mut view = egui::ViewportBuilder::default().with_title("Однакові файли").with_inner_size([1160.0, 700.0]).with_min_inner_size([760.0, 460.0]);
    if let Ok(i) = image::load_from_memory(include_bytes!("../icon.png")) {
        let i = i.to_rgba8();
        view = view.with_icon(egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() });
    }
    let opt = eframe::NativeOptions { viewport: view, centered: true, ..Default::default() };
    eframe::run_native("Roxy Same Files", opt, Box::new(|cc| {
        style::setup(&cc.egui_ctx);
        Ok(Box::new(ui::App::new(&cc.egui_ctx)))
    }))
}
