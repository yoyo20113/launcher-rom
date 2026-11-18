//! Launcher ROM : launcher d'émulateurs Windows, 100 % Rust (interface egui/eframe).
//!
//!   launcher-rom                     ouvre la fenêtre
//!   launcher-rom --build-covers …    construit la base de jaquettes (comme main.js : le launcher se relance
//!                                    lui-même dans un processus à part depuis les réglages)
//! `LAUNCHER_ROM_DATA` remplace le dossier de données (%APPDATA%\launcher-rom), pour les essais.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod backend;
mod covers;
mod dialogs;
mod game_page;
mod library;
mod model;
mod settings;
mod theme;
mod tools;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--build-covers") {
        std::process::exit(backend::build_covers_cli(&args[1..]));
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Launcher ROM")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([820.0, 520.0])
            .with_drag_and_drop(true),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("Launcher ROM", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
