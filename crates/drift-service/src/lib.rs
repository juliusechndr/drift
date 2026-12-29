//! Headless orchestration for Drift.
//!
//! A single engine thread owns the SQLite store, the OS filesystem watcher, the active
//! rule set, and all timing state; a tiny worker thread hashes files with BLAKE3 only
//! when duplicate detection needs it. The desktop app talks to the engine through
//! [`Library`], a small handle that sends commands and waits for replies, and receives
//! [`Change`] notifications through a callback so the desktop app can update its UI.

mod engine;

pub use engine::ServiceConfig;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use drift_core::{
    FiledFile, HistoryEntry, InboxItem, Rule, RuleDraft, RulesState, TrashedFile, WatchedFolder,
};
use drift_platform::{PlatformError, TrashOpError};
use drift_store::{Store, StoreError};
use thiserror::Error;

/// A one-shot notification for the UI. Each list carries a fresh, complete snapshot when
/// it changed; the counts are always accurate after a change callback.
#[derive(Debug, Clone)]
pub struct Change {
    pub inbox: Option<Vec<InboxItem>>,
    pub folders: Option<Vec<WatchedFolder>>,
    pub rules: Option<RulesState>,
    pub history: Option<Vec<HistoryEntry>>,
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
    #[error(transparent)]
    Trash(#[from] TrashOpError),
    #[error("the action can no longer be undone: {reason}")]
    UndoUnavailable { reason: String },
    #[error("only a manually filed file can be turned into a rule")]
    NotManualMove,
    #[error("invalid rule: {0}")]
    InvalidRule(String),
    #[error("rule {id} was not found")]
    RuleNotFound { id: i64 },
    #[error("could not save rule: {0}")]
    RulesWrite(String),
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
    CreateRule {
        draft: RuleDraft,
        reply: Reply<Rule>,
    },
    UpdateRule {
        id: i64,
        draft: RuleDraft,
        reply: Reply<Rule>,
    },
    DeleteRule {
        id: i64,
        reply: Reply<()>,
    },
    MoveRule {
        id: i64,
        direction: i32,
        reply: Reply<()>,
    },
    SetRuleEnabled {
        id: i64,
        enabled: bool,
        reply: Reply<()>,
    },
    ApproveFile {
        id: i64,
        reply: Reply<FiledFile>,
    },
    FileToFolder {
        id: i64,
        destination: PathBuf,
        reply: Reply<FiledFile>,
    },
    IgnoreFile {
        id: i64,
        reply: Reply<()>,
    },
    TrashFile {
        id: i64,
        reply: Reply<TrashedFile>,
    },
    UndoOperation {
        operation_id: i64,
        reply: Reply<()>,
    },
    History {
        reply: Reply<Vec<HistoryEntry>>,
    },
    LearnRuleFromOperation {
        operation_id: i64,
        reply: Reply<String>,
    },
    FilePath {
        id: i64,
        reply: Reply<String>,
    },
    Shutdown,
}

/// Everything queued for the engine thread: UI commands, watcher events, and hashes.
pub(crate) enum Message {
    Command(Command),
    Fs(notify::Event),
    Hashed(engine::HashOutcome),
}

/// Handle to the running engine. Methods are safe to call from any thread and block
/// until the engine replies. Dropping the handle shuts the engine down and joins it.
pub struct Library {
    tx: Sender<Message>,
    join: Option<JoinHandle<()>>,
}

impl Library {
    /// Starts the engine on `store` and returns immediately; engine startup reconciliation
    /// runs on the engine thread. `legacy_rules_file` is read once to import old
    /// `rules.toml` rules into an empty rules table; it is not watched afterwards.
    /// `on_change` is called from the engine thread whenever the inbox, watched folders,
    /// rules, or history change, including an initial snapshot once startup finishes.
    ///
    /// When `paused` is true, no new files are analyzed until [`Library::set_paused`]
    /// resumes; files that arrived in the meantime are picked up by the resume reconcile.
    pub fn spawn(
        store: Store,
        config: ServiceConfig,
        legacy_rules_file: impl Into<PathBuf>,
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
        let hash_tx = engine::spawn_hash_worker(tx.clone());

        let engine = engine::Engine::new(
            store,
            config,
            legacy_rules_file.into(),
            home,
            Arc::new(on_change),
            watcher,
            paused,
            hash_tx,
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

    /// The inbox, newest first, with the current rule suggestion and duplicate match.
    pub fn inbox(&self) -> Result<Vec<InboxItem>, ServiceError> {
        self.call(|reply| Command::Inbox { reply })
    }

    /// Pausing drops pending checks and ignores watcher events. Resuming re-runs
    /// reconciliation, so files that arrived while paused appear without being lost.
    pub fn set_paused(&self, paused: bool) -> Result<(), ServiceError> {
        self.call(|reply| Command::SetPaused { paused, reply })
    }

    /// Persisted rules, in evaluation order, plus any legacy-import warning.
    pub fn rules(&self) -> Result<RulesState, ServiceError> {
        self.call(|reply| Command::Rules { reply })
    }

    /// Adds a rule at the bottom of the list and re-evaluates pending suggestions.
    pub fn create_rule(&self, draft: RuleDraft) -> Result<Rule, ServiceError> {
        self.call(|reply| Command::CreateRule { draft, reply })
    }

    /// Updates an existing rule in place.
    pub fn update_rule(&self, id: i64, draft: RuleDraft) -> Result<Rule, ServiceError> {
        self.call(|reply| Command::UpdateRule { id, draft, reply })
    }

    /// Deletes a rule.
    pub fn delete_rule(&self, id: i64) -> Result<(), ServiceError> {
        self.call(|reply| Command::DeleteRule { id, reply })
    }

    /// Moves a rule up (`direction < 0`) or down (`direction > 0`).
    pub fn move_rule(&self, id: i64, direction: i32) -> Result<(), ServiceError> {
        self.call(|reply| Command::MoveRule {
            id,
            direction,
            reply,
        })
    }

    /// Enables or disables a rule without deleting it.
    pub fn set_rule_enabled(&self, id: i64, enabled: bool) -> Result<(), ServiceError> {
        self.call(|reply| Command::SetRuleEnabled { id, enabled, reply })
    }

    /// Files a pending item using its current rule suggestion. The move is journaled and
    /// recorded in the history, so [`Library::undo_operation`] can restore it.
    pub fn approve_file(&self, id: i64) -> Result<FiledFile, ServiceError> {
        self.call(|reply| Command::ApproveFile { id, reply })
    }

    /// Files a pending item to a folder the user chose, keeping its name (with a ` (1)`
    /// suffix if needed). Manual moves can be turned into a rule with
    /// [`Library::learn_rule_from_operation`].
    pub fn file_to_folder(
        &self,
        id: i64,
        destination: impl AsRef<Path>,
    ) -> Result<FiledFile, ServiceError> {
        self.call(|reply| Command::FileToFolder {
            id,
            destination: destination.as_ref().to_owned(),
            reply,
        })
    }

    /// Drops a pending item from the inbox without touching the file on disk.
    pub fn ignore_file(&self, id: i64) -> Result<(), ServiceError> {
        self.call(|reply| Command::IgnoreFile { id, reply })
    }

    /// Moves a pending item to the OS recycle bin / trash, leaving a reversible journal
    /// entry in the history.
    pub fn trash_file(&self, id: i64) -> Result<TrashedFile, ServiceError> {
        self.call(|reply| Command::TrashFile { id, reply })
    }

    /// Reverses a completed operation from the history: moves the file back from its
    /// destination (or restores it from the recycle bin) and returns it to the inbox.
    pub fn undo_operation(&self, operation_id: i64) -> Result<(), ServiceError> {
        self.call(|reply| Command::UndoOperation {
            operation_id,
            reply,
        })
    }

    /// Most recent journal entries (moves and trashes), newest first.
    pub fn history(&self) -> Result<Vec<HistoryEntry>, ServiceError> {
        self.call(|reply| Command::History { reply })
    }

    /// Turns a manual filing into a persistent rule matching the file's extension (or
    /// kind, when there is no extension) to the chosen folder. Returns the new rule's name.
    pub fn learn_rule_from_operation(&self, operation_id: i64) -> Result<String, ServiceError> {
        self.call(|reply| Command::LearnRuleFromOperation {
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
