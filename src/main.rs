#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;

use app::TextVkApp;
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    let app_icon = Arc::new(egui::IconData {
        rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Text VK")
            .with_icon(app_icon)
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Text VK",
        options,
        Box::new(move |cc| {
            configure_fonts(&cc.egui_ctx);
            Ok(Box::new(TextVkApp::new(cc, args)))
        }),
    )
}

fn configure_fonts(ctx: &egui::Context) {
    // System fonts provider is enabled in eframe; request crisp monospace preference order.
    let mut fonts = egui::FontDefinitions::default();
    if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        mono.retain(|_| true);
    }
    ctx.set_fonts(fonts);
}
