//! Headless orchestration for Drift.
//!
//! A single engine thread owns the SQLite store, the OS filesystem watcher, and all
//! timing state. The desktop app talks to it through [`Library`], a small handle that
//! sends commands and waits for replies, and receives [`Change`] notifications through
//! a callback so it can update the tray and palette.

mod engine;

pub use engine::ServiceConfig;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use drift_core::{InboxItem, WatchedFolder};
use drift_store::{Store, StoreError};
use thiserror::Error;

/// A one-shot notification for the UI. `inbox` and `folders` carry fresh, complete
/// snapshots when that list changed; the counts are always accurate.
#[derive(Debug, Clone)]
pub struct Change {
    pub inbox: Option<Vec<InboxItem>>,
    pub folders: Option<Vec<WatchedFolder>>,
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
    /// on the engine thread. `on_change` is called from that thread whenever the inbox or
    /// watched folders change, including an initial snapshot once startup finishes.
    ///
    /// When `paused` is true, no new files are analyzed until [`Library::set_paused`]
    /// resumes; files that arrived in the meantime are picked up by the resume reconcile.
    pub fn spawn(
        store: Store,
        config: ServiceConfig,
        paused: bool,
        on_change: impl Fn(Change) + Send + Sync + 'static,
    ) -> Result<Self, ServiceError> {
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

        let engine = engine::Engine::new(store, config, Arc::new(on_change), watcher, paused);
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

    pub fn inbox(&self) -> Result<Vec<InboxItem>, ServiceError> {
        self.call(|reply| Command::Inbox { reply })
    }

    /// Pausing drops pending checks and ignores watcher events. Resuming re-runs
    /// reconciliation, so files that arrived while paused appear without being lost.
    pub fn set_paused(&self, paused: bool) -> Result<(), ServiceError> {
        self.call(|reply| Command::SetPaused { paused, reply })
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
