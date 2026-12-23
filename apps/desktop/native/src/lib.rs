//! Drift's native desktop application.

mod accent;
mod backend;
mod logging;
mod notify;
mod tray;
mod ui;

use std::sync::mpsc;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use drift_platform::SettingsStore;
use eframe::egui;

use crate::backend::{Backend, app_paths, log_directory, wayland_session};
use crate::tray::{NativeRuntime, acquire_instance};
use crate::ui::DriftApp;

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let paths = app_paths()?;
    if let Err(error) = logging::init(&log_directory(&paths)) {
        eprintln!("drift: file logging is unavailable ({error}); continuing without it");
    }

    let settings = SettingsStore::new(paths.settings_file()).load();
    let show_at_start = std::env::args().skip(1).any(|arg| arg == "--toggle");
    let mut instance_hasher = DefaultHasher::new();
    paths.settings_file().hash(&mut instance_hasher);
    let instance_name = format!("drift-{:016x}", instance_hasher.finish());
    let Some(instance_listener) = acquire_instance(&instance_name)? else {
        return Ok(());
    };
    let (native, hotkey_registered) =
        NativeRuntime::create(&settings.hotkey, settings.paused, false, instance_listener);
    let (change_tx, change_rx) = mpsc::channel();
    let backend = Backend::start(&paths, hotkey_registered, wayland_session(), change_tx)?;
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Drift")
        .with_inner_size([900.0, 660.0])
        .with_min_inner_size([700.0, 520.0])
        .with_decorations(true)
        .with_visible(show_at_start);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Drift",
        options,
        Box::new(move |creation| {
            Ok(Box::new(DriftApp::new(
                backend,
                change_rx,
                native,
                creation.egui_ctx.clone(),
                show_at_start,
            )))
        }),
    )?;
    Ok(())
}

/// Window/taskbar icon: the same artwork as the tray and bundle icons.
fn window_icon() -> Option<std::sync::Arc<egui::IconData>> {
    let bytes = include_bytes!("../icons/icon64.png");
    let image = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let image = image.into_rgba8();
    let (width, height) = image.dimensions();
    Some(std::sync::Arc::new(egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    }))
}
