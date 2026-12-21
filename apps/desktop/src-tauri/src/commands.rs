use std::sync::atomic::Ordering;

use drift_core::{AppStatus, InboxItem, WatchedFolder};
use tauri::{AppHandle, Manager};

use crate::palette;
use crate::state::{self, AppState};

const STARTING: &str = "Drift is still starting";

/// Snapshot of the app state, fetched by the palette on mount.
#[tauri::command]
pub fn get_status(app: AppHandle) -> AppStatus {
    state::status(&app)
}

/// Complete inbox snapshot, newest first.
#[tauri::command]
pub async fn get_inbox(app: AppHandle) -> Result<Vec<InboxItem>, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.inbox().map_err(|err| err.to_string())
}

/// Watched folders with their `missing` flag filled in.
#[tauri::command]
pub async fn get_watched_folders(app: AppHandle) -> Result<Vec<WatchedFolder>, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.folders().map_err(|err| err.to_string())
}

/// Starts watching a folder chosen in the native picker. Existing files become a silent
/// baseline; changes are published through `folders-changed` / `inbox-changed` events.
#[tauri::command]
pub async fn add_watch_folder(app: AppHandle, path: String) -> Result<WatchedFolder, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.add_folder(&path).map_err(|err| err.to_string())
}

/// Stops watching a folder and forgets its tracked files.
#[tauri::command]
pub async fn remove_watch_folder(app: AppHandle, id: i64) -> Result<(), String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.remove_folder(id).map_err(|err| err.to_string())
}

/// Hides the palette (Esc key, or the footer's Close hint).
#[tauri::command]
pub fn hide_palette(app: AppHandle) {
    palette::hide(&app);
}

/// Called by the palette around the native folder picker. While a modal dialog is open,
/// losing focus must not auto-hide the palette; clearing the flag restores focus to it.
#[tauri::command]
pub fn set_modal_open(app: AppHandle, open: bool) {
    app.state::<AppState>()
        .modal_open
        .store(open, Ordering::Relaxed);
    if !open {
        palette::focus(&app);
    }
}
