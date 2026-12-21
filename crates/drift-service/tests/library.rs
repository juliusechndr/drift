use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use drift_core::{FileKind, InboxItem};
use drift_service::{Change, Library, ServiceConfig, ServiceError};
use drift_store::Store;
use tempfile::TempDir;

const SETTLE: Duration = Duration::from_millis(400);
const REMOVE_GRACE: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(10);

struct Fixture {
    _dir: TempDir,
    watch: PathBuf,
    db: PathBuf,
    config: ServiceConfig,
    events: Arc<Mutex<Vec<Change>>>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let watch = dir.path().join("watch");
        fs::create_dir_all(&watch).unwrap();
        let db = dir.path().join("state").join("drift.db");
        Self {
            _dir: dir,
            watch,
            db,
            config: ServiceConfig {
                settle: SETTLE,
                remove_grace: REMOVE_GRACE,
                probe_retries: 5,
            },
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn root(&self) -> &Path {
        self._dir.path()
    }

    fn watch_path(&self, name: &str) -> PathBuf {
        self.watch.join(name)
    }

    fn spawn(&self, paused: bool) -> Library {
        let store = Store::open(&self.db).unwrap();
        let events = Arc::clone(&self.events);
        Library::spawn(store, self.config.clone(), paused, move |change| {
            events.lock().unwrap().push(change);
        })
        .unwrap()
    }

    /// Long enough for the gate and the remove grace to have fired on anything queued.
    fn idle(&self) {
        thread::sleep(SETTLE + REMOVE_GRACE + Duration::from_millis(250));
    }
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
