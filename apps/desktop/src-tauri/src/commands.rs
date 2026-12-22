use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

use drift_core::{
    AppStatus, FiledFile, HistoryEntry, InboxItem, RulesState, STARTER_RULES_TOML, TrashedFile,
    WatchedFolder,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::palette;
use crate::state::{self, AppState};

const STARTING: &str = "Drift is still starting";

/// Writes a starter `rules.toml` when none exists yet. The file is written to a temp name
/// and renamed so the rules watcher never observes a half-written file. Returns whether a
/// new file was created.
pub(crate) fn ensure_starter_rules(path: &Path) -> std::io::Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, STARTER_RULES_TOML)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(true),
        // Another writer got there first; that file wins.
        Err(_) if path.exists() => {
            let _ = fs::remove_file(&tmp);
            Ok(false)
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

/// Snapshot of the app state, fetched by the palette on mount.
#[tauri::command]
pub fn get_status(app: AppHandle) -> AppStatus {
    state::status(&app)
}

/// Complete inbox snapshot, newest first, with current rule suggestions attached.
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

/// Active rules in evaluation order, plus the last load error if there is one.
#[tauri::command]
pub async fn get_rules(app: AppHandle) -> Result<RulesState, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.rules().map_err(|err| err.to_string())
}

/// Re-reads `rules.toml` right away; saving the file already triggers a hot reload.
#[tauri::command]
pub async fn reload_rules(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.reload_rules().map_err(|err| err.to_string())
}

/// Files a pending item using its current suggestion. The move is journaled and can be
/// reversed with `undo_move`.
#[tauri::command]
pub async fn approve_file(app: AppHandle, id: i64) -> Result<FiledFile, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.approve_file(id).map_err(|err| err.to_string())
}

/// Files a pending item to a folder chosen in the native picker, keeping its name.
#[tauri::command]
pub async fn file_to_folder(
    app: AppHandle,
    id: i64,
    destination: String,
) -> Result<FiledFile, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library
        .file_to_folder(id, &destination)
        .map_err(|err| err.to_string())
}

/// Drops a pending item from the inbox without touching the file.
#[tauri::command]
pub async fn ignore_file(app: AppHandle, id: i64) -> Result<(), String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.ignore_file(id).map_err(|err| err.to_string())
}

/// Moves a pending item to the OS recycle bin / trash; undo restores it from there.
#[tauri::command]
pub async fn trash_file(app: AppHandle, id: i64) -> Result<TrashedFile, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.trash_file(id).map_err(|err| err.to_string())
}

/// Reverses a completed move or trash from the history (or this session's undo stack).
#[tauri::command]
pub async fn undo_operation(app: AppHandle, operation_id: i64) -> Result<(), String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library
        .undo_operation(operation_id)
        .map_err(|err| err.to_string())
}

/// Most recent journal entries (moves and trashes), newest first.
#[tauri::command]
pub async fn get_history(app: AppHandle) -> Result<Vec<HistoryEntry>, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.history().map_err(|err| err.to_string())
}

/// Appends a rule for a manual filing's extension to `rules.toml`; returns its name.
#[tauri::command]
pub async fn learn_rule_from_operation(
    app: AppHandle,
    operation_id: i64,
) -> Result<String, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library
        .learn_rule_from_operation(operation_id)
        .map_err(|err| err.to_string())
}

/// Registers or removes Drift from the OS login items.
#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    state::set_autostart(&app, enabled)
}

/// Opens a pending inbox item with the OS default application.
#[tauri::command]
pub async fn open_inbox_file(app: AppHandle, id: i64) -> Result<(), String> {
    let path = pending_file_path(&app, id)?;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|err| format!("Could not open the file: {err}"))
}

/// Reveals a pending inbox item in the OS file manager.
#[tauri::command]
pub async fn reveal_inbox_file(app: AppHandle, id: i64) -> Result<(), String> {
    let path = pending_file_path(&app, id)?;
    app.opener()
        .reveal_item_in_dir(Path::new(&path))
        .map_err(|err| format!("Could not reveal the file: {err}"))
}

fn pending_file_path(app: &AppHandle, id: i64) -> Result<String, String> {
    let state = app.state::<AppState>();
    let library = state.library.get().ok_or(STARTING)?;
    library.file_path(id).map_err(|err| err.to_string())
}

/// Opens `rules.toml` in the default editor, creating the starter file first if needed.
#[tauri::command]
pub async fn open_rules_file(app: AppHandle) -> Result<(), String> {
    let path = app.state::<AppState>().rules_file.clone();
    ensure_starter_rules(&path).map_err(|err| format!("Could not create rules.toml: {err}"))?;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|err| {
            format!(
                "Could not open `{}`: {err}. You can open that file in any editor.",
                path.display()
            )
        })
}

/// Reveals `rules.toml` in the OS file manager, creating the starter file if needed.
#[tauri::command]
pub async fn reveal_rules_file(app: AppHandle) -> Result<(), String> {
    let path = app.state::<AppState>().rules_file.clone();
    ensure_starter_rules(&path).map_err(|err| format!("Could not create rules.toml: {err}"))?;
    app.opener()
        .reveal_item_in_dir(Path::new(&path))
        .map_err(|err| format!("Could not reveal rules.toml: {err}"))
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
