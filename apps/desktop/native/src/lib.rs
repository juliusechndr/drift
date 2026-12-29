//! Drift's native desktop application.

mod accent;
mod backend;
mod events;
mod logging;
mod notify;
mod theme;
mod tray;
mod ui;
mod updates;

use std::sync::mpsc;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use drift_platform::SettingsStore;
use eframe::egui;

use crate::backend::{Backend, app_paths, log_directory, wayland_session};
use crate::events::{InstanceCommand, NotifyAction, parse_action_uri};
use crate::tray::{NativeRuntime, acquire_instance};
use crate::ui::DriftApp;

struct LaunchRequest {
    show_window: bool,
    forward: Option<InstanceCommand>,
    initial_action: Option<NotifyAction>,
}

/// Interprets command-line arguments, including the `drift://...` URI Windows
/// passes when a toast button or body is clicked.
fn launch_request(args: impl IntoIterator<Item = String>) -> LaunchRequest {
    let mut toggle = false;
    let mut hidden = false;
    let mut action = None;
    for arg in args {
        if arg == "--toggle" {
            toggle = true;
        } else if arg == "--hidden" {
            hidden = true;
        } else if action.is_none()
            && let Some(parsed) = parse_action_uri(&arg)
        {
            action = Some(parsed);
        }
    }
    let show_window = toggle || action.is_some_and(NotifyAction::opens_window);
    let forward = if let Some(action) = action {
        Some(InstanceCommand::Action(action))
    } else if toggle || !hidden {
        Some(InstanceCommand::Show)
    } else {
        None
    };
    LaunchRequest {
        show_window,
        forward,
        initial_action: action,
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let paths = app_paths()?;
    if let Err(error) = logging::init(&log_directory(&paths)) {
        eprintln!("drift: file logging is unavailable ({error}); continuing without it");
    }

    let settings = SettingsStore::new(paths.settings_file()).load();
    let launch = launch_request(std::env::args().skip(1));
    let show_at_start = launch.show_window;
    let mut instance_hasher = DefaultHasher::new();
    paths.settings_file().hash(&mut instance_hasher);
    let instance_name = format!("drift-{:016x}", instance_hasher.finish());
    let Some(instance_listener) = acquire_instance(&instance_name, launch.forward.as_ref())? else {
        return Ok(());
    };
    if let Err(error) = notify::prepare() {
        tracing::warn!(%error, "could not register desktop notifications");
    }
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
                launch.initial_action,
            )))
        }),
    )?;
    Ok(())
}

/// Window/taskbar icon: the same artwork as the tray and bundle icons.
fn window_icon() -> Option<std::sync::Arc<egui::IconData>> {
    let bytes = include_bytes!("../icons/icon.png");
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NotifyActionKind;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn plain_launch_starts_hidden_but_second_launch_shows_the_window() {
        let request = launch_request(args(&[]));
        assert!(!request.show_window);
        assert_eq!(request.forward, Some(InstanceCommand::Show));
        assert_eq!(request.initial_action, None);
    }

    #[test]
    fn hidden_autostart_does_not_wake_an_existing_window() {
        let request = launch_request(args(&["--hidden"]));
        assert!(!request.show_window);
        assert_eq!(request.forward, None);
    }

    #[test]
    fn toggle_shows_a_new_window_and_forwards_show_to_an_existing_one() {
        let request = launch_request(args(&["--toggle"]));
        assert!(request.show_window);
        assert_eq!(request.forward, Some(InstanceCommand::Show));
    }

    #[test]
    fn review_uri_opens_the_window_and_forwards_the_action() {
        let request = launch_request(args(&["drift://review/12"]));
        let action = NotifyAction::new(NotifyActionKind::Review, 12);
        assert!(request.show_window);
        assert_eq!(request.forward, Some(InstanceCommand::Action(action)));
        assert_eq!(request.initial_action, Some(action));
    }

    #[test]
    fn file_uri_stays_hidden_and_forwards_the_action() {
        let request = launch_request(args(&["drift://file/12"]));
        let action = NotifyAction::new(NotifyActionKind::File, 12);
        assert!(!request.show_window);
        assert_eq!(request.forward, Some(InstanceCommand::Action(action)));
        assert_eq!(request.initial_action, Some(action));
    }
}
