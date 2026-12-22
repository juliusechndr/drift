use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use drift_core::{DuplicateLocation, DuplicateView, FileKind, InboxItem};
use drift_service::{Change, Library, ServiceConfig, ServiceError};
use drift_store::{FileMetadata, NewFile, OPERATION_DONE, OPERATION_KIND_MOVE, Store};
use serde_json::json;
use tempfile::TempDir;

const SETTLE: Duration = Duration::from_millis(400);
const REMOVE_GRACE: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(10);

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    watch: PathBuf,
    db: PathBuf,
    rules: PathBuf,
    config: ServiceConfig,
    events: Arc<Mutex<Vec<Change>>>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // The engine canonicalizes watched roots (`dunce` on Windows, `/private/var` for
        // macOS temp dirs), and stores file rows under that resolved path. Resolve the
        // fixture root once so test-built paths and engine rows name the same files on
        // every OS (for example Windows runner short paths `RUNNER~1`).
        let root = dunce::canonicalize(dir.path()).unwrap();
        let watch = root.join("watch");
        fs::create_dir_all(&watch).unwrap();
        let config_dir = root.join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let db = root.join("state").join("drift.db");
        Self {
            _dir: dir,
            root,
            watch,
            db,
            rules: config_dir.join("rules.toml"),
            config: ServiceConfig {
                settle: SETTLE,
                remove_grace: REMOVE_GRACE,
                probe_retries: 5,
            },
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn watch_path(&self, name: &str) -> PathBuf {
        self.watch.join(name)
    }

    /// Writes `rules.toml`; the engine's file watcher picks it up.
    fn write_rules(&self, source: &str) {
        fs::write(&self.rules, source).unwrap();
    }

    fn spawn(&self, paused: bool) -> Library {
        let store = Store::open(&self.db).unwrap();
        let events = Arc::clone(&self.events);
        Library::spawn(
            store,
            self.config.clone(),
            &self.rules,
            paused,
            move |change| {
                events.lock().unwrap().push(change);
            },
        )
        .unwrap()
    }

    /// Long enough for the gate and the remove grace to have fired on anything queued.
    fn idle(&self) {
        thread::sleep(SETTLE + REMOVE_GRACE + Duration::from_millis(250));
    }
}

/// Absolute path in forward-slash form, safe inside a TOML basic string on every platform.
fn toml_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A minimal one-rule file matching `ext` under the given rule name and destination.
fn single_rule_toml(name: &str, priority: i32, ext: &str, destination: &Path) -> String {
    format!(
        "[[rules]]\nname = \"{name}\"\npriority = {priority}\nmatch = {{ ext = [\"{ext}\"] }}\ndestination = \"{}\"\n",
        toml_path(destination)
    )
}

fn inbox_names(library: &Library) -> Vec<String> {
    let mut names: Vec<String> = library
        .inbox()
        .unwrap()
        .into_iter()
        .map(|item| item.name)
        .collect();
    names.sort();
    names
}

fn wait_until<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = probe() {
            return value;
        }
        if start.elapsed() > TIMEOUT {
            panic!("timed out waiting for {what}");
        }
        thread::sleep(Duration::from_millis(30));
    }
}

fn wait_for_file(library: &Library, name: &str) -> InboxItem {
    wait_until(&format!("inbox file {name}"), || {
        library
            .inbox()
            .unwrap()
            .into_iter()
            .find(|item| item.name == name)
    })
}

fn wait_for_absence(library: &Library, name: &str) {
    wait_until(&format!("{name} to leave the inbox"), || {
        if library
            .inbox()
            .unwrap()
            .iter()
            .all(|item| item.name != name)
        {
            Some(())
        } else {
            None
        }
    })
}

#[test]
fn adds_a_file_only_after_it_finishes_writing() {
    let fixture = Fixture::new();
    // Exists before the folder is watched: must stay out of the inbox as baseline.
    fs::write(fixture.watch_path("already-here.txt"), b"old").unwrap();

    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();
    fixture.idle();
    assert!(library.inbox().unwrap().is_empty());

    // Write in chunks with pauses shorter than the settle window, checking the inbox
    // between writes: the file must not surface while it is still growing.
    let path = fixture.watch_path("notes.txt");
    let mut file = fs::File::create(&path).unwrap();
    let mut total = 0u64;
    for index in 0..12 {
        let chunk = format!("line {index:02} of the file\n");
        file.write_all(chunk.as_bytes()).unwrap();
        file.flush().unwrap();
        total += chunk.len() as u64;
        thread::sleep(Duration::from_millis(55));
        assert!(
            library.inbox().unwrap().is_empty(),
            "file surfaced while it was still being written"
        );
    }
    drop(file);

    let item = wait_for_file(&library, "notes.txt");
    assert_eq!(item.size_bytes, total);
    assert_eq!(item.kind, FileKind::Document);
    assert_eq!(item.ext, "txt");
    assert_eq!(item.folder_name, "watch");
    assert!(item.path.ends_with("notes.txt"));
    assert!(item.detected_at_ms > 0);
    assert!(item.modified_at_ms > 0);

    let events = fixture.events.lock().unwrap();
    assert!(
        events.iter().any(|change| change
            .inbox
            .as_ref()
            .is_some_and(|items| items.iter().any(|i| i.name == "notes.txt"))),
        "callback should publish an inbox snapshot containing the new file"
    );
    assert!(
        events.iter().any(|change| change
            .folders
            .as_ref()
            .is_some_and(|folders| folders.iter().any(|f| f.name == "watch"))),
        "callback should publish the watched folder list"
    );
}

#[test]
fn pending_files_survive_restart_and_offline_changes_reconcile() {
    let fixture = Fixture::new();
    fs::write(fixture.watch_path("baseline.txt"), b"original baseline").unwrap();

    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();

    fs::write(fixture.watch_path("kept.txt"), b"survives restart").unwrap();
    let kept = wait_for_file(&library, "kept.txt");

    fs::write(fixture.watch_path("gone.txt"), b"deleted while closed").unwrap();
    wait_for_file(&library, "gone.txt");
    drop(library);

    // While Drift is closed: remove one pending file, add a new one, edit the baseline.
    fs::remove_file(fixture.watch_path("gone.txt")).unwrap();
    fs::write(
        fixture.watch_path("offline.txt"),
        b"arrived while Drift was closed",
    )
    .unwrap();
    let mut baseline = fs::OpenOptions::new()
        .append(true)
        .open(fixture.watch_path("baseline.txt"))
        .unwrap();
    baseline.write_all(b" plus edits").unwrap();
    drop(baseline);

    let library = fixture.spawn(false);
    // The offline arrival is freshly written, so it may take one settle window.
    let offline = wait_for_file(&library, "offline.txt");
    assert_eq!(offline.kind, FileKind::Document);
    assert_eq!(
        offline.size_bytes,
        b"arrived while Drift was closed".len() as u64
    );
    fixture.idle();

    let inbox = library.inbox().unwrap();
    let mut names: Vec<&str> = inbox.iter().map(|item| item.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["kept.txt", "offline.txt"]);

    let kept_after = inbox.iter().find(|item| item.name == "kept.txt").unwrap();
    assert_eq!(kept_after.id, kept.id, "pending rows keep their identity");
    assert_eq!(kept_after.detected_at_ms, kept.detected_at_ms);
    assert_eq!(library.folders().unwrap().len(), 1);
}

#[test]
fn partial_downloads_wait_for_the_real_name_and_pause_defers_work() {
    let fixture = Fixture::new();
    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();

    let partial = fixture.watch_path("movie.mp4.crdownload");
    fs::write(&partial, b"not finished yet").unwrap();
    fixture.idle();
    assert!(
        library.inbox().unwrap().is_empty(),
        "partial downloads must stay out of the inbox"
    );

    fs::rename(&partial, fixture.watch_path("movie.mp4")).unwrap();
    let movie = wait_for_file(&library, "movie.mp4");
    assert_eq!(movie.kind, FileKind::Video);
    assert_eq!(movie.ext, "mp4");

    library.set_paused(true).unwrap();
    fs::write(fixture.watch_path("later.txt"), b"written while paused").unwrap();
    fixture.idle();
    assert!(
        !inbox_names(&library).iter().any(|name| name == "later.txt"),
        "a paused watcher must not analyze new files"
    );

    library.set_paused(false).unwrap();
    let later = wait_for_file(&library, "later.txt");
    assert_eq!(later.size_bytes, 20);

    // Deleting a pending file while running drops it from the inbox after the grace period.
    fs::remove_file(fixture.watch_path("movie.mp4")).unwrap();
    wait_for_absence(&library, "movie.mp4");
    assert!(inbox_names(&library).contains(&"later.txt".to_owned()));
}

#[test]
fn adding_a_folder_baselines_existing_files_and_removal_clears_the_inbox() {
    let fixture = Fixture::new();
    fs::write(fixture.watch_path("old.txt"), b"old").unwrap();
    fs::write(fixture.watch_path(".hidden"), b"hidden").unwrap();
    fs::write(fixture.watch_path("downloading.zip.part"), b"partial").unwrap();

    let library = fixture.spawn(false);
    let folder = library.add_folder(&fixture.watch).unwrap();
    assert_eq!(folder.name, "watch");
    assert!(!folder.missing);
    assert_eq!(
        folder.path,
        dunce::canonicalize(&fixture.watch)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );

    let duplicate = library.add_folder(fixture.watch.join("."));
    assert!(matches!(
        duplicate,
        Err(ServiceError::AlreadyWatched { .. })
    ));
    let missing = library.add_folder(fixture.root().join("does-not-exist"));
    assert!(matches!(missing, Err(ServiceError::NotADirectory { .. })));

    fixture.idle();
    assert!(
        library.inbox().unwrap().is_empty(),
        "existing and ignored files never enter the inbox"
    );

    fs::write(fixture.watch_path("fresh.txt"), b"fresh arrival").unwrap();
    wait_for_file(&library, "fresh.txt");
    let folders = library.folders().unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].id, folder.id);

    library.remove_folder(folder.id).unwrap();
    assert!(library.inbox().unwrap().is_empty());
    assert!(library.folders().unwrap().is_empty());
    assert!(matches!(
        library.remove_folder(folder.id),
        Err(ServiceError::FolderNotFound { .. })
    ));

    // Re-adding starts a new baseline: everything present now is treated as old.
    let again = library.add_folder(&fixture.watch).unwrap();
    assert_ne!(again.id, folder.id);
    fixture.idle();
    assert!(library.inbox().unwrap().is_empty());
}

#[test]
fn starting_paused_keeps_existing_inbox_items_and_defers_new_files() {
    let fixture = Fixture::new();
    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();
    fs::write(fixture.watch_path("before.txt"), b"before pause").unwrap();
    wait_for_file(&library, "before.txt");
    drop(library);

    let library = fixture.spawn(true);
    fs::write(
        fixture.watch_path("during.txt"),
        b"arrived during paused start",
    )
    .unwrap();
    fixture.idle();
    assert_eq!(inbox_names(&library), ["before.txt"]);

    library.set_paused(false).unwrap();
    wait_for_file(&library, "during.txt");
    library.set_paused(true).unwrap();
    assert_eq!(inbox_names(&library), ["before.txt", "during.txt"]);
}

fn wait_for_duplicate(library: &Library, name: &str) -> DuplicateView {
    wait_until(&format!("duplicate detection for {name}"), || {
        library
            .inbox()
            .unwrap()
            .into_iter()
            .find(|item| item.name == name)
            .and_then(|item| item.duplicate)
    })
}

/// Name of the rule currently suggesting a destination for `name`, if any.
fn suggestion_rule(library: &Library, name: &str) -> Option<String> {
    library
        .inbox()
        .unwrap()
        .into_iter()
        .find(|item| item.name == name)
        .and_then(|item| item.suggestion)
        .map(|suggestion| suggestion.rule_name)
}

#[test]
fn rules_drive_suggestions_and_approval_moves_with_undo() {
    let fixture = Fixture::new();
    let dest_root = fixture.root().join("Filed");
    let invoices_dir = dest_root.join("Invoices");
    let fallback_dir = dest_root.join("Other");
    fixture.write_rules(&format!(
        r#"
[[rules]]
name = "Invoices"
priority = 100
match = {{ ext = ["pdf"], name_regex = "(?i)invoice|receipt" }}
destination = "{invoices}"
filename = "{{{{stem}}}} - {{{{rule}}}}.{{{{ext}}}}"

[[rules]]
name = "Fallback PDF"
priority = 10
match = {{ ext = ["pdf"] }}
destination = "{fallback}"
"#,
        invoices = toml_path(&invoices_dir),
        fallback = toml_path(&fallback_dir),
    ));

    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();

    // No rule matches text files: the item stays in the inbox with no suggestion.
    fs::write(fixture.watch_path("notes.txt"), b"plain notes").unwrap();
    let notes = wait_for_file(&library, "notes.txt");
    assert!(notes.suggestion.is_none());
    assert_eq!(library.file_path(notes.id).unwrap(), notes.path);
    let error = library.approve_file(notes.id).unwrap_err();
    assert!(
        matches!(error, ServiceError::NoMatchingRule { .. }),
        "unexpected error: {error}"
    );
    assert!(
        library
            .inbox()
            .unwrap()
            .iter()
            .any(|item| item.name == "notes.txt")
    );

    // A receipt PDF gets the highest-priority rule's suggestion, including its filename template.
    fs::write(
        fixture.watch_path("ACME Receipt 2026.pdf"),
        b"receipt bytes",
    )
    .unwrap();
    let receipt = wait_for_file(&library, "ACME Receipt 2026.pdf");
    let suggestion = receipt
        .suggestion
        .clone()
        .expect("invoice rule should match");
    assert_eq!(suggestion.rule_name, "Invoices");
    assert_eq!(suggestion.priority, 100);
    assert_eq!(PathBuf::from(&suggestion.destination_dir), invoices_dir);
    assert_eq!(
        suggestion.suggested_name,
        "ACME Receipt 2026 - Invoices.pdf"
    );
    assert!(suggestion.renamed);
    assert!(!suggestion.destination_display.is_empty());

    let filed = library.approve_file(receipt.id).unwrap();
    assert_eq!(filed.original_name, "ACME Receipt 2026.pdf");
    assert_eq!(filed.target_name, "ACME Receipt 2026 - Invoices.pdf");
    assert_eq!(filed.rule_name, "Invoices");
    assert_eq!(PathBuf::from(&filed.destination_dir), invoices_dir);
    let target = PathBuf::from(&filed.target_path);
    assert_eq!(
        target,
        invoices_dir.join("ACME Receipt 2026 - Invoices.pdf")
    );
    assert_eq!(fs::read(&target).unwrap(), b"receipt bytes");
    assert!(!fixture.watch_path("ACME Receipt 2026.pdf").exists());
    assert!(!inbox_names(&library).contains(&"ACME Receipt 2026.pdf".to_owned()));
    assert!(matches!(
        library.file_path(receipt.id),
        Err(ServiceError::FileNotInInbox)
    ));
    assert!(matches!(
        library.approve_file(receipt.id),
        Err(ServiceError::FileNotInInbox)
    ));

    // Undo moves the file back, restores the inbox item, and removes the folders it created.
    library.undo_operation(filed.operation_id).unwrap();
    assert!(fixture.watch_path("ACME Receipt 2026.pdf").exists());
    assert!(!target.exists());
    assert!(
        !invoices_dir.exists(),
        "created destination folders are cleaned up on undo"
    );
    let restored = wait_for_file(&library, "ACME Receipt 2026.pdf");
    assert_eq!(restored.detected_at_ms, receipt.detected_at_ms);
    assert_eq!(
        restored.suggestion.as_ref().map(|s| s.rule_name.as_str()),
        Some("Invoices")
    );
    assert!(matches!(
        library.undo_operation(filed.operation_id),
        Err(ServiceError::UndoUnavailable { .. })
    ));

    // Collision: an existing file with the planned name forces a "(1)" suffix.
    fs::create_dir_all(&fallback_dir).unwrap();
    fs::write(fallback_dir.join("Other.pdf"), b"existing file").unwrap();
    fs::write(fixture.watch_path("Other.pdf"), b"other bytes").unwrap();
    let other = wait_for_file(&library, "Other.pdf");
    let other_suggestion = other
        .suggestion
        .clone()
        .expect("fallback rule should match");
    assert_eq!(other_suggestion.rule_name, "Fallback PDF");
    assert_eq!(other_suggestion.priority, 10);
    assert_eq!(
        PathBuf::from(&other_suggestion.destination_dir),
        fallback_dir
    );
    assert_eq!(other_suggestion.suggested_name, "Other (1).pdf");
    assert!(other_suggestion.renamed);

    let filed_other = library.approve_file(other.id).unwrap();
    assert_eq!(filed_other.target_name, "Other (1).pdf");
    assert_eq!(
        PathBuf::from(&filed_other.target_path),
        fallback_dir.join("Other (1).pdf")
    );
    assert_eq!(
        fs::read(fallback_dir.join("Other (1).pdf")).unwrap(),
        b"other bytes"
    );
    assert_eq!(
        fs::read(fallback_dir.join("Other.pdf")).unwrap(),
        b"existing file"
    );
    library.undo_operation(filed_other.operation_id).unwrap();
    assert!(!fallback_dir.join("Other (1).pdf").exists());
    assert_eq!(
        fs::read(fallback_dir.join("Other.pdf")).unwrap(),
        b"existing file"
    );
    assert!(fixture.watch_path("Other.pdf").exists());
    let _restored_other = wait_for_file(&library, "Other.pdf");

    // Ignore removes the item from the inbox but leaves the file on disk.
    library.ignore_file(notes.id).unwrap();
    assert!(!inbox_names(&library).contains(&"notes.txt".to_owned()));
    assert!(fixture.watch_path("notes.txt").exists());
    assert!(matches!(
        library.ignore_file(notes.id),
        Err(ServiceError::FileNotInInbox)
    ));
    assert!(matches!(
        library.approve_file(999_999),
        Err(ServiceError::FileNotInInbox)
    ));
}

#[test]
fn rules_hot_reload_to_new_rule_keeps_last_good_on_error_and_recovers() {
    let fixture = Fixture::new();
    let dest_a = fixture.root().join("A");
    let dest_b = fixture.root().join("B");
    let dest_c = fixture.root().join("C");
    fixture.write_rules(&single_rule_toml("Alpha", 10, "txt", &dest_a));

    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();
    fs::write(fixture.watch_path("sample.txt"), b"hello").unwrap();
    let item = wait_for_file(&library, "sample.txt");
    assert_eq!(
        item.suggestion.as_ref().map(|s| s.rule_name.as_str()),
        Some("Alpha")
    );
    let state = library.rules().unwrap();
    assert_eq!(state.rules.len(), 1);
    assert_eq!(state.rules[0].name, "Alpha");
    assert_eq!(state.rules[0].description, "extension: txt");
    assert!(state.error.is_none());
    assert!(state.path.ends_with("rules.toml"));

    // Valid edit: picked up without calling reload, and the pending suggestion updates.
    fixture.write_rules(&single_rule_toml("Beta", 20, "txt", &dest_b));
    wait_until("Beta to load via hot reload", || {
        let state = library.rules().unwrap();
        (state.error.is_none()
            && state.rules.first().map(|rule| rule.name.as_str()) == Some("Beta"))
        .then_some(())
    });
    wait_until("sample.txt suggestion to become Beta", || {
        suggestion_rule(&library, "sample.txt")
            .filter(|name| name == "Beta")
            .map(|_| ())
    });
    assert_eq!(
        PathBuf::from(
            library.inbox().unwrap()[0]
                .suggestion
                .as_ref()
                .unwrap()
                .destination_dir
                .clone()
        ),
        dest_b
    );

    // Broken edit: error shown, previous rules stay active, item still suggests Beta.
    fixture.write_rules(
        "[[rules]]\nname = \"Broken\"\nmatch = { name_regex = \"(\" }\ndestination = \"/tmp/x\"\n",
    );
    wait_until("rules error to appear", || {
        library
            .rules()
            .unwrap()
            .error
            .filter(|err| err.contains("invalid name_regex"))
            .map(|_| ())
    });
    let state = library.rules().unwrap();
    assert_eq!(state.rules.len(), 1);
    assert_eq!(state.rules[0].name, "Beta");
    let item = wait_for_file(&library, "sample.txt");
    assert_eq!(
        item.suggestion.as_ref().map(|s| s.rule_name.as_str()),
        Some("Beta")
    );
    assert_eq!(
        PathBuf::from(item.suggestion.unwrap().destination_dir),
        dest_b
    );

    // Manual reload reports the same error and still keeps Beta.
    library.reload_rules().unwrap();
    let state = library.rules().unwrap();
    assert!(state.error.is_some());
    assert_eq!(state.rules[0].name, "Beta");

    // Fixing the file clears the error and updates the suggestion.
    fixture.write_rules(&single_rule_toml("Gamma", 30, "txt", &dest_c));
    wait_until("Gamma to load", || {
        let state = library.rules().unwrap();
        (state.error.is_none()
            && state.rules.first().map(|rule| rule.name.as_str()) == Some("Gamma"))
        .then_some(())
    });
    wait_until("sample.txt suggestion to become Gamma", || {
        suggestion_rule(&library, "sample.txt")
            .filter(|name| name == "Gamma")
            .map(|_| ())
    });
    assert_eq!(
        PathBuf::from(
            library.inbox().unwrap()[0]
                .suggestion
                .as_ref()
                .unwrap()
                .destination_dir
                .clone()
        ),
        dest_c
    );
}

#[test]
fn broken_rules_at_startup_leave_no_rules_active_and_report_the_error() {
    let fixture = Fixture::new();
    fixture.write_rules(
        "[[rules]]\nname = \"Broken\"\nmatch = { ext = [] }\ndestination = \"/tmp/x\"\n",
    );
    let library = fixture.spawn(false);
    let state = library.rules().unwrap();
    assert!(state.rules.is_empty());
    assert!(
        state
            .error
            .as_deref()
            .is_some_and(|err| err.contains("ext must list at least one extension")),
        "unexpected rules state: {state:?}"
    );

    library.add_folder(&fixture.watch).unwrap();
    fs::write(fixture.watch_path("sample.txt"), b"hello").unwrap();
    let item = wait_for_file(&library, "sample.txt");
    assert!(item.suggestion.is_none());
    assert!(matches!(
        library.approve_file(item.id),
        Err(ServiceError::NoMatchingRule { .. })
    ));
    assert!(fixture.watch_path("sample.txt").exists());

    // Removing the broken file is a valid "no rules" state and clears the error.
    fs::remove_file(&fixture.rules).unwrap();
    wait_until("error to clear after removing rules.toml", || {
        let state = library.rules().unwrap();
        (state.error.is_none() && state.rules.is_empty()).then_some(())
    });
    assert_eq!(suggestion_rule(&library, "sample.txt"), None);
}

#[test]
fn startup_recovery_finishes_completed_moves_and_discards_unstarted_ones() {
    let fixture = Fixture::new();
    // Create the watched folder row through the real API, then stop the engine.
    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();
    drop(library);

    let moved_target_dir = fixture.root().join("Filed");
    fs::create_dir_all(&moved_target_dir).unwrap();
    let moved_target = moved_target_dir.join("moved.pdf");
    fs::write(&moved_target, b"moved bytes").unwrap();
    let moved_source = fixture.watch_path("moved.pdf"); // absent, as after a finished move

    let unmoved_source = fixture.watch_path("unmoved.pdf");
    fs::write(&unmoved_source, b"unmoved").unwrap();
    let never_created_dest = fixture.root().join("EmptyDest");
    fs::create_dir_all(&never_created_dest).unwrap();

    let mut store = Store::open(&fixture.db).unwrap();
    let folder = store.list_watched_folders().unwrap().remove(0);
    let moved_file_id = store
        .insert_pending_file(&NewFile {
            folder_id: folder.id,
            path: moved_source.to_string_lossy().into_owned(),
            detected_at_ms: 100,
            metadata: FileMetadata {
                name: "moved.pdf".into(),
                ext: "pdf".into(),
                kind: FileKind::Document,
                size_bytes: 11,
                modified_at_ms: 90,
                tokens: vec!["moved".into()],
            },
        })
        .unwrap();
    let unmoved_file_id = store
        .insert_pending_file(&NewFile {
            folder_id: folder.id,
            path: unmoved_source.to_string_lossy().into_owned(),
            detected_at_ms: 200,
            metadata: FileMetadata {
                name: "unmoved.pdf".into(),
                ext: "pdf".into(),
                kind: FileKind::Document,
                size_bytes: 7,
                modified_at_ms: 190,
                tokens: vec!["unmoved".into()],
            },
        })
        .unwrap();

    let op1 = store
        .insert_pending_operation(
            OPERATION_KIND_MOVE,
            &json!({
                "fileId": moved_file_id,
                "folderId": folder.id,
                "from": moved_source.to_string_lossy(),
                "to": moved_target.to_string_lossy(),
                "createdDirs": [moved_target_dir.to_string_lossy()],
                "ruleName": "Moves",
                "name": "moved.pdf",
                "ext": "pdf",
                "kind": "document",
                "sizeBytes": 11,
                "modifiedAtMs": 90,
                "tokens": ["moved"],
                "detectedAtMs": 100
            })
            .to_string(),
            150,
        )
        .unwrap();
    let op2 = store
        .insert_pending_operation(
            OPERATION_KIND_MOVE,
            &json!({
                "fileId": unmoved_file_id,
                "folderId": folder.id,
                "from": unmoved_source.to_string_lossy(),
                "to": never_created_dest.join("unmoved.pdf").to_string_lossy(),
                "createdDirs": [never_created_dest.to_string_lossy()],
                "ruleName": "Moves",
                "name": "unmoved.pdf",
                "ext": "pdf",
                "kind": "document",
                "sizeBytes": 7,
                "modifiedAtMs": 190,
                "tokens": ["unmoved"],
                "detectedAtMs": 200
            })
            .to_string(),
            250,
        )
        .unwrap();
    drop(store);

    let library = fixture.spawn(false);
    fixture.idle();
    assert_eq!(inbox_names(&library), ["unmoved.pdf"]);
    assert!(
        moved_target.exists(),
        "a recovered completed move stays at its destination"
    );
    assert!(!moved_source.exists());
    assert!(
        !never_created_dest.exists(),
        "empty folders from a move that never ran are cleaned up"
    );

    drop(library);
    let store = Store::open(&fixture.db).unwrap();
    let first = store.operation_by_id(op1).unwrap().unwrap();
    assert_eq!(first.status, OPERATION_DONE);
    assert!(first.completed_at_ms.is_some());
    assert!(store.operation_by_id(op2).unwrap().is_none());
    assert!(store.file_by_id(moved_file_id).unwrap().is_none());
    assert!(store.file_by_id(unmoved_file_id).unwrap().is_some());
}

#[test]
fn duplicate_detection_is_lazy_and_matches_watched_baselines_and_pending_copies() {
    let fixture = Fixture::new();
    let payload = b"the same bytes for every copy";
    fs::write(fixture.watch_path("original.txt"), payload).unwrap();

    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();
    let reader = Store::open(&fixture.db).unwrap();
    let original_path = fixture.watch_path("original.txt");
    // Adding a folder records metadata only; nothing is hashed until needed.
    assert!(
        reader
            .file_by_path(&original_path.to_string_lossy())
            .unwrap()
            .unwrap()
            .content_hash
            .is_none()
    );

    fs::write(fixture.watch_path("copy-one.txt"), payload).unwrap();
    wait_for_file(&library, "copy-one.txt");
    let duplicate = wait_for_duplicate(&library, "copy-one.txt");
    assert_eq!(duplicate.of_name, "original.txt");
    assert_eq!(duplicate.location, DuplicateLocation::Watched);
    assert_eq!(duplicate.of_path, original_path.to_string_lossy());

    let original_hash = reader
        .file_by_path(&original_path.to_string_lossy())
        .unwrap()
        .unwrap()
        .content_hash
        .expect("baseline hash cached after detection");
    let copy_hash = reader
        .file_by_path(&fixture.watch_path("copy-one.txt").to_string_lossy())
        .unwrap()
        .unwrap()
        .content_hash
        .expect("pending hash cached after detection");
    assert_eq!(original_hash, copy_hash);
    assert_eq!(original_hash.len(), 64);

    // Same length, different bytes: never flagged, even once its hash is cached.
    let mut different = payload.to_vec();
    *different.last_mut().unwrap() = b'!';
    fs::write(fixture.watch_path("different.txt"), &different).unwrap();
    wait_for_file(&library, "different.txt");
    let different_path = fixture.watch_path("different.txt");
    wait_until("hash of different.txt to be cached", || {
        reader
            .file_by_path(&different_path.to_string_lossy())
            .unwrap()
            .unwrap()
            .content_hash
            .is_some()
            .then_some(())
    });
    thread::sleep(Duration::from_millis(200));
    let current = library
        .inbox()
        .unwrap()
        .into_iter()
        .find(|item| item.name == "different.txt")
        .unwrap();
    assert_eq!(
        current.duplicate, None,
        "same-size different bytes must not be flagged"
    );

    // A second identical pending file points at the baseline original as well.
    fs::write(fixture.watch_path("copy-two.txt"), payload).unwrap();
    wait_for_file(&library, "copy-two.txt");
    let duplicate = wait_for_duplicate(&library, "copy-two.txt");
    assert_eq!(duplicate.of_name, "original.txt");
    assert_eq!(duplicate.location, DuplicateLocation::Watched);
    let copy_one = library
        .inbox()
        .unwrap()
        .into_iter()
        .find(|item| item.name == "copy-one.txt")
        .unwrap();
    assert_eq!(
        copy_one.duplicate.as_ref().map(|dup| dup.of_name.as_str()),
        Some("original.txt")
    );
}

#[test]
fn duplicate_detection_lazily_hashes_previously_filed_copies() {
    let fixture = Fixture::new();
    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();

    let payload = b"filed copy bytes";
    fs::write(fixture.watch_path("report.txt"), payload).unwrap();
    let report = wait_for_file(&library, "report.txt");
    // No same-size peers exist while it is pending, so nothing was hashed yet.
    let filed_dir = fixture.root().join("Filed");
    fs::create_dir_all(&filed_dir).unwrap();
    let filed = library.file_to_folder(report.id, &filed_dir).unwrap();
    let reader = Store::open(&fixture.db).unwrap();
    let filed_row = reader
        .filed_file_by_operation(filed.operation_id)
        .unwrap()
        .unwrap();
    assert!(
        filed_row.content_hash.is_none(),
        "filing should not force hashing"
    );

    // A later arrival with the same bytes triggers hashing of both copies.
    fs::write(fixture.watch_path("report-again.txt"), payload).unwrap();
    wait_for_file(&library, "report-again.txt");
    let duplicate = wait_for_duplicate(&library, "report-again.txt");
    assert_eq!(duplicate.of_name, "report.txt");
    assert_eq!(duplicate.location, DuplicateLocation::Filed);
    assert_eq!(
        duplicate.of_path,
        filed_dir.join("report.txt").to_string_lossy()
    );
    let filed_row = reader
        .filed_file_by_operation(filed.operation_id)
        .unwrap()
        .unwrap();
    assert!(
        filed_row.content_hash.is_some(),
        "filed copy hash cached lazily"
    );
    let pending_hash = reader
        .file_by_path(&fixture.watch_path("report-again.txt").to_string_lossy())
        .unwrap()
        .unwrap()
        .content_hash
        .unwrap();
    assert_eq!(
        filed_row.content_hash.as_deref(),
        Some(pending_hash.as_str())
    );
}

#[test]
fn manual_filing_and_always_do_this_learn_a_winning_rule() {
    let fixture = Fixture::new();
    let dest_dir = fixture.root().join("Notes");
    fs::create_dir_all(&dest_dir).unwrap();
    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();

    fs::write(fixture.watch_path("notes.txt"), b"first note").unwrap();
    let notes = wait_for_file(&library, "notes.txt");
    assert!(notes.suggestion.is_none());
    assert!(matches!(
        library.file_to_folder(notes.id, fixture.root().join("missing")),
        Err(ServiceError::NotADirectory { .. })
    ));

    let filed = library.file_to_folder(notes.id, &dest_dir).unwrap();
    assert_eq!(filed.rule_name, "Manual");
    assert_eq!(filed.original_name, "notes.txt");
    assert_eq!(filed.target_name, "notes.txt");
    assert_eq!(fs::read(dest_dir.join("notes.txt")).unwrap(), b"first note");
    assert!(!fixture.watch_path("notes.txt").exists());
    assert!(library.inbox().unwrap().is_empty());

    let history = library.history().unwrap();
    assert_eq!(history.len(), 1);
    let entry = &history[0];
    assert_eq!(entry.id, filed.operation_id);
    assert_eq!(entry.kind, "move");
    assert_eq!(entry.status, "done");
    assert_eq!(entry.file_name, "notes.txt");
    assert_eq!(entry.rule_name, None, "manual moves have no rule");
    assert!(entry.can_undo);
    assert_eq!(entry.to_path.as_deref(), Some(filed.target_path.as_str()));
    assert!(
        entry
            .destination_display
            .as_deref()
            .is_some_and(|display| display.ends_with("Notes\\notes.txt")
                || display.ends_with("Notes/notes.txt")),
        "unexpected display: {:?}",
        entry.destination_display
    );

    // "Always do this": append a rule matching .txt files to the chosen folder.
    let rule_name = library
        .learn_rule_from_operation(filed.operation_id)
        .unwrap();
    assert_eq!(rule_name, "TXT files");
    let state = library.rules().unwrap();
    assert!(state.error.is_none());
    assert_eq!(state.rules.len(), 1);
    assert_eq!(state.rules[0].name, "TXT files");
    assert_eq!(state.rules[0].description, "extension: txt");
    let home = drift_platform::home_dir().unwrap();
    let expected_template = match dest_dir.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "{{home}}".to_owned(),
        Ok(rest) => format!("{{{{home}}}}/{}", rest.to_string_lossy().replace('\\', "/")),
        Err(_) => toml_path(&dest_dir),
    };
    assert_eq!(state.rules[0].destination, expected_template);
    assert!(
        fs::read_to_string(&fixture.rules)
            .unwrap()
            .contains("[[rules]]")
    );
    assert_eq!(state.rules[0].priority, 10);

    // The learned rule suggests the folder for the next .txt file and approve uses it.
    fs::write(fixture.watch_path("second.txt"), b"second note").unwrap();
    let second = wait_for_file(&library, "second.txt");
    let suggestion = second
        .suggestion
        .clone()
        .expect("learned rule should suggest");
    assert_eq!(suggestion.rule_name, "TXT files");
    assert_eq!(PathBuf::from(&suggestion.destination_dir), dest_dir);
    let filed_second = library.approve_file(second.id).unwrap();
    assert_eq!(filed_second.rule_name, "TXT files");
    assert_eq!(
        fs::read(dest_dir.join("second.txt")).unwrap(),
        b"second note"
    );
    assert!(matches!(
        library.learn_rule_from_operation(filed_second.operation_id),
        Err(ServiceError::NotManualMove)
    ));

    // Undo works for rule-based and manual moves; history shows newest first.
    library.undo_operation(filed_second.operation_id).unwrap();
    assert!(fixture.watch_path("second.txt").exists());
    assert!(!dest_dir.join("second.txt").exists());
    let restored = wait_for_file(&library, "second.txt");
    assert_eq!(
        restored.suggestion.as_ref().map(|s| s.rule_name.as_str()),
        Some("TXT files")
    );
    let history = library.history().unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].id, filed_second.operation_id);
    assert_eq!(history[0].status, "undone");
    assert!(!history[0].can_undo);
    assert_eq!(history[0].rule_name.as_deref(), Some("TXT files"));
    assert_eq!(history[1].id, filed.operation_id);
    assert!(history[1].can_undo);

    library.undo_operation(filed.operation_id).unwrap();
    assert!(fixture.watch_path("notes.txt").exists());
    assert_eq!(library.history().unwrap()[1].status, "undone");
    assert_eq!(library.rules().unwrap().rules.len(), 1);

    // A second learned rule for the same extension is numbered and wins by priority.
    fs::write(fixture.watch_path("third.txt"), b"third").unwrap();
    let third = wait_for_file(&library, "third.txt");
    let dest2 = fixture.root().join("Notes2");
    fs::create_dir_all(&dest2).unwrap();
    let filed_third = library.file_to_folder(third.id, &dest2).unwrap();
    let second_rule = library
        .learn_rule_from_operation(filed_third.operation_id)
        .unwrap();
    assert_eq!(second_rule, "TXT files 2");
    let rules = library.rules().unwrap().rules;
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].name, "TXT files 2");
    assert_eq!(rules[0].priority, 20);
    assert_eq!(rules[1].priority, 10);
}

#[test]
#[ignore = "touches the real OS recycle bin; run locally with --ignored"]
fn trash_moves_to_the_recycle_bin_and_undo_restores_the_file() {
    let fixture = Fixture::new();
    let library = fixture.spawn(false);
    library.add_folder(&fixture.watch).unwrap();

    fs::write(fixture.watch_path("trash-me.txt"), b"throw me away").unwrap();
    let item = wait_for_file(&library, "trash-me.txt");
    let trashed = library.trash_file(item.id).unwrap();
    assert_eq!(trashed.original_name, "trash-me.txt");
    assert!(!fixture.watch_path("trash-me.txt").exists());
    assert!(
        library
            .inbox()
            .unwrap()
            .iter()
            .all(|i| i.name != "trash-me.txt")
    );

    let history = library.history().unwrap();
    assert_eq!(history[0].id, trashed.operation_id);
    assert_eq!(history[0].kind, "trash");
    assert_eq!(history[0].status, "done");
    assert_eq!(history[0].file_name, "trash-me.txt");
    assert!(history[0].can_undo);
    assert_eq!(history[0].destination_display, None);

    library.undo_operation(trashed.operation_id).unwrap();
    assert_eq!(
        fs::read(fixture.watch_path("trash-me.txt")).unwrap(),
        b"throw me away"
    );
    let restored = wait_for_file(&library, "trash-me.txt");
    assert_eq!(restored.detected_at_ms, item.detected_at_ms);
    let history = library.history().unwrap();
    assert_eq!(history[0].status, "undone");
    assert!(!history[0].can_undo);
    assert!(matches!(
        library.undo_operation(trashed.operation_id),
        Err(ServiceError::UndoUnavailable { .. })
    ));

    // Trash it again, then undo again so nothing is left behind in the recycle bin.
    let second = library.trash_file(restored.id).unwrap();
    assert!(!fixture.watch_path("trash-me.txt").exists());
    library.undo_operation(second.operation_id).unwrap();
    assert_eq!(
        fs::read(fixture.watch_path("trash-me.txt")).unwrap(),
        b"throw me away"
    );
    assert_eq!(library.history().unwrap()[0].status, "undone");
}

#[test]
fn fixture_paths_are_canonical_on_every_platform() {
    // Guards the CI-only path failures: temp dirs can contain symlinks or short names
    // (`/var` on macOS, `RUNNER~1` on Windows), while the engine always stores rows under
    // the canonical watched root.
    let fixture = Fixture::new();
    assert_eq!(
        fixture.root(),
        dunce::canonicalize(fixture.root()).unwrap().as_path()
    );
    assert_eq!(fixture.watch, dunce::canonicalize(&fixture.watch).unwrap());
    assert!(fixture.watch.starts_with(fixture.root()));
}
