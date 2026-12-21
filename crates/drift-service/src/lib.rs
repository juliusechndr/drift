//! Headless orchestration for Drift.
//!
//! A single engine thread owns the SQLite store, the OS filesystem watcher, the active
//! rule set, and all timing state. The desktop app talks to it through [`Library`], a
//! small handle that sends commands and waits for replies, and receives [`Change`]
//! notifications through a callback so it can update the tray and palette.

mod engine;

pub use engine::ServiceConfig;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use drift_core::{FiledFile, InboxItem, RulesState, WatchedFolder};
use drift_platform::PlatformError;
use drift_store::{Store, StoreError};
use thiserror::Error;

/// A one-shot notification for the UI. Each list carries a fresh, complete snapshot when
/// it changed; the counts are always accurate after a change callback.
#[derive(Debug, Clone)]
pub struct Change {
    pub inbox: Option<Vec<InboxItem>>,
    pub folders: Option<Vec<WatchedFolder>>,
    pub rules: Option<RulesState>,
    pub inbox_count: usize,
    pub folder_count: usize,
}

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("filesystem watcher error: {0}")]
    Watch(#[from] notify::Error),
    #[error("`{path}` does not exist or is not a folder")]
    NotADirectory { path: PathBuf },
    #[error("`{path}` is already being watched")]
    AlreadyWatched { path: String },
    #[error("folder {id} is not watched")]
    FolderNotFound { id: i64 },
    #[error("could not determine the home directory: {0}")]
    HomeDirectory(#[source] PlatformError),
    #[error("that file is no longer in the inbox")]
    FileNotInInbox,
    #[error("`{name}` is no longer in its watched folder")]
    SourceMissing { name: String },
    #[error("no rule matches `{name}` yet")]
    NoMatchingRule { name: String },
    #[error("could not {action} `{path}`: {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("the move can no longer be undone: {reason}")]
    UndoUnavailable { reason: String },
    #[error("the background service is no longer running")]
    EngineStopped,
    #[error("could not start the background engine thread: {0}")]
    ThreadSpawn(std::io::Error),
}

pub(crate) type Reply<T> = Sender<Result<T, ServiceError>>;

/// Commands handled by the engine thread.
pub(crate) enum Command {
    AddFolder {
        path: PathBuf,
        reply: Reply<WatchedFolder>,
    },
    RemoveFolder {
        id: i64,
        reply: Reply<()>,
    },
    Folders {
        reply: Reply<Vec<WatchedFolder>>,
    },
    Inbox {
        reply: Reply<Vec<InboxItem>>,
    },
    SetPaused {
        paused: bool,
        reply: Reply<()>,
    },
    Rules {
        reply: Reply<RulesState>,
    },
    ReloadRules {
        reply: Reply<()>,
    },
    ApproveFile {
        id: i64,
        reply: Reply<FiledFile>,
    },
    IgnoreFile {
        id: i64,
        reply: Reply<()>,
    },
    UndoMove {
        operation_id: i64,
        reply: Reply<()>,
    },
    FilePath {
        id: i64,
        reply: Reply<String>,
    },
    Shutdown,
}

/// Everything queued for the engine thread: UI commands and OS watcher events.
pub(crate) enum Message {
    Command(Command),
    Fs(notify::Event),
}

/// Handle to the running engine. Methods are safe to call from any thread and block
/// until the engine replies. Dropping the handle shuts the engine down and joins it.
pub struct Library {
    tx: Sender<Message>,
    join: Option<JoinHandle<()>>,
}

impl Library {
    /// Starts the engine on `store` and returns immediately; startup reconciliation runs
    /// on the engine thread. `rules_file` is watched for edits and re-read as it changes.
    /// `on_change` is called from the engine thread whenever the inbox, watched folders,
    /// or rules change, including an initial snapshot once startup finishes.
    ///
    /// When `paused` is true, no new files are analyzed until [`Library::set_paused`]
    /// resumes; files that arrived in the meantime are picked up by the resume reconcile.
    pub fn spawn(
        store: Store,
        config: ServiceConfig,
        rules_file: impl Into<PathBuf>,
        paused: bool,
        on_change: impl Fn(Change) + Send + Sync + 'static,
    ) -> Result<Self, ServiceError> {
        let home = drift_platform::home_dir().map_err(ServiceError::HomeDirectory)?;
        let (tx, rx) = mpsc::channel();
        let watcher_tx = tx.clone();
        let watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event) => {
                    if !matches!(event.kind, notify::EventKind::Access(_)) {
                        let _ = watcher_tx.send(Message::Fs(event));
                    }
                }
                Err(err) => tracing::warn!(error = %err, "filesystem watcher reported an error"),
            })?;

        let engine = engine::Engine::new(
            store,
            config,
            rules_file.into(),
            home,
            Arc::new(on_change),
            watcher,
            paused,
        );
        let join = thread::Builder::new()
            .name("drift-engine".to_owned())
            .spawn(move || engine.run(rx))
            .map_err(ServiceError::ThreadSpawn)?;

        Ok(Self {
            tx,
            join: Some(join),
        })
    }

    /// Starts watching a folder. Files already present are recorded as a silent baseline;
    /// only files that arrive later (or arrive while Drift is closed) enter the inbox.
    pub fn add_folder(&self, path: impl AsRef<Path>) -> Result<WatchedFolder, ServiceError> {
        self.call(|reply| Command::AddFolder {
            path: path.as_ref().to_owned(),
            reply,
        })
    }

    /// Stops watching a folder and forgets its tracked files, so its inbox items vanish.
    pub fn remove_folder(&self, id: i64) -> Result<(), ServiceError> {
        self.call(|reply| Command::RemoveFolder { id, reply })
    }

    pub fn folders(&self) -> Result<Vec<WatchedFolder>, ServiceError> {
        self.call(|reply| Command::Folders { reply })
    }

    /// The inbox, newest first, with the current rule suggestion attached to each item.
    pub fn inbox(&self) -> Result<Vec<InboxItem>, ServiceError> {
        self.call(|reply| Command::Inbox { reply })
    }

    /// Pausing drops pending checks and ignores watcher events. Resuming re-runs
    /// reconciliation, so files that arrived while paused appear without being lost.
    pub fn set_paused(&self, paused: bool) -> Result<(), ServiceError> {
        self.call(|reply| Command::SetPaused { paused, reply })
    }

    /// Active rules, in evaluation order, plus the last load error if one exists.
    pub fn rules(&self) -> Result<RulesState, ServiceError> {
        self.call(|reply| Command::Rules { reply })
    }

    /// Re-reads `rules.toml` immediately. Edits are also picked up automatically.
    pub fn reload_rules(&self) -> Result<(), ServiceError> {
        self.call(|reply| Command::ReloadRules { reply })
    }

    /// Files a pending item using its current rule suggestion. The move is journaled so
    /// [`Library::undo_move`] can restore it; the returned [`FiledFile`] carries the
    /// journal entry's operation id.
    pub fn approve_file(&self, id: i64) -> Result<FiledFile, ServiceError> {
        self.call(|reply| Command::ApproveFile { id, reply })
    }

    /// Drops a pending item from the inbox without touching the file on disk.
    pub fn ignore_file(&self, id: i64) -> Result<(), ServiceError> {
        self.call(|reply| Command::IgnoreFile { id, reply })
    }

    /// Moves a previously filed file back to its watched folder and restores it to the
    /// inbox as pending.
    pub fn undo_move(&self, operation_id: i64) -> Result<(), ServiceError> {
        self.call(|reply| Command::UndoMove {
            operation_id,
            reply,
        })
    }

    /// Absolute path of a pending inbox item, used for open/reveal.
    pub fn file_path(&self, id: i64) -> Result<String, ServiceError> {
        self.call(|reply| Command::FilePath { id, reply })
    }

    fn call<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> Result<T, ServiceError> {
        let (reply, response) = mpsc::channel();
        self.tx
            .send(Message::Command(make(reply)))
            .map_err(|_| ServiceError::EngineStopped)?;
        response.recv().map_err(|_| ServiceError::EngineStopped)?
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // Ask the engine to stop, then wait for it to drop the watcher and the store.
        let _ = self.tx.send(Message::Command(Command::Shutdown));
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
