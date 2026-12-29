use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use chrono::Datelike;
use drift_core::{
    DuplicateLocation, DuplicateView, FileKind, FiledFile, HistoryEntry, InboxItem, Rule,
    RuleDraft, RuleInput, RuleMatch, RuleMatchers, RuleSet, RulesState, SuggestionView,
    TemplateContext, TrashedFile, WatchedFolder, extension_of, import_rules_toml, is_ignored_name,
    validate_rule_draft,
};
use drift_platform::{
    FileSnapshot, ProbeError, ProbedFile, TrashOpError, hash_file, missing_dirs, move_no_replace,
    move_to_trash, now_ms, plan_unique_path, probe_file, remove_empty_dirs, restore_from_trash,
    snapshot_regular_file,
};
use drift_store::{
    BaselineFile, FILE_STATE_BASELINE, FILE_STATE_PENDING, FileMetadata, FileRow, NewFile,
    NewFiledFile, OPERATION_DONE, OPERATION_KIND_MOVE, OPERATION_KIND_TRASH, OperationRow, Store,
    StoreError,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};

use crate::{Change, Command, Message, ServiceError};

const LEGACY_RULES_IMPORTED_META: &str = "legacy_rules_imported";
/// Rule name recorded for manually chosen destinations. History hides it, and only manual
/// filings can be turned into a rule.
const MANUAL_RULE_NAME: &str = "Manual";
/// How many journal entries the History view receives.
const HISTORY_LIMIT: usize = 100;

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

// ── Lazy hashing worker ────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum HashOwner {
    File = 0,
    Filed = 1,
}

#[derive(Debug, Clone)]
pub(crate) struct HashJob {
    owner: HashOwner,
    id: i64,
    path: PathBuf,
    size_bytes: u64,
    /// `modified_at_ms` for watched rows, `filed_at_ms` for filed copies. Lets the engine
    /// discard results for rows whose metadata changed while the hash was running.
    stamp: i64,
}

pub(crate) struct HashOutcome {
    job: HashJob,
    result: io::Result<String>,
}

/// Starts the single BLAKE3 worker. It hashes files off the engine thread and posts each
/// result back as [`Message::Hashed`]; it exits once the engine drops its sender.
pub(crate) fn spawn_hash_worker(tx: Sender<Message>) -> Sender<HashJob> {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<HashJob>();
    let _ = std::thread::Builder::new()
        .name("drift-hash".to_owned())
        .spawn(move || {
            while let Ok(job) = job_rx.recv() {
                let result = hash_file(&job.path);
                if tx
                    .send(Message::Hashed(HashOutcome { job, result }))
                    .is_err()
                {
                    break;
                }
            }
        });
    job_tx
}

// ── Engine state ───────────────────────────────────────────────────────────

pub(crate) struct Engine {
    store: Store,
    config: ServiceConfig,
    on_change: ChangeCallback,
    watcher: RecommendedWatcher,
    /// The current user's home directory, used to expand `{{home}}` in rules.
    home: PathBuf,
    /// Path of the legacy `rules.toml`, read once during startup migration only.
    legacy_rules_path: PathBuf,
    /// Compiled rule set loaded from the database.
    rules: RuleSet,
    rules_error: Option<String>,
    /// Folder id -> canonical root path. Includes folders that are currently missing on
    /// disk; events only arrive for folders whose OS watch succeeded.
    roots: HashMap<i64, PathBuf>,
    /// Pending stability and disappearance checks, keyed by file path.
    checks: HashMap<PathBuf, Check>,
    paused: bool,
    hash_tx: Sender<HashJob>,
    /// Jobs already queued or finished, keyed by owner/id/size/stamp so every candidate is
    /// hashed at most once per content version.
    hash_requested: HashSet<(u8, i64, u64, i64)>,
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

/// Journal payload for a move from a watched folder to a rule or chosen destination. It
/// carries everything needed to finish an interrupted move and to restore the inbox row
/// on undo, because the pending `files` row is removed once the move is confirmed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MovePayload {
    file_id: i64,
    folder_id: i64,
    from: String,
    to: String,
    created_dirs: Vec<String>,
    rule_name: String,
    name: String,
    ext: String,
    kind: FileKind,
    size_bytes: u64,
    modified_at_ms: i64,
    tokens: Vec<String>,
    detected_at_ms: i64,
    #[serde(default)]
    content_hash: Option<String>,
}

/// Journal payload for moving a pending file to the OS recycle bin. Undo locates the
/// newest matching trash item by name and original parent folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrashPayload {
    file_id: i64,
    folder_id: i64,
    from: String,
    name: String,
    ext: String,
    kind: FileKind,
    size_bytes: u64,
    modified_at_ms: i64,
    tokens: Vec<String>,
    detected_at_ms: i64,
}

struct DuplicateCandidate {
    owner: HashOwner,
    id: i64,
    path: PathBuf,
    size_bytes: u64,
    stamp: i64,
    name: String,
    of_path: String,
    location: DuplicateLocation,
    content_hash: Option<String>,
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

/// Rules are written with `/` separators. On Windows convert them to native separators so
/// displayed paths stay consistent and `Path::strip_prefix(home)` matches.
#[cfg(windows)]
fn render_destination(raw: &str) -> PathBuf {
    PathBuf::from(raw.replace('/', "\\"))
}

#[cfg(not(windows))]
fn render_destination(raw: &str) -> PathBuf {
    PathBuf::from(raw)
}

/// Formats a destination with the home directory shortened to `~`.
fn display_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        Err(_) => path.display().to_string(),
    }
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

// ── Learned-rule helpers ───────────────────────────────────────────────────

/// Builds a destination template for `dir`: `{{home}}/...` when it sits inside the home
/// directory, otherwise an absolute path with `/` separators (valid on every platform).
fn destination_template(dir: &Path, home: &Path) -> String {
    match dir.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "{{home}}".to_owned(),
        Ok(rest) => format!("{{{{home}}}}/{}", rest.to_string_lossy().replace('\\', "/")),
        Err(_) => dir.to_string_lossy().replace('\\', "/"),
    }
}

/// Picks a unique rule name based on the destination folder, falling back to the
/// conditions when the destination has no usable folder segment.
fn auto_rule_name(draft: &RuleDraft, existing: &HashSet<String>) -> String {
    let folder_name = draft
        .destination
        .split(['/', '\\'])
        .rev()
        .map(str::trim)
        .find(|part| {
            !part.is_empty()
                && !part.starts_with("{{")
                && *part != "."
                && *part != ".."
                && *part != ":"
        })
        .filter(|part| *part != "~" && part.len() <= 40)
        .map(str::to_owned);
    let kind_or_type = if !draft.matchers.ext.is_empty() {
        format!(
            "{} files",
            draft.matchers.ext.join(" + ").to_ascii_uppercase()
        )
    } else if !draft.matchers.kind.is_empty() {
        match draft.matchers.kind.as_slice() {
            [single] => capitalize_kind(*single),
            kinds => format!("{} files", kinds.len()),
        }
    } else if let Some(contains) = &draft.matchers.name_contains {
        format!("Name: {contains}")
    } else {
        "Rule".to_owned()
    };
    let base = folder_name.unwrap_or(kind_or_type);
    let base = if base.trim().is_empty() {
        "Rule".to_owned()
    } else {
        base.trim().to_owned()
    };
    if !existing.contains(&base.to_lowercase()) {
        return base;
    }
    for number in 2..=9999u32 {
        let candidate = format!("{base} {number}");
        if !existing.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    format!("{base} {}", now_ms())
}

fn capitalize_kind(kind: FileKind) -> String {
    let mut chars = kind.as_str().chars();
    match chars.next() {
        Some(first) => format!("{}{} files", first.to_ascii_uppercase(), chars.as_str()),
        None => "Files".to_owned(),
    }
}

impl Engine {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        store: Store,
        config: ServiceConfig,
        rules_path: PathBuf,
        home: PathBuf,
        on_change: ChangeCallback,
        watcher: RecommendedWatcher,
        paused: bool,
        hash_tx: Sender<HashJob>,
    ) -> Self {
        Self {
            store,
            config,
            on_change,
            watcher,
            home,
            legacy_rules_path: rules_path,
            rules: RuleSet::empty(),
            rules_error: None,
            roots: HashMap::new(),
            checks: HashMap::new(),
            paused,
            hash_tx,
            hash_requested: HashSet::new(),
        }
    }

    /// Engine thread entry point: load rules and watched folders, recover interrupted
    /// operations, reconcile once, then serve commands, watcher events, hashes, and
    /// timers until shutdown.
    pub(crate) fn run(mut self, rx: Receiver<Message>) {
        if let Err(err) = self.startup() {
            tracing::error!(error = %err, "startup reconciliation failed");
        }

        loop {
            let next_checks = self.checks.values().map(Check::due).min();
            let message = match next_checks {
                Some(due) => {
                    let now = Instant::now();
                    if due <= now {
                        self.process_timers(now);
                        continue;
                    }
                    match rx.recv_timeout(due - now) {
                        Ok(message) => message,
                        Err(RecvTimeoutError::Timeout) => {
                            self.process_timers(Instant::now());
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
                Message::Hashed(outcome) => self.handle_hash_result(outcome),
                Message::Command(Command::Shutdown) => break,
                Message::Command(command) => self.handle_command(command),
            }
        }
        tracing::debug!("engine thread stopped");
    }

    fn startup(&mut self) -> Result<(), StoreError> {
        // Rules first so the initial inbox snapshot already carries suggestions.
        self.import_legacy_rules();
        self.refresh_rules_from_store();

        self.recover_pending_operations();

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
        // Always publish a full snapshot so the UI's counts and history match the database.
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
                let _ = reply.send(self.inbox_snapshot().map_err(ServiceError::from));
            }
            Command::SetPaused { paused, reply } => {
                let result = self.set_paused(paused);
                let _ = reply.send(result);
            }
            Command::Rules { reply } => {
                let _ = reply.send(self.rules_state());
            }
            Command::CreateRule { draft, reply } => {
                let result = self.create_rule(draft);
                let _ = reply.send(result);
            }
            Command::UpdateRule { id, draft, reply } => {
                let result = self.update_rule(id, draft);
                let _ = reply.send(result);
            }
            Command::DeleteRule { id, reply } => {
                let result = self.delete_rule(id);
                let _ = reply.send(result);
            }
            Command::MoveRule {
                id,
                direction,
                reply,
            } => {
                let result = self.move_rule(id, direction);
                let _ = reply.send(result);
            }
            Command::SetRuleEnabled { id, enabled, reply } => {
                let result = self.set_rule_enabled(id, enabled);
                let _ = reply.send(result);
            }
            Command::ApproveFile { id, reply } => {
                let result = self.approve_file(id);
                let _ = reply.send(result);
            }
            Command::FileToFolder {
                id,
                destination,
                reply,
            } => {
                let result = self.file_to_folder(id, &destination);
                let _ = reply.send(result);
            }
            Command::IgnoreFile { id, reply } => {
                let result = self.ignore_file(id);
                let _ = reply.send(result);
            }
            Command::TrashFile { id, reply } => {
                let result = self.trash_file(id);
                let _ = reply.send(result);
            }
            Command::UndoOperation {
                operation_id,
                reply,
            } => {
                let result = self.undo_operation(operation_id);
                let _ = reply.send(result);
            }
            Command::History { reply } => {
                let _ = reply.send(Ok(self.history_snapshot()));
            }
            Command::LearnRuleFromOperation {
                operation_id,
                reply,
            } => {
                let result = self.learn_rule_from_operation(operation_id);
                let _ = reply.send(result);
            }
            Command::FilePath { id, reply } => {
                let result = self.file_path(id);
                let _ = reply.send(result);
            }
            Command::Shutdown => {}
        }
    }

    // ── Folder commands ─────────────────────────────────────────────────────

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

    // ── Rules ───────────────────────────────────────────────────────────────

    fn template_context(&self) -> TemplateContext<'_> {
        let today = chrono::Local::now().date_naive();
        TemplateContext {
            home: &self.home,
            year: today.year(),
            month: today.month(),
            day: today.day(),
        }
    }

    /// Imports legacy `rules.toml` once per database when the rules table is still empty.
    /// The legacy file is left untouched. Errors become a non-blocking Rules warning.
    fn import_legacy_rules(&mut self) {
        if self
            .store
            .meta_value(LEGACY_RULES_IMPORTED_META)
            .ok()
            .flatten()
            .as_deref()
            == Some("1")
        {
            return;
        }
        let result = (|| -> Result<(), String> {
            let existing = self
                .store
                .list_rules()
                .map_err(|err| format!("Could not check rules table: {err}"))?;
            if existing.is_empty() {
                match fs::read_to_string(&self.legacy_rules_path) {
                    Ok(source) => {
                        let drafts = import_rules_toml(&source)
                            .map_err(|err| format!("Couldn't import old rules.toml: {err}"))?;
                        let validated = drafts
                            .into_iter()
                            .map(|draft| validate_rule_draft(draft, &self.home))
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|err| format!("Couldn't import old rules.toml: {err}"))?;
                        if !validated.is_empty() {
                            self.store
                                .insert_imported_rules(&validated, now_ms())
                                .map_err(|err| format!("Couldn't save imported rules: {err}"))?;
                            tracing::info!(
                                count = validated.len(),
                                "imported legacy rules.toml rules"
                            );
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => {
                        return Err(format!("Couldn't read old rules.toml: {err}"));
                    }
                }
            }
            Ok(())
        })();
        if let Err(message) = result {
            tracing::warn!(error = %message, "legacy rules import failed");
            self.rules_error = Some(message);
        }
        if let Err(err) = self.store.set_meta_value(LEGACY_RULES_IMPORTED_META, "1") {
            tracing::warn!(error = %err, "could not record legacy rules migration");
            if self.rules_error.is_none() {
                self.rules_error = Some(format!("Could not record rules migration: {err}"));
            }
        }
    }

    /// Recompiles the rule set from the database. Keeps any existing `rules_error` warning
    /// (such as a failed legacy import) so the Rules view can display it.
    fn refresh_rules_from_store(&mut self) {
        match self.store.list_rules() {
            Ok(rules) => match RuleSet::from_rules(&rules).and_then(|set| {
                set.validate_paths(&self.home)?;
                Ok(set)
            }) {
                Ok(rules) => {
                    self.rules = rules;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "stored rules could not be loaded");
                    self.rules_error = Some(err.to_string());
                }
            },
            Err(err) => {
                tracing::warn!(error = %err, "could not read rules from database");
                self.rules_error = Some(format!("Could not load rules: {err}"));
            }
        }
    }

    /// Applies a successful rule mutation: recompiles, clears old warnings, and notifies
    /// the UI with a refreshed rules state and refreshed inbox suggestions.
    fn after_rule_change(&mut self) -> Result<(), ServiceError> {
        self.rules_error = None;
        let rules = self.store.list_rules()?;
        let compiled = RuleSet::from_rules(&rules)
            .and_then(|set| {
                set.validate_paths(&self.home)?;
                Ok(set)
            })
            .map_err(|err| ServiceError::InvalidRule(err.to_string()))?;
        self.rules = compiled;
        self.push_change(true, false, true, false);
        Ok(())
    }

    fn prepare_rule_draft(
        &self,
        mut draft: RuleDraft,
        exclude_id: Option<i64>,
    ) -> Result<RuleDraft, ServiceError> {
        let existing = self.store.list_rules()?;
        let names: HashSet<String> = existing
            .iter()
            .filter(|rule| Some(rule.id) != exclude_id)
            .map(|rule| rule.name.to_lowercase())
            .collect();
        if draft.name.trim().is_empty() {
            draft.name = auto_rule_name(&draft, &names);
        }
        let draft = validate_rule_draft(draft, &self.home)
            .map_err(|err| ServiceError::InvalidRule(err.to_string()))?;
        if names.contains(&draft.name.to_lowercase()) {
            return Err(ServiceError::InvalidRule(
                "A rule with this name already exists".to_owned(),
            ));
        }
        Ok(draft)
    }

    fn create_rule(&mut self, draft: RuleDraft) -> Result<Rule, ServiceError> {
        let draft = self.prepare_rule_draft(draft, None)?;
        let rule = match self.store.insert_rule(&draft, false, now_ms()) {
            Ok(rule) => rule,
            Err(StoreError::RuleNameTaken { .. }) => {
                return Err(ServiceError::InvalidRule(
                    "A rule with this name already exists".to_owned(),
                ));
            }
            Err(err) => return Err(ServiceError::Store(err)),
        };
        tracing::info!(rule = %rule.name, id = rule.id, "created rule");
        self.after_rule_change()?;
        Ok(rule)
    }

    fn update_rule(&mut self, id: i64, draft: RuleDraft) -> Result<Rule, ServiceError> {
        let draft = self.prepare_rule_draft(draft, Some(id))?;
        let rule = match self.store.update_rule(id, &draft, now_ms()) {
            Ok(Some(rule)) => rule,
            Ok(None) => return Err(ServiceError::RuleNotFound { id }),
            Err(StoreError::RuleNameTaken { .. }) => {
                return Err(ServiceError::InvalidRule(
                    "A rule with this name already exists".to_owned(),
                ));
            }
            Err(err) => return Err(ServiceError::Store(err)),
        };
        tracing::info!(rule = %rule.name, id = rule.id, "updated rule");
        self.after_rule_change()?;
        Ok(rule)
    }

    fn delete_rule(&mut self, id: i64) -> Result<(), ServiceError> {
        if !self.store.delete_rule(id)? {
            return Err(ServiceError::RuleNotFound { id });
        }
        tracing::info!(rule_id = id, "deleted rule");
        self.after_rule_change()?;
        Ok(())
    }

    fn move_rule(&mut self, id: i64, direction: i32) -> Result<(), ServiceError> {
        if self.store.move_rule(id, direction)?.is_none() {
            return Err(ServiceError::RuleNotFound { id });
        }
        self.after_rule_change()?;
        Ok(())
    }

    fn set_rule_enabled(&mut self, id: i64, enabled: bool) -> Result<(), ServiceError> {
        if !self.store.set_rule_enabled(id, enabled, now_ms())? {
            return Err(ServiceError::RuleNotFound { id });
        }
        tracing::info!(rule_id = id, enabled, "changed rule enabled state");
        self.after_rule_change()?;
        Ok(())
    }

    fn rules_state(&self) -> Result<RulesState, ServiceError> {
        let rules = self.store.list_rules()?;
        Ok(RulesState {
            rules,
            error: self.rules_error.clone(),
        })
    }

    // ── Suggestions & duplicates ────────────────────────────────────────────

    fn suggestion_view(
        &self,
        name: &str,
        ext: &str,
        kind: FileKind,
        size_bytes: u64,
    ) -> Option<SuggestionView> {
        let context = self.template_context();
        let matched = self.rules.evaluate(
            &RuleInput {
                name,
                ext,
                kind,
                size_bytes,
            },
            &context,
        )?;
        let destination_dir = render_destination(&matched.destination);
        let target_path = plan_unique_path(&destination_dir, &matched.file_name);
        let target_name = target_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| matched.file_name.clone());
        Some(SuggestionView {
            rule_name: matched.rule_name,
            priority: matched.priority,
            destination_dir: path_string(&destination_dir),
            destination_display: display_path(&destination_dir, &self.home),
            renamed: target_name != name,
            suggested_name: target_name,
        })
    }

    /// Queues a BLAKE3 job at most once per owner/id/size/stamp.
    fn schedule_hash(
        &mut self,
        owner: HashOwner,
        id: i64,
        path: PathBuf,
        size_bytes: u64,
        stamp: i64,
    ) {
        let key = (owner as u8, id, size_bytes, stamp);
        if self.hash_requested.insert(key)
            && let Err(err) = self.hash_tx.send(HashJob {
                owner,
                id,
                path,
                size_bytes,
                stamp,
            })
        {
            tracing::warn!(error = %err, "could not queue a hash job");
        }
    }

    /// Returns the first byte-identical file for an inbox row, scheduling lazy BLAKE3
    /// hashes for the row and its same-size candidates along the way.
    ///
    /// Candidates are baselines (any), older pending files, then previously filed copies.
    /// Only the newer of two identical pending files is flagged, so a pair does not
    /// point at each other. Zero-byte files are ignored as duplicate noise.
    fn duplicate_for(&mut self, item: &InboxItem, row: &FileRow) -> Option<DuplicateView> {
        if item.size_bytes == 0 || row.state != FILE_STATE_PENDING {
            return None;
        }
        let others = match self.store.active_files_with_size(item.size_bytes, item.id) {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(error = %err, "could not list duplicate candidates");
                return None;
            }
        };
        let filed = match self.store.filed_files_with_size(item.size_bytes) {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(error = %err, "could not list filed duplicate candidates");
                return None;
            }
        };

        let mut candidates: Vec<DuplicateCandidate> = Vec::new();
        for other in others {
            if other.state == FILE_STATE_PENDING && other.id >= row.id {
                continue;
            }
            candidates.push(DuplicateCandidate {
                owner: HashOwner::File,
                id: other.id,
                path: PathBuf::from(&other.path),
                size_bytes: other.size_bytes,
                stamp: other.modified_at_ms,
                name: other.name,
                of_path: other.path,
                location: DuplicateLocation::Watched,
                content_hash: other.content_hash,
            });
        }
        for copy in filed {
            candidates.push(DuplicateCandidate {
                owner: HashOwner::Filed,
                id: copy.id,
                path: PathBuf::from(&copy.path),
                size_bytes: copy.size_bytes,
                stamp: copy.filed_at_ms,
                name: copy.original_name,
                of_path: copy.path,
                location: DuplicateLocation::Filed,
                content_hash: copy.content_hash,
            });
        }
        if candidates.is_empty() {
            return None;
        }

        if row.content_hash.is_none() {
            self.schedule_hash(
                HashOwner::File,
                row.id,
                PathBuf::from(&row.path),
                row.size_bytes,
                row.modified_at_ms,
            );
        }
        for candidate in &candidates {
            if candidate.content_hash.is_none() {
                self.schedule_hash(
                    candidate.owner,
                    candidate.id,
                    candidate.path.clone(),
                    candidate.size_bytes,
                    candidate.stamp,
                );
            }
        }

        let own_hash = row.content_hash.as_deref()?;
        for candidate in &candidates {
            if candidate.content_hash.as_deref() == Some(own_hash) {
                return Some(DuplicateView {
                    of_name: candidate.name.clone(),
                    of_path: candidate.of_path.clone(),
                    location: candidate.location,
                });
            }
        }
        None
    }

    fn handle_hash_result(&mut self, outcome: HashOutcome) {
        let job = outcome.job;
        match outcome.result {
            Ok(hash) => {
                let updated = match job.owner {
                    HashOwner::File => match self.store.file_by_id(job.id) {
                        Ok(Some(row))
                            if row.path == path_string(&job.path)
                                && row.size_bytes == job.size_bytes
                                && row.modified_at_ms == job.stamp =>
                        {
                            self.store.set_file_hash(row.id, &hash).unwrap_or(false)
                        }
                        _ => false,
                    },
                    HashOwner::Filed => match self.store.filed_file_by_id(job.id) {
                        Ok(Some(row))
                            if row.path == path_string(&job.path)
                                && row.size_bytes == job.size_bytes
                                && row.filed_at_ms == job.stamp =>
                        {
                            self.store
                                .set_filed_file_hash(row.id, &hash)
                                .unwrap_or(false)
                        }
                        _ => false,
                    },
                };
                if updated {
                    tracing::debug!(path = %job.path.display(), "cached content hash for duplicate detection");
                    self.emit_inbox_change();
                }
            }
            Err(err) => tracing::debug!(
                path = %job.path.display(),
                error = %err,
                "could not hash a file for duplicate detection"
            ),
        }
    }

    /// The inbox, newest first, with each item's current suggestion and duplicate match.
    fn inbox_snapshot(&mut self) -> Result<Vec<InboxItem>, StoreError> {
        let mut items = self.store.list_pending_inbox()?;
        for item in &mut items {
            item.suggestion =
                self.suggestion_view(&item.name, &item.ext, item.kind, item.size_bytes);
            item.duplicate = match self.store.file_by_id(item.id) {
                Ok(Some(row)) => self.duplicate_for(item, &row),
                _ => None,
            };
        }
        Ok(items)
    }

    // ── Filing, ignoring, trashing, undo ────────────────────────────────────

    /// Makes sure a pending row still has its file on disk. A vanished source is forgotten
    /// from the inbox and reported to the caller.
    fn ensure_source_present(&mut self, row: &FileRow) -> Result<(), ServiceError> {
        let from = PathBuf::from(&row.path);
        match snapshot_regular_file(&from) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(ServiceError::SourceMissing {
                name: row.name.clone(),
            }),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if self.store.delete_file(row.id)? {
                    self.emit_inbox_change();
                }
                Err(ServiceError::SourceMissing {
                    name: row.name.clone(),
                })
            }
            Err(err) => Err(ServiceError::Io {
                action: "inspect",
                path: from,
                source: err,
            }),
        }
    }

    /// Moves a pending file to its rule destination.
    fn approve_file(&mut self, id: i64) -> Result<FiledFile, ServiceError> {
        let Some(row) = self.store.file_by_id(id)? else {
            return Err(ServiceError::FileNotInInbox);
        };
        if row.state != FILE_STATE_PENDING {
            return Err(ServiceError::FileNotInInbox);
        }
        self.ensure_source_present(&row)?;

        let matched: RuleMatch = {
            let context = self.template_context();
            self.rules
                .evaluate(
                    &RuleInput {
                        name: &row.name,
                        ext: &row.ext,
                        kind: row.kind,
                        size_bytes: row.size_bytes,
                    },
                    &context,
                )
                .ok_or_else(|| ServiceError::NoMatchingRule {
                    name: row.name.clone(),
                })?
        };
        let destination_dir = render_destination(&matched.destination);
        self.execute_file(row, destination_dir, matched.file_name, matched.rule_name)
    }

    /// Moves a pending file to a folder the user picked, keeping its name.
    fn file_to_folder(&mut self, id: i64, destination: &Path) -> Result<FiledFile, ServiceError> {
        let Some(row) = self.store.file_by_id(id)? else {
            return Err(ServiceError::FileNotInInbox);
        };
        if row.state != FILE_STATE_PENDING {
            return Err(ServiceError::FileNotInInbox);
        }
        self.ensure_source_present(&row)?;
        let destination_dir =
            dunce::canonicalize(destination).map_err(|_| ServiceError::NotADirectory {
                path: destination.to_path_buf(),
            })?;
        if !destination_dir.is_dir() {
            return Err(ServiceError::NotADirectory {
                path: destination.to_path_buf(),
            });
        }
        let base_name = row.name.clone();
        self.execute_file(row, destination_dir, base_name, MANUAL_RULE_NAME.to_owned())
    }

    /// Commits a planned file move: create folders, plan a unique target, journal the
    /// move, move with no-replace semantics, then atomically record the filed copy and
    /// retire the pending row. Any failure rolls back the filesystem so the journal and
    /// inbox agree.
    fn execute_file(
        &mut self,
        row: FileRow,
        destination_dir: PathBuf,
        base_name: String,
        rule_name: String,
    ) -> Result<FiledFile, ServiceError> {
        let from = PathBuf::from(&row.path);
        let missing = missing_dirs(&destination_dir);
        if let Err(err) = fs::create_dir_all(&destination_dir) {
            remove_empty_dirs(&missing);
            return Err(ServiceError::Io {
                action: "create folder",
                path: destination_dir,
                source: err,
            });
        }
        let target_path = plan_unique_path(&destination_dir, &base_name);
        let target_name = target_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| base_name.clone());
        let target_path_string = path_string(&target_path);

        let payload = MovePayload {
            file_id: row.id,
            folder_id: row.folder_id,
            from: row.path.clone(),
            to: target_path_string.clone(),
            created_dirs: missing.iter().map(|dir| path_string(dir)).collect(),
            rule_name: rule_name.clone(),
            name: row.name.clone(),
            ext: row.ext.clone(),
            kind: row.kind,
            size_bytes: row.size_bytes,
            modified_at_ms: row.modified_at_ms,
            tokens: row.tokens.clone(),
            detected_at_ms: row.detected_at_ms,
            content_hash: row.content_hash.clone(),
        };
        let payload_json = match serde_json::to_string(&payload) {
            Ok(json) => json,
            Err(err) => {
                remove_empty_dirs(&missing);
                return Err(ServiceError::Io {
                    action: "journal",
                    path: from,
                    source: io::Error::other(err),
                });
            }
        };

        // Journal first, then move, then confirm in one transaction.
        let operation_id =
            match self
                .store
                .insert_pending_operation(OPERATION_KIND_MOVE, &payload_json, now_ms())
            {
                Ok(id) => id,
                Err(err) => {
                    remove_empty_dirs(&missing);
                    return Err(ServiceError::Store(err));
                }
            };
        if let Err(err) = move_no_replace(&from, &target_path) {
            let _ = self.store.delete_operation(operation_id);
            remove_empty_dirs(&missing);
            return Err(ServiceError::Io {
                action: "move",
                path: from,
                source: err,
            });
        }

        let completed_at_ms = now_ms();
        let completion = self.store.complete_filing_operation(
            operation_id,
            row.id,
            &NewFiledFile {
                path: &target_path_string,
                original_name: &row.name,
                size_bytes: row.size_bytes,
                content_hash: row.content_hash.as_deref(),
                filed_at_ms: completed_at_ms,
            },
            completed_at_ms,
        );
        let completion_error: Option<io::Error> = match completion {
            Ok(true) => None,
            Ok(false) => Some(io::Error::other("the journal entry was no longer pending")),
            Err(err) => Some(io::Error::other(err.to_string())),
        };
        if let Some(completion_error) = completion_error {
            // Put the file back so the journal and the inbox agree. If even that fails,
            // the operation stays pending and startup recovery finishes the story.
            match move_no_replace(&target_path, &from) {
                Ok(_) => {
                    let _ = self.store.delete_operation(operation_id);
                    remove_empty_dirs(&missing);
                    return Err(ServiceError::Io {
                        action: "journal",
                        path: target_path,
                        source: completion_error,
                    });
                }
                Err(rollback_err) => {
                    tracing::error!(
                        operation = operation_id,
                        from = %row.path,
                        to = %target_path.display(),
                        error = %rollback_err,
                        "could not roll back a move after a journal failure; startup recovery will finish it"
                    );
                    return Err(ServiceError::Io {
                        action: "roll back",
                        path: target_path,
                        source: rollback_err,
                    });
                }
            }
        }

        tracing::info!(
            file = %row.name,
            target = %target_path_string,
            rule = %rule_name,
            "filed file"
        );
        self.emit_activity_change();
        Ok(FiledFile {
            operation_id,
            original_name: row.name,
            target_name,
            destination_dir: path_string(&destination_dir),
            destination_display: display_path(&destination_dir, &self.home),
            target_path: target_path_string,
            rule_name,
        })
    }

    /// Drops a pending item from the inbox. The file itself is left untouched.
    fn ignore_file(&mut self, id: i64) -> Result<(), ServiceError> {
        let Some(row) = self.store.file_by_id(id)? else {
            return Err(ServiceError::FileNotInInbox);
        };
        if row.state != FILE_STATE_PENDING {
            return Err(ServiceError::FileNotInInbox);
        }
        if self.store.delete_file(row.id)? {
            tracing::info!(file = %row.name, "ignored file; it stays where it is");
            self.emit_inbox_change();
        }
        Ok(())
    }

    fn file_path(&self, id: i64) -> Result<String, ServiceError> {
        match self.store.file_by_id(id)? {
            Some(row) if row.state == FILE_STATE_PENDING => Ok(row.path),
            _ => Err(ServiceError::FileNotInInbox),
        }
    }

    /// Moves a pending file to the OS recycle bin, journaled so undo can restore it.
    fn trash_file(&mut self, id: i64) -> Result<TrashedFile, ServiceError> {
        let Some(row) = self.store.file_by_id(id)? else {
            return Err(ServiceError::FileNotInInbox);
        };
        if row.state != FILE_STATE_PENDING {
            return Err(ServiceError::FileNotInInbox);
        }
        self.ensure_source_present(&row)?;

        let payload = TrashPayload {
            file_id: row.id,
            folder_id: row.folder_id,
            from: row.path.clone(),
            name: row.name.clone(),
            ext: row.ext.clone(),
            kind: row.kind,
            size_bytes: row.size_bytes,
            modified_at_ms: row.modified_at_ms,
            tokens: row.tokens.clone(),
            detected_at_ms: row.detected_at_ms,
        };
        let payload_json = serde_json::to_string(&payload).map_err(|err| ServiceError::Io {
            action: "journal",
            path: PathBuf::from(&row.path),
            source: io::Error::other(err),
        })?;
        let operation_id =
            self.store
                .insert_pending_operation(OPERATION_KIND_TRASH, &payload_json, now_ms())?;

        if let Err(err) = move_to_trash(Path::new(&row.path)) {
            let _ = self.store.delete_operation(operation_id);
            return Err(ServiceError::Trash(err));
        }

        let completion = self
            .store
            .complete_move_operation(operation_id, Some(row.id), now_ms());
        let completion_error: Option<String> = match completion {
            Ok(true) => None,
            Ok(false) => Some("the journal entry was no longer pending".to_owned()),
            Err(err) => Some(err.to_string()),
        };
        if let Some(message) = completion_error {
            // The file is in the recycle bin; try to bring it back so the pending row
            // stays truthful. If that fails, the operation stays pending and startup
            // recovery completes it.
            let parent = Path::new(&row.path)
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            match restore_from_trash(&row.name, &parent) {
                Ok(()) => {
                    let _ = self.store.delete_operation(operation_id);
                }
                Err(restore_err) => tracing::error!(
                    file = %row.name,
                    error = %restore_err,
                    completion_error = %message,
                    "could not restore a file after its trash journal failed; startup recovery will finish it"
                ),
            }
            return Err(ServiceError::Io {
                action: "journal",
                path: PathBuf::from(&row.path),
                source: io::Error::other(message),
            });
        }

        tracing::info!(file = %row.name, "moved file to Trash");
        self.emit_activity_change();
        Ok(TrashedFile {
            operation_id,
            original_name: row.name,
        })
    }

    /// Reverses a completed move or trash from the history.
    fn undo_operation(&mut self, operation_id: i64) -> Result<(), ServiceError> {
        let Some(operation) = self.store.operation_by_id(operation_id)? else {
            return Err(ServiceError::UndoUnavailable {
                reason: "its journal entry is missing".to_owned(),
            });
        };
        if operation.status != OPERATION_DONE {
            return Err(ServiceError::UndoUnavailable {
                reason: "it is no longer available".to_owned(),
            });
        }
        match operation.kind.as_str() {
            OPERATION_KIND_MOVE => self.undo_move_operation(&operation),
            OPERATION_KIND_TRASH => self.undo_trash_operation(&operation),
            _ => Err(ServiceError::UndoUnavailable {
                reason: "this kind of action cannot be undone".to_owned(),
            }),
        }
    }

    fn folder_is_watched(&self, folder_id: i64) -> Result<bool, StoreError> {
        Ok(self
            .store
            .list_watched_folders()?
            .iter()
            .any(|folder| folder.id == folder_id))
    }

    /// Reverses a completed move: the file goes back to its original path and returns to
    /// the inbox as a pending row with its original metadata and detection time. Empty
    /// destination folders created by the move are removed again.
    fn undo_move_operation(&mut self, operation: &OperationRow) -> Result<(), ServiceError> {
        let payload: MovePayload = serde_json::from_str(&operation.payload).map_err(|_| {
            ServiceError::UndoUnavailable {
                reason: "its journal entry could not be read".to_owned(),
            }
        })?;
        if !self.folder_is_watched(payload.folder_id)? {
            return Err(ServiceError::UndoUnavailable {
                reason: "its original folder is no longer watched".to_owned(),
            });
        }

        let from = PathBuf::from(&payload.from);
        let to = PathBuf::from(&payload.to);
        if let Some(parent) = from.parent()
            && !parent.is_dir()
        {
            return Err(ServiceError::UndoUnavailable {
                reason: "the original folder is missing".to_owned(),
            });
        }
        if from.exists() {
            return Err(ServiceError::UndoUnavailable {
                reason: format!("`{}` already exists in the original folder", payload.name),
            });
        }
        match snapshot_regular_file(&to) {
            Ok(Some(_)) => {}
            _ => {
                return Err(ServiceError::UndoUnavailable {
                    reason: "the filed file is no longer at its destination".to_owned(),
                });
            }
        }
        if let Err(err) = move_no_replace(&to, &from) {
            return Err(ServiceError::Io {
                action: "move back",
                path: to,
                source: err,
            });
        }

        let restored = NewFile {
            folder_id: payload.folder_id,
            path: payload.from.clone(),
            detected_at_ms: payload.detected_at_ms,
            metadata: FileMetadata {
                name: payload.name.clone(),
                ext: payload.ext.clone(),
                kind: payload.kind,
                size_bytes: payload.size_bytes,
                modified_at_ms: payload.modified_at_ms,
                tokens: payload.tokens.clone(),
            },
        };
        match self
            .store
            .complete_move_undo(operation.id, &restored, now_ms())
        {
            Ok(Some(_file_id)) => {
                let created: Vec<PathBuf> =
                    payload.created_dirs.iter().map(PathBuf::from).collect();
                remove_empty_dirs(&created);
                tracing::info!(
                    file = %payload.name,
                    folder = %from.display(),
                    "undo restored file to its folder"
                );
                self.emit_activity_change();
                Ok(())
            }
            outcome => {
                // Put the file back at the destination so a failed undo changes nothing.
                let error = match outcome {
                    Ok(_) => io::Error::other("the journal entry was no longer done"),
                    Err(err) => io::Error::other(err.to_string()),
                };
                if let Err(rollback_err) = move_no_replace(&from, &to) {
                    tracing::error!(
                        operation = operation.id,
                        error = %rollback_err,
                        "could not move the file back to its destination after a failed undo"
                    );
                    return Err(ServiceError::Io {
                        action: "roll back the undo",
                        path: from,
                        source: rollback_err,
                    });
                }
                Err(ServiceError::Io {
                    action: "journal",
                    path: from,
                    source: error,
                })
            }
        }
    }

    /// Restores a trashed file from the recycle bin and returns it to the inbox.
    fn undo_trash_operation(&mut self, operation: &OperationRow) -> Result<(), ServiceError> {
        let payload: TrashPayload = serde_json::from_str(&operation.payload).map_err(|_| {
            ServiceError::UndoUnavailable {
                reason: "its journal entry could not be read".to_owned(),
            }
        })?;
        if !self.folder_is_watched(payload.folder_id)? {
            return Err(ServiceError::UndoUnavailable {
                reason: "its original folder is no longer watched".to_owned(),
            });
        }
        let from = PathBuf::from(&payload.from);
        let Some(parent) = from.parent().map(Path::to_path_buf) else {
            return Err(ServiceError::UndoUnavailable {
                reason: "the original folder is unknown".to_owned(),
            });
        };
        if !parent.is_dir() {
            return Err(ServiceError::UndoUnavailable {
                reason: "the original folder is missing".to_owned(),
            });
        }
        if from.exists() {
            return Err(ServiceError::UndoUnavailable {
                reason: format!("`{}` already exists in the original folder", payload.name),
            });
        }

        match restore_from_trash(&payload.name, &parent) {
            Ok(()) => {}
            Err(TrashOpError::NotFound) => {
                return Err(ServiceError::UndoUnavailable {
                    reason: "the trashed file was not found in the Recycle Bin".to_owned(),
                });
            }
            Err(TrashOpError::RestoreUnsupported) => {
                return Err(ServiceError::UndoUnavailable {
                    reason: "restoring from the Recycle Bin is not supported on this platform"
                        .to_owned(),
                });
            }
            Err(err) => return Err(ServiceError::Trash(err)),
        }
        if !from.is_file() {
            return Err(ServiceError::UndoUnavailable {
                reason: "the Recycle Bin did not restore the file to its original folder"
                    .to_owned(),
            });
        }

        let restored = NewFile {
            folder_id: payload.folder_id,
            path: payload.from.clone(),
            detected_at_ms: payload.detected_at_ms,
            metadata: FileMetadata {
                name: payload.name.clone(),
                ext: payload.ext.clone(),
                kind: payload.kind,
                size_bytes: payload.size_bytes,
                modified_at_ms: payload.modified_at_ms,
                tokens: payload.tokens.clone(),
            },
        };
        match self
            .store
            .complete_move_undo(operation.id, &restored, now_ms())
        {
            Ok(Some(_file_id)) => {
                tracing::info!(
                    file = %payload.name,
                    folder = %parent.display(),
                    "undo restored file from the Trash"
                );
                self.emit_activity_change();
                Ok(())
            }
            outcome => {
                // Put the file back in the recycle bin so a failed undo changes nothing.
                let message = match outcome {
                    Ok(_) => "the journal entry was no longer done".to_owned(),
                    Err(err) => err.to_string(),
                };
                if let Err(trash_err) = move_to_trash(&from) {
                    tracing::error!(
                        operation = operation.id,
                        error = %trash_err,
                        "could not return a restored file to the Trash after a failed undo"
                    );
                }
                Err(ServiceError::Io {
                    action: "journal",
                    path: from,
                    source: io::Error::other(message),
                })
            }
        }
    }

    /// Turns a manual filing into a persistent rule added at the top of the list,
    /// matching the file's extension (or kind, for extensionless files) to the chosen
    /// folder.
    fn learn_rule_from_operation(&mut self, operation_id: i64) -> Result<String, ServiceError> {
        let Some(operation) = self.store.operation_by_id(operation_id)? else {
            return Err(ServiceError::NotManualMove);
        };
        if operation.kind != OPERATION_KIND_MOVE || operation.status != OPERATION_DONE {
            return Err(ServiceError::NotManualMove);
        }
        let payload: MovePayload =
            serde_json::from_str(&operation.payload).map_err(|_| ServiceError::NotManualMove)?;
        if payload.rule_name != MANUAL_RULE_NAME {
            return Err(ServiceError::NotManualMove);
        }
        let destination_dir = Path::new(&payload.to)
            .parent()
            .ok_or_else(|| {
                ServiceError::RulesWrite("the destination folder is unknown".to_owned())
            })?
            .to_path_buf();
        let destination = destination_template(&destination_dir, &self.home);

        let existing_names: HashSet<String> = self
            .store
            .list_rules()?
            .into_iter()
            .map(|rule| rule.name.to_lowercase())
            .collect();
        let base_name = if payload.ext.is_empty() {
            capitalize_kind(payload.kind)
        } else {
            format!("{} files", payload.ext.to_ascii_uppercase())
        };
        let mut rule_name = base_name.clone();
        if existing_names.contains(&rule_name.to_lowercase()) {
            for number in 2..=9999u32 {
                let candidate = format!("{base_name} {number}");
                if !existing_names.contains(&candidate.to_lowercase()) {
                    rule_name = candidate;
                    break;
                }
            }
        }
        let matchers = if payload.ext.is_empty() {
            RuleMatchers {
                kind: vec![payload.kind],
                ..RuleMatchers::default()
            }
        } else {
            RuleMatchers {
                ext: vec![payload.ext.to_ascii_lowercase()],
                ..RuleMatchers::default()
            }
        };
        let draft = validate_rule_draft(
            RuleDraft {
                name: rule_name,
                enabled: true,
                destination: destination.clone(),
                filename: None,
                matchers,
            },
            &self.home,
        )
        .map_err(|err| ServiceError::InvalidRule(err.to_string()))?;
        let rule = self.store.insert_rule(&draft, true, now_ms())?;

        tracing::info!(
            rule = %rule.name,
            destination = %destination,
            "learned a rule from a manual filing"
        );
        self.after_rule_change()?;
        Ok(rule.name)
    }

    // ── History & recovery ──────────────────────────────────────────────────

    fn history_snapshot(&self) -> Vec<HistoryEntry> {
        match self.store.list_operations(HISTORY_LIMIT) {
            Ok(operations) => operations.iter().map(|op| self.history_entry(op)).collect(),
            Err(err) => {
                tracing::warn!(error = %err, "could not list operations for history");
                Vec::new()
            }
        }
    }

    fn history_entry(&self, operation: &OperationRow) -> HistoryEntry {
        let can_undo = operation.status == OPERATION_DONE;
        let unreadable = |label: &str| HistoryEntry {
            id: operation.id,
            kind: operation.kind.clone(),
            status: operation.status.clone(),
            file_name: label.to_owned(),
            from_path: String::new(),
            to_path: None,
            destination_display: None,
            rule_name: None,
            created_at_ms: operation.created_at_ms,
            completed_at_ms: operation.completed_at_ms,
            undone_at_ms: operation.undone_at_ms,
            can_undo: false,
        };

        match operation.kind.as_str() {
            OPERATION_KIND_MOVE => match serde_json::from_str::<MovePayload>(&operation.payload) {
                Ok(payload) => HistoryEntry {
                    id: operation.id,
                    kind: operation.kind.clone(),
                    status: operation.status.clone(),
                    file_name: payload.name,
                    from_path: payload.from,
                    to_path: Some(payload.to.clone()),
                    destination_display: Some(display_path(Path::new(&payload.to), &self.home)),
                    rule_name: if payload.rule_name == MANUAL_RULE_NAME {
                        None
                    } else {
                        Some(payload.rule_name)
                    },
                    created_at_ms: operation.created_at_ms,
                    completed_at_ms: operation.completed_at_ms,
                    undone_at_ms: operation.undone_at_ms,
                    can_undo,
                },
                Err(_) => unreadable("(unreadable move record)"),
            },
            OPERATION_KIND_TRASH => {
                match serde_json::from_str::<TrashPayload>(&operation.payload) {
                    Ok(payload) => HistoryEntry {
                        id: operation.id,
                        kind: operation.kind.clone(),
                        status: operation.status.clone(),
                        file_name: payload.name,
                        from_path: payload.from,
                        to_path: None,
                        destination_display: None,
                        rule_name: None,
                        created_at_ms: operation.created_at_ms,
                        completed_at_ms: operation.completed_at_ms,
                        undone_at_ms: operation.undone_at_ms,
                        can_undo,
                    },
                    Err(_) => unreadable("(unreadable trash record)"),
                }
            }
            _ => unreadable("(unknown action)"),
        }
    }

    /// Startup recovery for moves and trashes interrupted between journaling and
    /// confirmation: finish operations whose file moved, discard ones that never did, and
    /// flag ambiguous ones for inspection.
    fn recover_pending_operations(&mut self) {
        let pending = match self.store.list_pending_operations() {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(error = %err, "could not list pending operations");
                return;
            }
        };
        for operation in pending {
            match operation.kind.as_str() {
                OPERATION_KIND_MOVE => self.recover_move(&operation),
                OPERATION_KIND_TRASH => self.recover_trash(&operation),
                _ => tracing::warn!(
                    operation = operation.id,
                    kind = %operation.kind,
                    "leaving unknown pending operation in place"
                ),
            }
        }
    }

    fn recover_move(&mut self, operation: &OperationRow) {
        let Ok(payload) = serde_json::from_str::<MovePayload>(&operation.payload) else {
            tracing::warn!(
                operation = operation.id,
                "pending move has an unreadable payload; marking it failed"
            );
            let _ = self.store.fail_operation(operation.id, now_ms());
            return;
        };
        let from_exists = Path::new(&payload.from).is_file();
        let to_exists = Path::new(&payload.to).is_file();
        match (from_exists, to_exists) {
            (false, true) => {
                let completed_at_ms = now_ms();
                match self.store.complete_filing_operation(
                    operation.id,
                    payload.file_id,
                    &NewFiledFile {
                        path: &payload.to,
                        original_name: &payload.name,
                        size_bytes: payload.size_bytes,
                        content_hash: payload.content_hash.as_deref(),
                        filed_at_ms: completed_at_ms,
                    },
                    completed_at_ms,
                ) {
                    Ok(true) => tracing::info!(
                        operation = operation.id,
                        to = %payload.to,
                        "recovered an interrupted move that had already completed"
                    ),
                    Ok(false) => {}
                    Err(err) => tracing::warn!(
                        operation = operation.id,
                        error = %err,
                        "could not complete a recovered move"
                    ),
                }
            }
            (true, false) => {
                let created: Vec<PathBuf> =
                    payload.created_dirs.iter().map(PathBuf::from).collect();
                if let Err(err) = self.store.delete_operation(operation.id) {
                    tracing::warn!(
                        operation = operation.id,
                        error = %err,
                        "could not discard an unmoved journal entry"
                    );
                } else {
                    remove_empty_dirs(&created);
                    tracing::info!(
                        operation = operation.id,
                        "discarded a move that never started"
                    );
                }
            }
            (true, true) => {
                tracing::warn!(
                    operation = operation.id,
                    from = %payload.from,
                    to = %payload.to,
                    "both the source and destination exist for a pending move; marking it failed"
                );
                let _ = self.store.fail_operation(operation.id, now_ms());
            }
            (false, false) => {
                tracing::warn!(
                    operation = operation.id,
                    "neither source nor destination exists for a pending move; marking it failed"
                );
                let _ = self.store.fail_operation(operation.id, now_ms());
            }
        }
    }

    fn recover_trash(&mut self, operation: &OperationRow) {
        let Ok(payload) = serde_json::from_str::<TrashPayload>(&operation.payload) else {
            tracing::warn!(
                operation = operation.id,
                "pending trash has an unreadable payload; marking it failed"
            );
            let _ = self.store.fail_operation(operation.id, now_ms());
            return;
        };
        if Path::new(&payload.from).is_file() {
            // The file is still in its folder, so the trash call never completed.
            if let Err(err) = self.store.delete_operation(operation.id) {
                tracing::warn!(
                    operation = operation.id,
                    error = %err,
                    "could not discard an unstarted trash entry"
                );
            } else {
                tracing::info!(
                    operation = operation.id,
                    "discarded a trash action that never ran"
                );
            }
        } else {
            match self
                .store
                .complete_move_operation(operation.id, Some(payload.file_id), now_ms())
            {
                Ok(true) => tracing::info!(
                    operation = operation.id,
                    file = %payload.name,
                    "recovered a trash operation that had already completed"
                ),
                Ok(false) => {}
                Err(err) => tracing::warn!(
                    operation = operation.id,
                    error = %err,
                    "could not complete a recovered trash operation"
                ),
            }
        }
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
        if matches!(event.kind, notify::EventKind::Access(_)) {
            return;
        }
        let now = Instant::now();
        if self.paused {
            return;
        }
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

    // ── Timers & due checks ─────────────────────────────────────────────────

    fn process_timers(&mut self, now: Instant) {
        self.process_due_checks(now);
    }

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

    fn push_change(&mut self, inbox: bool, folders: bool, rules: bool, history: bool) {
        let (inbox_items, inbox_count) = if inbox {
            match self.inbox_snapshot() {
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

        let rules_state = if rules {
            Some(match self.rules_state() {
                Ok(state) => state,
                Err(err) => {
                    tracing::error!(error = %err, "could not list rules for notification");
                    RulesState {
                        rules: Vec::new(),
                        error: Some(err.to_string()),
                    }
                }
            })
        } else {
            None
        };
        let history_items = if history {
            Some(self.history_snapshot())
        } else {
            None
        };

        (self.on_change)(Change {
            inbox: inbox_items,
            folders: folder_items,
            rules: rules_state,
            history: history_items,
            inbox_count,
            folder_count: self.roots.len(),
        });
    }

    fn emit_all_change(&mut self) {
        self.push_change(true, true, true, true);
    }

    fn emit_inbox_change(&mut self) {
        self.push_change(true, false, false, false);
    }

    /// A file was filed, trashed, or restored: the inbox and the history both changed.
    fn emit_activity_change(&mut self) {
        self.push_change(true, false, false, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_template_contracts_the_home_directory() {
        let home = Path::new("/home/me");
        assert_eq!(
            destination_template(Path::new("/home/me/Documents/Notes"), home),
            "{{home}}/Documents/Notes"
        );
        assert_eq!(destination_template(home, home), "{{home}}");
        assert_eq!(
            destination_template(Path::new("/mnt/other"), home),
            "/mnt/other"
        );
    }

    #[test]
    fn auto_rule_names_use_folder_then_conditions_and_suffix_duplicates() {
        let mut draft = RuleDraft {
            name: String::new(),
            enabled: true,
            destination: "{{home}}/Documents/Notes".to_owned(),
            filename: None,
            matchers: RuleMatchers {
                ext: vec!["txt".to_owned()],
                ..RuleMatchers::default()
            },
        };
        let existing = HashSet::new();
        assert_eq!(auto_rule_name(&draft, &existing), "Notes");

        draft.destination = "{{home}}/{{year}}".to_owned();
        assert_eq!(auto_rule_name(&draft, &existing), "TXT files");

        let existing: HashSet<String> = ["txt files".to_owned()].into_iter().collect();
        assert_eq!(auto_rule_name(&draft, &existing), "TXT files 2");

        draft.matchers.ext.clear();
        draft.matchers.kind = vec![FileKind::Image];
        assert_eq!(auto_rule_name(&draft, &existing), "Image files");
    }

    #[test]
    fn kind_labels_for_extensionless_rules_are_capitalized() {
        assert_eq!(capitalize_kind(FileKind::Image), "Image files");
        assert_eq!(capitalize_kind(FileKind::Other), "Other files");
    }
}
