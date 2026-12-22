//! OS-facing services for Drift: per-user directories and settings, file probing and
//! lazy BLAKE3 hashing, unique-name planning and no-replace moves, atomic text writes,
//! and recycle-bin trash with restore where the platform supports it.

pub mod fsops;
pub mod hash;
pub mod paths;
pub mod probe;
pub mod settings;
pub mod trashops;

pub use fsops::{
    MoveMethod, missing_dirs, move_no_replace, plan_unique_path, remove_empty_dirs, write_atomic,
};
pub use hash::hash_file;
pub use paths::{Paths, home_dir};
pub use probe::{
    FileSnapshot, ProbeError, ProbedFile, now_ms, probe_file, snapshot_regular_file,
    system_time_to_ms,
};
pub use settings::SettingsStore;
pub use trashops::{TrashOpError, move_to_trash, restore_from_trash};

use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("could not determine the current user's home directory")]
    NoHomeDir,
    #[error("failed to create directory `{path}`: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to write `{path}`: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to encode settings: {0}")]
    Encode(#[from] serde_json::Error),
}
