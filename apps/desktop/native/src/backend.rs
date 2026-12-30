use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, PoisonError};

use auto_launch::AutoLaunchBuilder;
use drift_core::{
    AppStatus, FiledFile, HistoryEntry, InboxItem, Rule, RuleDraft, RulesState, Settings,
    ThemeMode, TrashedFile, WatchedFolder, format_hotkey,
};
use drift_platform::{Paths, SettingsStore};
use drift_service::{Change, Library, ServiceConfig};
use drift_store::Store;

pub struct Backend {
    pub library: Library,
    settings_store: SettingsStore,
    settings: Mutex<Settings>,
    autolaunch: auto_launch::AutoLaunch,
    hotkey_registered: bool,
    wayland: bool,
    autostart_enabled: bool,
    inbox_count: usize,
    folder_count: usize,
}

impl Backend {
    pub fn start(
        paths: &Paths,
        hotkey_registered: bool,
        wayland: bool,
        changes: Sender<Change>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let settings_store = SettingsStore::new(paths.settings_file());
        let settings = settings_store.load();
        let legacy_rules_file = paths.rules_file();
        let store = Store::open(&paths.database_file())?;

        let callback = move |change: Change| {
            let _ = changes.send(change);
        };
        let library = Library::spawn(
            store,
            ServiceConfig::default(),
            &legacy_rules_file,
            settings.paused,
            callback,
        )?;

        let exe = std::env::current_exe()?;
        let exe = exe.to_string_lossy();
        let autolaunch = AutoLaunchBuilder::new()
            .set_app_name("Drift")
            .set_app_path(&exe)
            .set_args(&["--hidden"])
            .build()?;
        let autostart_enabled = autolaunch.is_enabled().unwrap_or(false);

        Ok(Self {
            library,
            settings_store,
            settings: Mutex::new(settings),
            autolaunch,
            hotkey_registered,
            wayland,
            autostart_enabled,
            inbox_count: 0,
            folder_count: 0,
        })
    }

    fn settings(&self) -> std::sync::MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn status(&self) -> AppStatus {
        let settings = self.settings().clone();
        AppStatus {
            paused: settings.paused,
            hotkey_label: format_hotkey(&settings.hotkey, cfg!(target_os = "macos")),
            hotkey: settings.hotkey,
            hotkey_registered: self.hotkey_registered,
            watched_folder_count: self.folder_count,
            inbox_count: self.inbox_count,
            autostart_enabled: self.autostart_enabled,
            hotkey_hint: hotkey_guidance(self.hotkey_registered, self.wayland),
        }
    }

    pub fn accept_change(&mut self, change: Change) {
        self.inbox_count = change.inbox_count;
        self.folder_count = change.folder_count;
    }

    pub fn inbox(&self) -> Result<Vec<InboxItem>, String> {
        self.library.inbox().map_err(|error| error.to_string())
    }

    pub fn folders(&self) -> Result<Vec<WatchedFolder>, String> {
        self.library.folders().map_err(|error| error.to_string())
    }

    pub fn rules(&self) -> Result<RulesState, String> {
        self.library.rules().map_err(|error| error.to_string())
    }

    pub fn history(&self) -> Result<Vec<HistoryEntry>, String> {
        self.library.history().map_err(|error| error.to_string())
    }

    pub fn add_folder(&self, path: &Path) -> Result<(), String> {
        self.library
            .add_folder(path)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub fn remove_folder(&self, id: i64) -> Result<(), String> {
        self.library
            .remove_folder(id)
            .map_err(|error| error.to_string())
    }

    pub fn create_rule(&self, draft: RuleDraft) -> Result<Rule, String> {
        self.library
            .create_rule(draft)
            .map_err(|error| error.to_string())
    }

    pub fn update_rule(&self, id: i64, draft: RuleDraft) -> Result<Rule, String> {
        self.library
            .update_rule(id, draft)
            .map_err(|error| error.to_string())
    }

    pub fn delete_rule(&self, id: i64) -> Result<(), String> {
        self.library
            .delete_rule(id)
            .map_err(|error| error.to_string())
    }

    pub fn move_rule(&self, id: i64, direction: i32) -> Result<(), String> {
        self.library
            .move_rule(id, direction)
            .map_err(|error| error.to_string())
    }

    pub fn set_rule_enabled(&self, id: i64, enabled: bool) -> Result<(), String> {
        self.library
            .set_rule_enabled(id, enabled)
            .map_err(|error| error.to_string())
    }

    pub fn approve_file(&self, id: i64) -> Result<FiledFile, String> {
        self.library
            .approve_file(id)
            .map_err(|error| error.to_string())
    }

    pub fn file_to_folder(&self, id: i64, destination: &Path) -> Result<FiledFile, String> {
        self.library
            .file_to_folder(id, destination)
            .map_err(|error| error.to_string())
    }

    pub fn ignore_file(&self, id: i64) -> Result<(), String> {
        self.library
            .ignore_file(id)
            .map_err(|error| error.to_string())
    }

    pub fn trash_file(&self, id: i64) -> Result<TrashedFile, String> {
        self.library
            .trash_file(id)
            .map_err(|error| error.to_string())
    }

    pub fn undo_operation(&self, operation_id: i64) -> Result<(), String> {
        self.library
            .undo_operation(operation_id)
            .map_err(|error| error.to_string())
    }

    pub fn learn_rule(&self, operation_id: i64) -> Result<String, String> {
        self.library
            .learn_rule_from_operation(operation_id)
            .map_err(|error| error.to_string())
    }

    pub fn file_path(&self, id: i64) -> Result<String, String> {
        self.library
            .file_path(id)
            .map_err(|error| error.to_string())
    }

    pub fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        let mut settings = self.settings();
        if settings.paused == paused {
            return Ok(());
        }
        let mut next = settings.clone();
        next.paused = paused;
        self.settings_store
            .save(&next)
            .map_err(|error| format!("Could not save settings: {error}"))?;
        *settings = next;
        drop(settings);
        self.library
            .set_paused(paused)
            .map_err(|error| error.to_string())
    }

    /// Explicit Light/Dark choice, or `None` to follow the OS appearance.
    pub fn theme(&self) -> Option<ThemeMode> {
        self.settings().theme
    }

    pub fn set_theme(&mut self, theme: Option<ThemeMode>) -> Result<(), String> {
        let mut settings = self.settings();
        if settings.theme == theme {
            return Ok(());
        }
        let mut next = settings.clone();
        next.theme = theme;
        self.settings_store
            .save(&next)
            .map_err(|error| format!("Could not save settings: {error}"))?;
        *settings = next;
        Ok(())
    }

    pub fn system_accent(&self) -> bool {
        self.settings().system_accent
    }

    pub fn set_system_accent(&mut self, enabled: bool) -> Result<(), String> {
        let mut settings = self.settings();
        if settings.system_accent == enabled {
            return Ok(());
        }
        let mut next = settings.clone();
        next.system_accent = enabled;
        self.settings_store
            .save(&next)
            .map_err(|error| format!("Could not save settings: {error}"))?;
        *settings = next;
        Ok(())
    }

    pub fn notifications(&self) -> bool {
        self.settings().notifications
    }

    pub fn set_notifications(&mut self, enabled: bool) -> Result<(), String> {
        let mut settings = self.settings();
        if settings.notifications == enabled {
            return Ok(());
        }
        let mut next = settings.clone();
        next.notifications = enabled;
        self.settings_store
            .save(&next)
            .map_err(|error| format!("Could not save settings: {error}"))?;
        *settings = next;
        Ok(())
    }

    pub fn auto_update(&self) -> bool {
        self.settings().auto_update
    }

    pub fn set_auto_update(&mut self, enabled: bool) -> Result<(), String> {
        let mut settings = self.settings();
        if settings.auto_update == enabled {
            return Ok(());
        }
        let mut next = settings.clone();
        next.auto_update = enabled;
        self.settings_store
            .save(&next)
            .map_err(|error| format!("Could not save settings: {error}"))?;
        *settings = next;
        Ok(())
    }

    pub fn set_autostart(&mut self, enabled: bool) -> Result<(), String> {
        let result = if enabled {
            self.autolaunch.enable()
        } else {
            self.autolaunch.disable()
        };
        result.map_err(|error| format!("Could not update launch at login: {error}"))?;
        self.autostart_enabled = enabled;
        Ok(())
    }

    pub fn open_path(&self, path: &str) -> Result<(), String> {
        opener::open(path).map_err(|error| format!("Could not open the file: {error}"))
    }

    pub fn reveal_path(&self, path: &str) -> Result<(), String> {
        opener::reveal(path).map_err(|error| format!("Could not reveal the file: {error}"))
    }
}

fn hotkey_guidance(registered: bool, wayland: bool) -> Option<String> {
    if registered {
        None
    } else if wayland {
        Some("Wayland does not allow global hotkeys. Open Drift from the tray, or bind a desktop shortcut to run drift-desktop --toggle.".to_owned())
    } else {
        Some("The global hotkey could not be registered. Use the tray icon, or bind a shortcut to run drift-desktop --toggle.".to_owned())
    }
}

pub fn wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
        || std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|value| value.eq_ignore_ascii_case("wayland"))
}

pub fn app_paths() -> Result<Paths, Box<dyn std::error::Error>> {
    let paths = Paths::discover()?;
    paths.ensure()?;
    Ok(paths)
}

pub fn log_directory(paths: &Paths) -> PathBuf {
    paths.log_dir()
}
