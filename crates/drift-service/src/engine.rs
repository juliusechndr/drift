use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use drift_core::{FileKind, WatchedFolder, extension_of, is_ignored_name};
use drift_platform::{
    FileSnapshot, ProbeError, ProbedFile, now_ms, probe_file, snapshot_regular_file,
};
use drift_store::{
    BaselineFile, FILE_STATE_BASELINE, FILE_STATE_PENDING, FileMetadata, NewFile, Store, StoreError,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::{Change, Command, Message, ServiceError};

/// Timing knobs for the watcher pipeline.
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    /// A new file is only analyzed after its size and mtime stay unchanged for this long.
    pub settle: Duration,
    /// How long a vanished tracked file has to reappear before it is forgotten. Covers
    /// editors and downloaders that replace a file through a temporary name.
    pub remove_grace: Duration,
    /// Extra attempts for a file that cannot be inspected yet (for example, still locked).
    pub probe_retries: u32,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            settle: Duration::from_millis(1200),
            remove_grace: Duration::from_millis(500),
            probe_retries: 5,
        }
    }
}

type ChangeCallback = std::sync::Arc<dyn Fn(Change) + Send + Sync + 'static>;

pub(crate) struct Engine {
    store: Store,
    config: ServiceConfig,
    on_change: ChangeCallback,
    watcher: RecommendedWatcher,
    /// Folder id -> canonical root path. Includes folders that are currently missing on
    /// disk; events only arrive for folders whose OS watch succeeded.
    roots: HashMap<i64, PathBuf>,
    /// Pending stability and disappearance checks, keyed by file path.
    checks: HashMap<PathBuf, Check>,
    paused: bool,
}

/// A scheduled check. Both kinds run from the engine's timer loop, so the engine never
/// sleeps while holding work.
enum Check {
    /// Wait until `snapshot` stops changing for `settle`, then analyze the file.
    Candidate(CandidateCheck),
    /// A tracked file vanished; forget it unless it reappears before `due`.
    VerifyTracked(VerifyCheck),
}

struct CandidateCheck {
    folder_id: i64,
    snapshot: FileSnapshot,
    due: Instant,
    retries: u32,
}

struct VerifyCheck {
    folder_id: i64,
    due: Instant,
}

impl Check {
    fn due(&self) -> Instant {
        match self {
            Self::Candidate(check) => check.due,
            Self::VerifyTracked(check) => check.due,
        }
    }

    fn folder_id(&self) -> i64 {
        match self {
            Self::Candidate(check) => check.folder_id,
            Self::VerifyTracked(check) => check.folder_id,
        }
    }
}

/// A direct child of a watched folder as currently seen on disk.
struct DiskEntry {
    path: PathBuf,
    path_str: String,
    name: String,
    snapshot: FileSnapshot,
}

#[derive(Debug, thiserror::Error)]
enum IngestError {
    #[error(transparent)]
    Probe(#[from] ProbeError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl IngestError {
    fn is_not_found(&self) -> bool {
        matches!(self, Self::Probe(err) if err.is_not_found())
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path_string(path))
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    // Windows paths are case-insensitive; event paths normally reuse the watched root's
    // casing, but be forgiving if a backend normalizes it differently.
    cfg!(windows)
        && a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Lists the direct, regular, non-ignored children of `root` with their metadata.
fn scan_disk(root: &Path) -> io::Result<Vec<DiskEntry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)? {
        let Ok(entry) = entry else { continue };
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if is_ignored_name(name) {
            continue;
        }
        let path = entry.path();
        let Ok(Some(snapshot)) = snapshot_regular_file(&path) else {
            continue;
        };
        entries.push(DiskEntry {
            path_str: path_string(&path),
            path,
            name: name.to_owned(),
            snapshot,
        });
    }
    Ok(entries)
}

fn baseline_from_disk(entry: &DiskEntry) -> BaselineFile {
    let ext = extension_of(&entry.name);
    let kind = FileKind::from_extension(&ext).unwrap_or(FileKind::Other);
    BaselineFile {
        path: entry.path_str.clone(),
        name: entry.name.clone(),
        ext,
        kind,
        size_bytes: entry.snapshot.size_bytes,
        modified_at_ms: entry.snapshot.modified_ms,
    }
}

fn probed_to_metadata(probed: ProbedFile) -> FileMetadata {
    FileMetadata {
        name: probed.name,
        ext: probed.ext,
        kind: probed.kind,
        size_bytes: probed.size_bytes,
        modified_at_ms: probed.modified_ms,
        tokens: probed.tokens,
    }
}

impl Engine {
    pub(crate) fn new(
        store: Store,
        config: ServiceConfig,
        on_change: ChangeCallback,
        watcher: RecommendedWatcher,
        paused: bool,
    ) -> Self {
        Self {
            store,
            config,
            on_change,
            watcher,
            roots: HashMap::new(),
            checks: HashMap::new(),
            paused,
        }
    }

    /// Engine thread entry point: load watched folders, reconcile once, then serve
    /// commands, watcher events, and due checks until shutdown.
    pub(crate) fn run(mut self, rx: Receiver<Message>) {
        if let Err(err) = self.startup() {
            tracing::error!(error = %err, "startup reconciliation failed");
        }

        loop {
            let next_due = self.checks.values().map(Check::due).min();
            let message = match next_due {
                Some(due) => {
                    let now = Instant::now();
                    if due <= now {
                        self.process_due_checks(now);
                        continue;
                    }
                    match rx.recv_timeout(due - now) {
                        Ok(message) => message,
                        Err(RecvTimeoutError::Timeout) => {
                            self.process_due_checks(Instant::now());
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match rx.recv() {
                    Ok(message) => message,
                    Err(_) => break,
                },
            };

            match message {
                Message::Fs(event) => self.handle_fs_event(event),
                Message::Command(Command::Shutdown) => break,
                Message::Command(command) => self.handle_command(command),
            }
        }
        tracing::debug!("engine thread stopped");
    }

    fn startup(&mut self) -> Result<(), StoreError> {
        let folders = self.store.list_watched_folders()?;
        for folder in &folders {
            let root = PathBuf::from(&folder.path);
            if root.is_dir() {
                if let Err(err) = self.watcher.watch(&root, RecursiveMode::NonRecursive) {
                    tracing::warn!(
                        folder = %folder.path,
                        error = %err,
                        "could not watch folder; it will only be reconciled at next start"
                    );
                }
            } else {
                tracing::warn!(
                    folder = %folder.path,
                    "watched folder is missing; skipping its watch"
                );
            }
            self.roots.insert(folder.id, root);
        }

        if !self.paused {
            self.reconcile_all(Instant::now());
        }
        // Always publish a full snapshot so the UI's counts match the database.
        self.emit_all_change();
        Ok(())
    }

    fn handle_command(&mut self, command: Command) {
        match command {
            Command::AddFolder { path, reply } => {
                let result = self.add_folder(&path);
                let _ = reply.send(result);
            }
            Command::RemoveFolder { id, reply } => {
                let result = self.remove_folder(id);
                let _ = reply.send(result);
            }
            Command::Folders { reply } => {
                let _ = reply.send(self.folder_list().map_err(ServiceError::from));
            }
            Command::Inbox { reply } => {
                let _ = reply.send(self.store.list_pending_inbox().map_err(ServiceError::from));
            }
            Command::SetPaused { paused, reply } => {
                let result = self.set_paused(paused);
                let _ = reply.send(result);
            }
            Command::Shutdown => {}
        }
    }

    // ── Commands ────────────────────────────────────────────────────────────

    fn add_folder(&mut self, raw: &Path) -> Result<WatchedFolder, ServiceError> {
        let canonical = dunce::canonicalize(raw).map_err(|_| ServiceError::NotADirectory {
            path: raw.to_path_buf(),
        })?;
        if !canonical.is_dir() {
            return Err(ServiceError::NotADirectory {
                path: raw.to_path_buf(),
            });
        }

        let path = path_string(&canonical);
        if self.store.watched_folder_by_path(&path)?.is_some() {
            return Err(ServiceError::AlreadyWatched { path });
        }

        let name = folder_name(&canonical);
        let folder = match self.store.add_watched_folder(&path, &name, now_ms()) {
            Ok(folder) => folder,
            Err(StoreError::AlreadyWatched { path }) => {
                return Err(ServiceError::AlreadyWatched { path });
            }
            Err(err) => return Err(ServiceError::Store(err)),
        };

        // Record what is already here as a silent baseline. A failed scan leaves the
        // baseline empty rather than failing the add; the reconcile below still runs.
        match scan_disk(&canonical) {
            Ok(entries) => {
                let baselines: Vec<BaselineFile> = entries.iter().map(baseline_from_disk).collect();
                match self.store.insert_baseline_files(folder.id, &baselines) {
                    Ok(count) => {
                        tracing::info!(folder = %path, files = count, "recorded existing files as baseline")
                    }
                    Err(err) => {
                        tracing::error!(folder = %path, error = %err, "could not record baseline files")
                    }
                }
            }
            Err(err) => {
                tracing::warn!(folder = %path, error = %err, "could not scan folder for existing files")
            }
        }

        if let Err(err) = self.watcher.watch(&canonical, RecursiveMode::NonRecursive) {
            // Roll back so the UI never lists a folder that cannot be watched.
            if let Err(cleanup_err) = self.store.delete_watched_folder(folder.id) {
                tracing::warn!(folder = %path, error = %cleanup_err, "could not roll back folder after watch failure");
            }
            return Err(ServiceError::Watch(err));
        }
        self.roots.insert(folder.id, canonical.clone());

        // Close the gap between the baseline scan and the OS watch: files created during
        // that window are not in the baseline, so the reconcile picks them up.
        if !self.paused
            && let Err(err) = self.reconcile_folder(folder.id, &canonical, Instant::now())
        {
            tracing::warn!(folder = %path, error = %err, "initial reconcile after adding folder failed");
        }

        tracing::info!(folder = %path, "watching folder");
        self.emit_all_change();
        Ok(WatchedFolder {
            missing: false,
            ..folder
        })
    }

    fn remove_folder(&mut self, id: i64) -> Result<(), ServiceError> {
        let root = self.roots.remove(&id);
        if !self.store.delete_watched_folder(id)? {
            return Err(ServiceError::FolderNotFound { id });
        }
        if let Some(root) = root
            && let Err(err) = self.watcher.unwatch(&root)
        {
            tracing::debug!(folder = %root.display(), error = %err, "could not unwatch folder (it may already be gone)");
        }
        self.checks.retain(|_, check| check.folder_id() != id);
        tracing::info!(folder_id = id, "stopped watching folder");
        self.emit_all_change();
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), ServiceError> {
        if self.paused == paused {
            return Ok(());
        }
        self.paused = paused;
        if paused {
            self.checks.clear();
            tracing::info!("watcher paused; ignoring filesystem events until resumed");
        } else {
            self.reconcile_all(Instant::now());
            tracing::info!("watcher resumed");
            self.emit_inbox_change();
        }
        Ok(())
    }

    // ── Startup & resume reconciliation ─────────────────────────────────────

    fn reconcile_all(&mut self, now: Instant) -> bool {
        let folders: Vec<(i64, PathBuf)> = self
            .roots
            .iter()
            .map(|(id, root)| (*id, root.clone()))
            .collect();
        let mut changed = false;
        for (folder_id, root) in folders {
            match self.reconcile_folder(folder_id, &root, now) {
                Ok(folder_changed) => changed |= folder_changed,
                Err(err) => {
                    tracing::warn!(folder = %root.display(), error = %err, "could not reconcile folder")
                }
            }
        }
        changed
    }

    /// Diffs one watched folder against the database. Pending files that vanished are
    /// forgotten, changed pending files re-enter the stability gate, baseline rows are
    /// refreshed silently, and untracked files are treated as arrivals (immediately when
    /// they are already old, or after settling when they were just written).
    fn reconcile_folder(
        &mut self,
        folder_id: i64,
        root: &Path,
        now: Instant,
    ) -> Result<bool, StoreError> {
        let disk = match scan_disk(root) {
            Ok(entries) => entries,
            Err(err) => {
                // Never treat an unreadable folder as empty: that would forget its files.
                tracing::warn!(folder = %root.display(), error = %err, "could not scan folder; skipping reconciliation");
                return Ok(false);
            }
        };
        let disk_by_path: HashMap<&str, &DiskEntry> = disk
            .iter()
            .map(|entry| (entry.path_str.as_str(), entry))
            .collect();
        let rows = self.store.list_files_in_folder(folder_id)?;
        let mut tracked: HashSet<String> = HashSet::with_capacity(rows.len());
        let mut inbox_changed = false;
        let wall_now = now_ms();
        let settle_ms = i64::try_from(self.config.settle.as_millis()).unwrap_or(i64::MAX);

        for row in rows {
            tracked.insert(row.path.clone());
            let entry = disk_by_path.get(row.path.as_str()).copied();
            match row.state.as_str() {
                FILE_STATE_PENDING => match entry {
                    None => {
                        if self.store.delete_file(row.id)? {
                            inbox_changed = true;
                            tracing::debug!(path = %row.path, "forgot pending file that vanished while not watched");
                        }
                    }
                    Some(entry) => {
                        let changed = row.size_bytes != entry.snapshot.size_bytes
                            || row.modified_at_ms != entry.snapshot.modified_ms;
                        if changed {
                            // Changed (or still being written): let it settle, then refresh.
                            self.schedule_candidate(
                                folder_id,
                                entry.path.clone(),
                                entry.snapshot,
                                now,
                                0,
                            );
                        }
                    }
                },
                FILE_STATE_BASELINE => match entry {
                    None => {
                        self.store.delete_file(row.id)?;
                    }
                    Some(entry) => {
                        let changed = row.size_bytes != entry.snapshot.size_bytes
                            || row.modified_at_ms != entry.snapshot.modified_ms;
                        if changed {
                            self.store.update_file_snapshot(
                                row.id,
                                entry.snapshot.size_bytes,
                                entry.snapshot.modified_ms,
                                wall_now,
                            )?;
                        }
                    }
                },
                // Rows in other states are history; leave them untouched for now.
                _ => {}
            }
        }

        for entry in &disk {
            if tracked.contains(&entry.path_str) {
                continue;
            }
            let age_ms = wall_now.saturating_sub(entry.snapshot.modified_ms);
            if age_ms < settle_ms {
                // Freshly modified: it may still be a download in progress.
                self.schedule_candidate(folder_id, entry.path.clone(), entry.snapshot, now, 0);
                continue;
            }
            match self.ingest_new_file(folder_id, &entry.path, wall_now) {
                Ok(true) => inbox_changed = true,
                Ok(false) => {}
                Err(err) if err.is_not_found() => {}
                Err(err) => {
                    tracing::debug!(path = %entry.path.display(), error = %err, "new file could not be inspected yet; waiting for it to settle");
                    self.schedule_candidate(folder_id, entry.path.clone(), entry.snapshot, now, 0);
                }
            }
        }

        Ok(inbox_changed)
    }

    /// Probes an untracked file and inserts it into the inbox. Returns `false` when the
    /// path turned out to be tracked already (it was never new).
    fn ingest_new_file(
        &mut self,
        folder_id: i64,
        path: &Path,
        wall_now: i64,
    ) -> Result<bool, IngestError> {
        let path_str = path_string(path);
        if self.store.file_by_path(&path_str)?.is_some() {
            return Ok(false);
        }
        let probed = probe_file(path)?;
        let metadata = probed_to_metadata(probed);
        tracing::info!(file = %metadata.name, folder_id, "new file ready for inbox");
        self.store.insert_pending_file(&NewFile {
            folder_id,
            path: path_str,
            detected_at_ms: wall_now,
            metadata,
        })?;
        Ok(true)
    }

    // ── Watcher events ──────────────────────────────────────────────────────

    fn handle_fs_event(&mut self, event: Event) {
        if self.paused || matches!(event.kind, notify::EventKind::Access(_)) {
            return;
        }
        let now = Instant::now();
        for path in event.paths {
            self.handle_path_changed(&path, now);
        }
    }

    fn handle_path_changed(&mut self, path: &Path, now: Instant) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        if is_ignored_name(name) {
            return;
        }
        let Some(folder_id) = self.folder_for_parent(path.parent()) else {
            return;
        };
        let settle = self.config.settle;

        match snapshot_regular_file(path) {
            Ok(Some(snapshot)) => {
                // A file already in the gate changed: debounce from now. When the due
                // check finally sees the same snapshot, it has been quiet for a full
                // settle window.
                if let Some(Check::Candidate(candidate)) = self.checks.get_mut(path) {
                    if candidate.snapshot != snapshot {
                        candidate.snapshot = snapshot;
                        candidate.due = now + settle;
                    }
                    return;
                }
                // A tracked file reappeared before its grace period ended.
                self.checks.remove(path);

                let path_str = path_string(path);
                match self.store.file_by_path(&path_str) {
                    Ok(Some(row)) => {
                        // Baseline, filed, ignored, and trashed rows are not re-queued
                        // when they change, so ordinary edits never flood the inbox.
                        if row.state == FILE_STATE_PENDING {
                            let changed = row.size_bytes != snapshot.size_bytes
                                || row.modified_at_ms != snapshot.modified_ms;
                            if changed {
                                self.schedule_candidate(
                                    folder_id,
                                    path.to_path_buf(),
                                    snapshot,
                                    now,
                                    0,
                                );
                            }
                        }
                    }
                    Ok(None) => {
                        self.schedule_candidate(folder_id, path.to_path_buf(), snapshot, now, 0)
                    }
                    Err(err) => {
                        tracing::warn!(path = %path.display(), error = %err, "could not look up a changed file")
                    }
                }
            }
            // A directory or special file appeared; nothing to queue.
            Ok(None) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // Deleted or renamed away. A queued candidate is simply dropped; a tracked
                // row gets the grace period to come back under the same name.
                if matches!(self.checks.remove(path), Some(Check::Candidate(_))) {
                    return;
                }
                if matches!(self.checks.get(path), Some(Check::VerifyTracked(_))) {
                    return;
                }
                let path_str = path_string(path);
                match self.store.file_by_path(&path_str) {
                    Ok(Some(row))
                        if matches!(
                            row.state.as_str(),
                            FILE_STATE_PENDING | FILE_STATE_BASELINE
                        ) =>
                    {
                        self.checks.insert(
                            path.to_path_buf(),
                            Check::VerifyTracked(VerifyCheck {
                                folder_id,
                                due: now + self.config.remove_grace,
                            }),
                        );
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!(path = %path.display(), error = %err, "could not look up a vanished file")
                    }
                }
            }
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "could not inspect changed path")
            }
        }
    }

    fn folder_for_parent(&self, parent: Option<&Path>) -> Option<i64> {
        let parent = parent?;
        self.roots
            .iter()
            .find(|(_, root)| paths_equal(root, parent))
            .map(|(id, _)| *id)
    }

    fn schedule_candidate(
        &mut self,
        folder_id: i64,
        path: PathBuf,
        snapshot: FileSnapshot,
        now: Instant,
        retries: u32,
    ) {
        self.checks.insert(
            path,
            Check::Candidate(CandidateCheck {
                folder_id,
                snapshot,
                due: now + self.config.settle,
                retries,
            }),
        );
    }

    // ── Due checks ──────────────────────────────────────────────────────────

    fn process_due_checks(&mut self, now: Instant) {
        let due_paths: Vec<PathBuf> = self
            .checks
            .iter()
            .filter(|(_, check)| check.due() <= now)
            .map(|(path, _)| path.clone())
            .collect();
        let mut inbox_changed = false;
        for path in due_paths {
            let Some(check) = self.checks.remove(&path) else {
                continue;
            };
            match check {
                Check::Candidate(check) => {
                    inbox_changed |= self.finish_candidate(&path, check, now)
                }
                Check::VerifyTracked(check) => {
                    inbox_changed |= self.finish_verify(&path, check, now)
                }
            }
        }
        if inbox_changed {
            self.emit_inbox_change();
        }
    }

    /// The gate fired for a candidate. If it stayed unchanged it is analyzed and enters
    /// (or refreshes) the inbox; otherwise it is rescheduled for another settle window.
    fn finish_candidate(&mut self, path: &Path, check: CandidateCheck, now: Instant) -> bool {
        let settle = self.config.settle;
        let reschedule = |checks: &mut HashMap<PathBuf, Check>, snapshot, retries| {
            checks.insert(
                path.to_path_buf(),
                Check::Candidate(CandidateCheck {
                    folder_id: check.folder_id,
                    snapshot,
                    due: now + settle,
                    retries,
                }),
            );
        };

        let current = match snapshot_regular_file(path) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return false, // replaced by a directory or special file
            Err(err) if err.kind() == io::ErrorKind::NotFound => return false,
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "could not re-check candidate");
                if check.retries < self.config.probe_retries {
                    reschedule(&mut self.checks, check.snapshot, check.retries + 1);
                }
                return false;
            }
        };
        if current != check.snapshot {
            // Still changing; wait for another quiet window from now.
            reschedule(&mut self.checks, current, check.retries);
            return false;
        }

        let path_str = path_string(path);
        let existing = match self.store.file_by_path(&path_str) {
            Ok(row) => row,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "could not look up file before ingesting");
                return false;
            }
        };
        let accepts_ingest = match &existing {
            None => true,
            Some(row) => row.state == FILE_STATE_PENDING,
        };
        if !accepts_ingest {
            // Baseline or already-processed rows are left alone.
            return false;
        }

        match probe_file(path) {
            Ok(probed) => {
                let metadata = probed_to_metadata(probed);
                let wall_now = now_ms();
                let name = metadata.name.clone();
                let result = match existing {
                    Some(row) => self
                        .store
                        .update_file_metadata(row.id, &metadata, wall_now)
                        .map(|_| ()),
                    None => self
                        .store
                        .insert_pending_file(&NewFile {
                            folder_id: check.folder_id,
                            path: path_str,
                            detected_at_ms: wall_now,
                            metadata,
                        })
                        .map(|_| ()),
                };
                match result {
                    Ok(()) => {
                        tracing::info!(file = %name, "file ready for inbox");
                        true
                    }
                    Err(err) => {
                        tracing::error!(file = %name, error = %err, "could not store inbox file");
                        false
                    }
                }
            }
            Err(ProbeError::NotAFile { .. }) => false,
            Err(err) if err.is_not_found() => false,
            Err(err) => {
                if check.retries < self.config.probe_retries {
                    tracing::debug!(path = %path.display(), error = %err, "file not inspectable yet; retrying");
                    reschedule(&mut self.checks, check.snapshot, check.retries + 1);
                } else {
                    tracing::warn!(path = %path.display(), error = %err, "giving up on file after repeated inspection failures");
                }
                false
            }
        }
    }

    /// The remove grace period expired. If the file is back, refresh it if needed;
    /// otherwise forget the pending or baseline row.
    fn finish_verify(&mut self, path: &Path, check: VerifyCheck, now: Instant) -> bool {
        let path_str = path_string(path);
        match snapshot_regular_file(path) {
            Ok(Some(snapshot)) => {
                if let Ok(Some(row)) = self.store.file_by_path(&path_str)
                    && row.state == FILE_STATE_PENDING
                    && (row.size_bytes != snapshot.size_bytes
                        || row.modified_at_ms != snapshot.modified_ms)
                {
                    self.schedule_candidate(check.folder_id, path.to_path_buf(), snapshot, now, 0);
                }
                false
            }
            Ok(None) => self.forget_vanished(&path_str),
            Err(err) if err.kind() == io::ErrorKind::NotFound => self.forget_vanished(&path_str),
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "could not check vanished file; keeping its row");
                false
            }
        }
    }

    fn forget_vanished(&mut self, path_str: &str) -> bool {
        match self.store.file_by_path(path_str) {
            Ok(Some(row))
                if matches!(row.state.as_str(), FILE_STATE_PENDING | FILE_STATE_BASELINE) =>
            {
                let was_pending = row.state == FILE_STATE_PENDING;
                match self.store.delete_file(row.id) {
                    Ok(_) => {
                        if was_pending {
                            tracing::debug!(path = %path_str, "pending file vanished");
                        }
                        was_pending
                    }
                    Err(err) => {
                        tracing::warn!(path = %path_str, error = %err, "could not forget vanished file");
                        false
                    }
                }
            }
            Ok(_) => false,
            Err(err) => {
                tracing::warn!(path = %path_str, error = %err, "could not look up vanished file");
                false
            }
        }
    }

    // ── Change notifications ────────────────────────────────────────────────

    fn folder_list(&self) -> Result<Vec<WatchedFolder>, StoreError> {
        let mut folders = self.store.list_watched_folders()?;
        for folder in &mut folders {
            folder.missing = !Path::new(&folder.path).is_dir();
        }
        Ok(folders)
    }

    fn push_change(&self, inbox: bool, folders: bool) {
        let (inbox_items, inbox_count) = if inbox {
            match self.store.list_pending_inbox() {
                Ok(items) => {
                    let count = items.len();
                    (Some(items), count)
                }
                Err(err) => {
                    tracing::error!(error = %err, "could not list inbox for notification");
                    (None, self.store.pending_count().unwrap_or(0))
                }
            }
        } else {
            (None, self.store.pending_count().unwrap_or(0))
        };

        let folder_items = if folders {
            match self.folder_list() {
                Ok(list) => Some(list),
                Err(err) => {
                    tracing::error!(error = %err, "could not list folders for notification");
                    None
                }
            }
        } else {
            None
        };

        (self.on_change)(Change {
            inbox: inbox_items,
            folders: folder_items,
            inbox_count,
            folder_count: self.roots.len(),
        });
    }

    fn emit_all_change(&self) {
        self.push_change(true, true);
    }

    fn emit_inbox_change(&self) {
        self.push_change(true, false);
    }
}
