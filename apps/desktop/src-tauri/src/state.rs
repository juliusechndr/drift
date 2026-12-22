use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use drift_core::{AppStatus, Settings, format_hotkey};
use drift_platform::SettingsStore;
use drift_service::{Change, Library};
use tauri::menu::{CheckMenuItem, MenuItem};
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_global_shortcut::Shortcut;

use crate::tray::TRAY_ID;

/// Event emitted whenever the status snapshot changes.
pub const STATUS_EVENT: &str = "status-changed";
/// Event carrying a complete inbox snapshot (`Vec<InboxItem>`), suggestions included.
pub const INBOX_EVENT: &str = "inbox-changed";
/// Event carrying a complete watched-folder snapshot (`Vec<WatchedFolder>`).
pub const FOLDERS_EVENT: &str = "folders-changed";
/// Event carrying the active rules and the last load error (`RulesState`).
pub const RULES_EVENT: &str = "rules-changed";
/// Event carrying the journal history (`Vec<HistoryEntry>`), newest first.
pub const HISTORY_EVENT: &str = "history-changed";

/// Managed Tauri state shared by tray events, shortcut callbacks, and palette commands.
pub struct AppState {
    /// Handle to the watcher engine. Filled immediately after setup manages this state.
    pub library: OnceLock<Library>,
    pub settings_store: SettingsStore,
    pub settings: Mutex<Settings>,
    /// Shortcut currently registered with the OS; the handler compares against it.
    pub shortcut: Shortcut,
    /// Whether the OS accepted [`Self::shortcut`].
    pub hotkey_registered: AtomicBool,
    /// Tray item whose label reflects the paused state.
    pub pause_item: MenuItem<Wry>,
    /// Tray check item for launch at login.
    pub autostart_item: CheckMenuItem<Wry>,
    /// Mirrors the OS autostart registration so the tray and palette agree.
    pub autostart_enabled: AtomicBool,
    /// Full path of the user-editable `rules.toml`, for the Rules view.
    pub rules_file: PathBuf,
    /// Mirrors the engine's inbox count so the status snapshot needs no engine round-trip.
    pub inbox_count: AtomicUsize,
    /// Mirrors the engine's watched-folder count.
    pub folder_count: AtomicUsize,
    /// True while a native dialog is open; losing focus must not hide the palette then.
    pub modal_open: AtomicBool,
}

impl AppState {
    /// Locks settings, recovering the value if a previous holder panicked.
    pub fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// True when the environment identifies a Wayland session. Used only to pick the
/// wording of the hotkey fallback advice, not to change how shortcuts are registered.
pub fn is_wayland_session() -> bool {
    wayland_from_env(
        std::env::var_os("WAYLAND_DISPLAY"),
        std::env::var("XDG_SESSION_TYPE").ok(),
    )
}

fn wayland_from_env(
    wayland_display: Option<std::ffi::OsString>,
    session_type: Option<String>,
) -> bool {
    wayland_display.is_some_and(|value| !value.is_empty())
        || session_type.is_some_and(|value| value.eq_ignore_ascii_case("wayland"))
}

/// Advice shown in the palette when the global hotkey could not be registered.
/// `wayland` is injected so both branches can be tested without touching process env.
pub fn hotkey_guidance(hotkey_registered: bool, wayland: bool) -> Option<String> {
    if hotkey_registered {
        return None;
    }
    if wayland {
        Some(
            "Wayland doesn’t allow global hotkeys. Open Drift from the tray, or bind a desktop shortcut to run drift-desktop --toggle."
                .to_owned(),
        )
    } else {
        Some(
            "The global hotkey couldn’t be registered — another app may be using it. Use the tray icon, or bind a shortcut to run drift-desktop --toggle."
                .to_owned(),
        )
    }
}

/// Builds the snapshot the palette renders.
pub fn status(app: &AppHandle) -> AppStatus {
    let state = app.state::<AppState>();
    let settings = state.settings().clone();
    let hotkey_registered = state.hotkey_registered.load(Ordering::Relaxed);
    AppStatus {
        paused: settings.paused,
        hotkey_label: format_hotkey(&settings.hotkey, cfg!(target_os = "macos")),
        hotkey: settings.hotkey,
        hotkey_registered,
        watched_folder_count: state.folder_count.load(Ordering::Relaxed),
        inbox_count: state.inbox_count.load(Ordering::Relaxed),
        autostart_enabled: state.autostart_enabled.load(Ordering::Relaxed),
        hotkey_hint: hotkey_guidance(hotkey_registered, is_wayland_session()),
    }
}

/// Pushes the current status to any listening palette.
pub fn emit_status(app: &AppHandle) {
    if let Err(err) = app.emit(STATUS_EVENT, status(app)) {
        tracing::warn!(error = %err, "could not emit the status snapshot");
    }
}

/// Applies a change notification from the watcher engine: updates the cached counts,
/// refreshes the tray tooltip, then forwards any fresh snapshots and the new status.
///
/// Called on the engine thread, including during startup before the palette is visible.
pub fn apply_library_change(app: &AppHandle, change: Change) {
    {
        let state = app.state::<AppState>();
        state
            .inbox_count
            .store(change.inbox_count, Ordering::Relaxed);
        state
            .folder_count
            .store(change.folder_count, Ordering::Relaxed);
    }

    if let Some(items) = change.inbox
        && let Err(err) = app.emit(INBOX_EVENT, items)
    {
        tracing::warn!(error = %err, "could not emit the inbox snapshot");
    }
    if let Some(folders) = change.folders
        && let Err(err) = app.emit(FOLDERS_EVENT, folders)
    {
        tracing::warn!(error = %err, "could not emit the folder list");
    }
    if let Some(rules) = change.rules
        && let Err(err) = app.emit(RULES_EVENT, rules)
    {
        tracing::warn!(error = %err, "could not emit the rules state");
    }
    if let Some(history) = change.history
        && let Err(err) = app.emit(HISTORY_EVENT, history)
    {
        tracing::warn!(error = %err, "could not emit the history");
    }
    update_tray_tooltip(app);
    emit_status(app);
}

/// Persists and applies a new paused flag, notifies the engine, and refreshes the tray
/// and palette. Resuming makes the engine reconcile, so files that arrived during the
/// pause appear without being lost.
pub fn set_paused(app: &AppHandle, paused: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings();
    if settings.paused == paused {
        return Ok(());
    }

    let mut next = settings.clone();
    next.paused = paused;
    state
        .settings_store
        .save(&next)
        .map_err(|err| format!("could not save settings: {err}"))?;
    *settings = next;
    drop(settings);

    if let Some(library) = state.library.get()
        && let Err(err) = library.set_paused(paused)
    {
        tracing::error!(error = %err, "could not apply the paused state to the watcher engine");
    }
    if let Err(err) = apply_paused_ui(app, paused) {
        tracing::warn!(error = %err, "could not update the tray for the paused state");
    }
    tracing::info!(paused, "watcher pause state changed");
    emit_status(app);
    Ok(())
}

/// Updates the tray pause item label to match `paused` and refreshes the tooltip.
pub fn apply_paused_ui(app: &AppHandle, paused: bool) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    state.pause_item.set_text(if paused {
        "Resume watching"
    } else {
        "Pause watching"
    })?;
    update_tray_tooltip(app);
    Ok(())
}

/// Registers or removes Drift from the OS login items and keeps the tray check item and
/// palette toggle in sync. Errors leave the previous state untouched.
pub fn set_autostart(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let result = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    result.map_err(|err| format!("could not update launch at login: {err}"))?;

    let state = app.state::<AppState>();
    state.autostart_enabled.store(enabled, Ordering::Relaxed);
    if let Err(err) = state.autostart_item.set_checked(enabled) {
        tracing::warn!(error = %err, "could not update the tray check mark");
    }
    tracing::info!(enabled, "launch at login changed");
    emit_status(app);
    Ok(())
}

/// Shows the inbox count and paused state in the tray tooltip (`Drift — 3 to review`).
fn update_tray_tooltip(app: &AppHandle) {
    let state = app.state::<AppState>();
    let paused = state.settings().paused;
    let inbox = state.inbox_count.load(Ordering::Relaxed);
    let tooltip = match (paused, inbox) {
        (true, 0) => "Drift — paused".to_owned(),
        (true, count) => format!("Drift — paused · {count} to review"),
        (false, 0) => "Drift".to_owned(),
        (false, count) => format!("Drift — {count} to review"),
    };
    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Err(err) = tray.set_tooltip(Some(tooltip))
    {
        tracing::warn!(error = %err, "could not update the tray tooltip");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn guidance_appears_only_when_the_hotkey_is_unavailable() {
        assert_eq!(hotkey_guidance(true, false), None);
        assert_eq!(hotkey_guidance(true, true), None);

        let generic = hotkey_guidance(false, false).unwrap();
        assert!(generic.contains("tray icon"));
        assert!(generic.contains("drift-desktop --toggle"));

        let wayland = hotkey_guidance(false, true).unwrap();
        assert!(wayland.contains("Wayland"));
        assert!(wayland.contains("tray"));
        assert!(wayland.contains("drift-desktop --toggle"));
    }

    #[test]
    fn wayland_detection_reads_either_environment_marker() {
        assert!(wayland_from_env(Some(OsString::from("wayland-0")), None));
        assert!(wayland_from_env(None, Some("wayland".to_owned())));
        assert!(wayland_from_env(None, Some("Wayland".to_owned())));
        assert!(!wayland_from_env(
            Some(OsString::new()),
            Some("x11".to_owned())
        ));
        assert!(!wayland_from_env(None, None));
    }
}
