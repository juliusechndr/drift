//! Drift desktop shell.
//!
//! The Tauri layer is deliberately thin: it owns the tray, global hotkey, palette window,
//! native dialog, and IPC, while `drift-service` runs the watcher engine on its own thread.

mod commands;
mod logging;
mod palette;
mod state;
mod tray;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use drift_core::DEFAULT_HOTKEY;
use drift_platform::{Paths, SettingsStore};
use drift_service::{Library, ServiceConfig};
use drift_store::Store;
use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::state::AppState;

/// `true` when the first launch should open the palette right away instead of staying
/// hidden in the tray. Shortcuts on Wayland (where global hotkeys are unavailable) can
/// run `drift-desktop --toggle`; a second launch always shows the palette already.
fn should_show_on_start(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().skip(1).any(|arg| arg == "--toggle")
}

/// Starts the desktop app. Directories and file logging are prepared first so even an
/// early startup failure is recorded when possible.
pub fn run() {
    let show_on_start = should_show_on_start(std::env::args());
    let paths = match Paths::discover().and_then(|paths| {
        paths.ensure()?;
        Ok(paths)
    }) {
        Ok(paths) => paths,
        Err(err) => {
            eprintln!("drift: could not prepare app directories: {err}");
            std::process::exit(1);
        }
    };

    if let Err(err) = logging::init(&paths.log_dir()) {
        eprintln!("drift: file logging is unavailable ({err}); continuing without it");
    }

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        config_dir = %paths.config_dir.display(),
        data_dir = %paths.data_dir.display(),
        "starting Drift"
    );

    if let Err(err) = run_app(paths, show_on_start) {
        tracing::error!(error = %err, "Drift stopped because of an error");
        eprintln!("drift: {err}");
        std::process::exit(1);
    }
    tracing::info!("Drift exited");
}

fn run_app(paths: Paths, show_on_start: bool) -> Result<(), Box<dyn std::error::Error>> {
    tauri::Builder::default()
        // Single-instance must be registered first: launching Drift again (for example
        // from a desktop shortcut bound to `drift-desktop --toggle`) focuses or shows the
        // palette of the running process instead of starting a second daemon.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let toggle = args.iter().any(|arg| arg == "--toggle");
            tracing::info!(
                toggle,
                "a second instance was launched; showing the palette"
            );
            palette::show(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    // RegisterHotKey-style APIs report both edges on some platforms; only
                    // the press toggles, otherwise the palette would open and close at once.
                    if event.state == ShortcutState::Pressed {
                        on_shortcut(app, shortcut);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::get_inbox,
            commands::get_watched_folders,
            commands::add_watch_folder,
            commands::remove_watch_folder,
            commands::get_rules,
            commands::reload_rules,
            commands::approve_file,
            commands::file_to_folder,
            commands::ignore_file,
            commands::trash_file,
            commands::undo_operation,
            commands::get_history,
            commands::learn_rule_from_operation,
            commands::set_autostart,
            commands::open_inbox_file,
            commands::reveal_inbox_file,
            commands::open_rules_file,
            commands::reveal_rules_file,
            commands::hide_palette,
            commands::set_modal_open
        ])
        .setup(move |app| setup(app, paths, show_on_start))
        .on_window_event(|window, event| match event {
            WindowEvent::Focused(focused) if window.label() == palette::LABEL => {
                if *focused {
                    return;
                }
                // Dismiss like a popup when the user clicks elsewhere, unless a native
                // dialog opened from the palette is currently on screen.
                let modal_open = window
                    .app_handle()
                    .state::<AppState>()
                    .modal_open
                    .load(Ordering::Relaxed);
                tracing::debug!(modal_open, "palette lost focus");
                if !modal_open {
                    let _ = window.hide();
                }
            }
            WindowEvent::CloseRequested { api, .. } if window.label() == palette::LABEL => {
                // Alt+F4 / Cmd+W only hides the palette; the tray keeps Drift alive.
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .run(tauri::generate_context!())?;
    Ok(())
}

fn setup(
    app: &mut tauri::App,
    paths: Paths,
    show_on_start: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    // Tray-only app on macOS: no Dock icon and no app switcher entry.
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    let handle = app.handle().clone();
    let settings_store = SettingsStore::new(paths.settings_file());
    let mut settings = settings_store.load();

    let store = Store::open(&paths.database_file())?;
    tracing::info!(
        schema_version = store.schema_version()?,
        "opened state database"
    );

    // First run gets a working starter rule set, created before the engine watches it.
    let rules_file = paths.rules_file();
    match commands::ensure_starter_rules(&rules_file) {
        Ok(true) => tracing::info!(path = %rules_file.display(), "wrote starter rules.toml"),
        Ok(false) => {}
        Err(err) => tracing::warn!(
            path = %rules_file.display(),
            error = %err,
            "could not write starter rules.toml; the Rules view can retry"
        ),
    }

    let autostart = match app.autolaunch().is_enabled() {
        Ok(enabled) => enabled,
        Err(err) => {
            tracing::warn!(error = %err, "could not read the launch-at-login state");
            false
        }
    };
    let (pause_item, autostart_item) = tray::build(app, settings.paused, autostart)?;

    // A syntactically invalid accelerator must not stop startup: fall back to the
    // built-in shortcut. (Empty or whitespace values were already repaired on load.)
    let shortcut = match parse_shortcut(&settings.hotkey) {
        Some(shortcut) => shortcut,
        None => {
            tracing::warn!(
                configured = %settings.hotkey,
                default = DEFAULT_HOTKEY,
                "settings hotkey is not a valid accelerator; using the default"
            );
            settings.hotkey = DEFAULT_HOTKEY.to_owned();
            parse_shortcut(&settings.hotkey).ok_or_else(|| {
                std::io::Error::other("the built-in hotkey is not a valid accelerator")
            })?
        }
    };

    // Manage state before spawning the engine: startup reconciliation calls back into
    // `state::apply_library_change` immediately, which needs `AppState`.
    app.manage(AppState {
        library: OnceLock::new(),
        settings_store,
        settings: Mutex::new(settings),
        shortcut,
        hotkey_registered: AtomicBool::new(false),
        pause_item,
        autostart_item,
        autostart_enabled: AtomicBool::new(autostart),
        rules_file: rules_file.clone(),
        inbox_count: AtomicUsize::new(0),
        folder_count: AtomicUsize::new(0),
        modal_open: AtomicBool::new(false),
    });

    let initial_paused = app.state::<AppState>().settings().paused;
    let callback_handle = handle.clone();
    let library = Library::spawn(
        store,
        ServiceConfig::default(),
        &rules_file,
        initial_paused,
        move |change| state::apply_library_change(&callback_handle, change),
    )?;
    app.state::<AppState>()
        .library
        .set(library)
        .map_err(|_| std::io::Error::other("the watcher engine handle was already set"))?;

    if state::is_wayland_session() {
        tracing::info!(
            "Wayland session detected; if the global hotkey is refused, bind a desktop shortcut to `drift-desktop --toggle`"
        );
    }

    let configured_hotkey = app.state::<AppState>().settings().hotkey.clone();
    let accepted = match app.global_shortcut().register(shortcut) {
        Ok(()) => {
            tracing::info!(hotkey = %configured_hotkey, "registered global hotkey");
            true
        }
        Err(err) => {
            // Non-fatal: on Wayland there are no global hotkeys for us, and another app
            // may already own the combination. The tray icon still opens the palette.
            tracing::warn!(
                hotkey = %configured_hotkey,
                error = %err,
                "could not register the global hotkey; the tray icon still opens Drift"
            );
            false
        }
    };
    app.state::<AppState>()
        .hotkey_registered
        .store(accepted, Ordering::Relaxed);

    state::emit_status(&handle);
    if show_on_start {
        tracing::info!("opening the palette on start because --toggle was passed");
        palette::show(&handle);
    }
    tracing::info!("Drift is ready in the tray");
    Ok(())
}

fn on_shortcut(app: &AppHandle, shortcut: &Shortcut) {
    let matched = app.state::<AppState>().shortcut == *shortcut;
    if matched {
        palette::toggle(app);
    }
}

fn parse_shortcut(accelerator: &str) -> Option<Shortcut> {
    accelerator.parse::<Shortcut>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkey_is_a_valid_accelerator() {
        assert!(parse_shortcut(DEFAULT_HOTKEY).is_some());
    }

    #[test]
    fn nonsense_accelerators_are_rejected() {
        assert!(parse_shortcut("NotAKey+Space").is_none());
        assert!(parse_shortcut("").is_none());
    }

    #[test]
    fn toggle_flag_shows_the_palette_on_a_cold_start() {
        let args = |extra: &[&str]| {
            std::iter::once("drift-desktop".to_owned())
                .chain(extra.iter().map(|arg| (*arg).to_owned()))
                .collect::<Vec<_>>()
        };
        assert!(should_show_on_start(args(&["--toggle"])));
        assert!(should_show_on_start(args(&["--other", "--toggle"])));
        assert!(!should_show_on_start(args(&[])));
        assert!(!should_show_on_start(args(&["--hidden"])));
        assert!(!should_show_on_start(args(&["--toggle=false"])));
    }
}
