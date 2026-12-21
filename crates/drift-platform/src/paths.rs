use std::path::PathBuf;

use directories::BaseDirs;

use crate::PlatformError;

/// The current user's home directory, used to expand `{{home}}` in rule templates.
pub fn home_dir() -> Result<PathBuf, PlatformError> {
    BaseDirs::new()
        .map(|base| base.home_dir().to_path_buf())
        .ok_or(PlatformError::NoHomeDir)
}

/// Resolved, per-user application directories.
///
/// - Windows: config in `%APPDATA%\Drift`, data in `%LOCALAPPDATA%\Drift`.
/// - macOS: config and data in `~/Library/Application Support/Drift`.
/// - Linux: XDG config/data/cache directories under `drift`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Human-editable configuration (`settings.json`, and `rules.toml` from M2).
    pub config_dir: PathBuf,
    /// App-managed state (`drift.db`, logs).
    pub data_dir: PathBuf,
    /// Regenerable caches.
    pub cache_dir: PathBuf,
}

impl Paths {
    /// Resolves the directories for the current user.
    pub fn discover() -> Result<Self, PlatformError> {
        let base = BaseDirs::new().ok_or(PlatformError::NoHomeDir)?;
        Ok(Self::for_roots(
            base.config_dir().join("Drift"),
            base.data_local_dir().join("Drift"),
            base.cache_dir().join("Drift"),
        ))
    }

    /// Builds paths from explicit roots. Useful for tests and portable setups.
    pub fn for_roots(
        config_dir: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
        cache_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            config_dir: config_dir.into(),
            data_dir: data_dir.into(),
            cache_dir: cache_dir.into(),
        }
    }

    /// Creates the three directories if they do not exist yet.
    pub fn ensure(&self) -> Result<(), PlatformError> {
        for dir in [&self.config_dir, &self.data_dir, &self.cache_dir] {
            std::fs::create_dir_all(dir).map_err(|source| PlatformError::CreateDir {
                path: dir.clone(),
                source,
            })?;
        }
        Ok(())
    }

    /// `settings.json` inside the config directory.
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    /// `rules.toml` inside the config directory (consumed from M2 onward).
    pub fn rules_file(&self) -> PathBuf {
        self.config_dir.join("rules.toml")
    }

    /// SQLite state database inside the data directory.
    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("drift.db")
    }

    /// Directory for rolling log files.
    pub fn log_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn ensure_creates_every_directory_and_is_idempotent() {
        let dir = tempdir().unwrap();
        let paths = Paths::for_roots(
            dir.path().join("config"),
            dir.path().join("data"),
            dir.path().join("cache"),
        );

        paths.ensure().unwrap();
        paths.ensure().unwrap();

        assert!(paths.config_dir.is_dir());
        assert!(paths.data_dir.is_dir());
        assert!(paths.cache_dir.is_dir());
    }

    #[test]
    fn derived_files_live_in_their_expected_directories() {
        let paths = Paths::for_roots("/cfg", "/data", "/cache");

        assert_eq!(
            paths.settings_file(),
            PathBuf::from("/cfg").join("settings.json")
        );
        assert_eq!(paths.rules_file(), PathBuf::from("/cfg").join("rules.toml"));
        assert_eq!(
            paths.database_file(),
            PathBuf::from("/data").join("drift.db")
        );
        assert_eq!(paths.log_dir(), PathBuf::from("/data").join("logs"));
    }
}
