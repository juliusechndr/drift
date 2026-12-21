//! OS-facing services for Drift.
//!
//! M0 provides the resolved app directories and settings persistence. The filesystem
//! watcher, trash, and open/reveal helpers join this crate in later milestones.

pub mod paths;
pub mod probe;
pub mod settings;

pub use paths::Paths;
pub use probe::{
    FileSnapshot, ProbeError, ProbedFile, now_ms, probe_file, snapshot_regular_file,
    system_time_to_ms,
};
pub use settings::SettingsStore;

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
