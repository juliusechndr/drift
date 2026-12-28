use std::path::{Path, PathBuf};

use drift_core::{DEFAULT_HOTKEY, Settings};

use crate::PlatformError;

/// Reads and writes `settings.json` in the config directory.
///
/// Loading never fails: a missing file yields defaults, and a malformed file is moved
/// aside to `settings.json.invalid` before defaults are returned, so a typo can never
/// stop the app from starting.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads settings, falling back to defaults for missing or unusable values.
    pub fn load(&self) -> Settings {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
            Err(err) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %err,
                    "could not read settings; using defaults"
                );
                return Settings::default();
            }
        };

        match serde_json::from_str::<Settings>(&text) {
            Ok(mut settings) => {
                if let Err(err) = settings.validate() {
                    tracing::warn!(
                        path = %self.path.display(),
                        %err,
                        "unusable hotkey in settings; falling back to the default"
                    );
                    settings.hotkey = DEFAULT_HOTKEY.to_owned();
                }
                settings
            }
            Err(err) => {
                let backup = self.path.with_extension("json.invalid");
                match std::fs::rename(&self.path, &backup) {
                    Ok(()) => tracing::warn!(
                        path = %self.path.display(),
                        backup = %backup.display(),
                        error = %err,
                        "settings file is not valid; moved it aside and using defaults"
                    ),
                    Err(rename_err) => tracing::warn!(
                        path = %self.path.display(),
                        error = %err,
                        rename_error = %rename_err,
                        "settings file is not valid; using defaults"
                    ),
                }
                Settings::default()
            }
        }
    }

    /// Writes settings atomically by renaming a temp file over the destination.
    pub fn save(&self, settings: &Settings) -> Result<(), PlatformError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|source| PlatformError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let json = format!("{}\n", serde_json::to_string_pretty(settings)?);
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|source| PlatformError::Write {
            path: tmp.clone(),
            source,
        })?;

        if let Err(source) = replace_file(&tmp, &self.path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(PlatformError::Write {
                path: self.path.clone(),
                source,
            });
        }
        Ok(())
    }
}

fn replace_file(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        // Windows refuses to rename over an existing file, so remove the old one first.
        match std::fs::rename(tmp, dest) {
            Ok(()) => Ok(()),
            Err(_) if dest.exists() => {
                std::fs::remove_file(dest)?;
                std::fs::rename(tmp, dest)
            }
            Err(err) => Err(err),
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(tmp, dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_file_yields_defaults() {
        let dir = tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("settings.json"));

        assert_eq!(store.load(), Settings::default());
    }

    #[test]
    fn save_round_trips_and_creates_parent_directories() {
        let dir = tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("nested/settings.json"));
        let settings = Settings {
            hotkey: "Ctrl+Alt+D".to_owned(),
            paused: true,
            ..Settings::default()
        };

        store.save(&settings).unwrap();

        assert_eq!(store.load(), settings);
        let written = std::fs::read_to_string(store.path()).unwrap();
        assert!(written.ends_with('\n'));
        assert!(written.contains("\"hotkey\": \"Ctrl+Alt+D\""));
        assert!(!dir.path().join("nested/settings.json.tmp").exists());
    }

    #[test]
    fn malformed_file_is_moved_aside_and_defaults_are_used() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::new(&path);
        std::fs::write(&path, "{ not json").unwrap();

        assert_eq!(store.load(), Settings::default());

        assert!(!path.exists());
        let backup = dir.path().join("settings.json.invalid");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), "{ not json");
    }

    #[test]
    fn partial_file_keeps_defaults_for_missing_fields() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::new(&path);
        std::fs::write(&path, r#"{ "paused": true }"#).unwrap();

        let loaded = store.load();

        assert!(loaded.paused);
        assert_eq!(loaded.hotkey, DEFAULT_HOTKEY);
    }

    #[test]
    fn unusable_hotkey_falls_back_to_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::new(&path);
        std::fs::write(&path, r#"{ "hotkey": "Ctrl + Space", "paused": true }"#).unwrap();

        let loaded = store.load();

        assert!(loaded.paused);
        assert_eq!(loaded.hotkey, DEFAULT_HOTKEY);
    }
}
