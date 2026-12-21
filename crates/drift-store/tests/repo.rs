use drift_core::FileKind;
use drift_store::{
    BaselineFile, FILE_STATE_BASELINE, FILE_STATE_PENDING, FileMetadata, NewFile, Store, StoreError,
};
use tempfile::tempdir;

fn open_store() -> (tempfile::TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("drift.db")).unwrap();
    (dir, store)
}

fn meta(name: &str, kind: FileKind, size: u64, modified: i64) -> FileMetadata {
    FileMetadata {
        name: name.to_owned(),
        ext: name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_owned())
            .unwrap_or_default(),
        kind,
        size_bytes: size,
        modified_at_ms: modified,
        tokens: vec!["sample".to_owned()],
    }
}

#[test]
fn watched_folders_round_trip_and_reject_duplicates() {
    let (_dir, mut store) = open_store();

    let downloads = store
        .add_watched_folder("/home/me/Downloads", "Downloads", 1_000)
        .unwrap();
    let desktop = store
        .add_watched_folder("/home/me/Desktop", "Desktop", 2_000)
        .unwrap();

    assert_eq!(downloads.id + 1, desktop.id);
    assert_eq!(
        store.watched_folder_by_path("/home/me/Downloads").unwrap(),
        Some(downloads.clone())
    );
    let listed = store.list_watched_folders().unwrap();
    assert_eq!(listed, vec![desktop, downloads]);
    assert!(listed.iter().all(|folder| !folder.missing));

    let duplicate = store.add_watched_folder("/home/me/Downloads", "Downloads", 3_000);
    assert!(matches!(duplicate, Err(StoreError::AlreadyWatched { .. })));
}

#[test]
fn baseline_files_are_skipped_by_the_inbox_and_cascade_on_folder_delete() {
    let (_dir, mut store) = open_store();
    let folder = store.add_watched_folder("/watch", "watch", 1_000).unwrap();
    let baselines = vec![
        BaselineFile {
            path: "/watch/old.txt".to_owned(),
            name: "old.txt".to_owned(),
            ext: "txt".to_owned(),
            kind: FileKind::Document,
            size_bytes: 10,
            modified_at_ms: 500,
        },
        BaselineFile {
            path: "/watch/also-old.zip".to_owned(),
            name: "also-old.zip".to_owned(),
            ext: "zip".to_owned(),
            kind: FileKind::Archive,
            size_bytes: 20,
            modified_at_ms: 600,
        },
    ];

    assert_eq!(
        store.insert_baseline_files(folder.id, &baselines).unwrap(),
        2
    );
    // Inserting again is a no-op because of INSERT OR IGNORE.
    assert_eq!(
        store.insert_baseline_files(folder.id, &baselines).unwrap(),
        0
    );

    assert!(store.list_pending_inbox().unwrap().is_empty());
    assert_eq!(store.pending_count().unwrap(), 0);
    let rows = store.list_files_in_folder(folder.id).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.state == FILE_STATE_BASELINE));

    let removed = store.delete_watched_folder(folder.id).unwrap();
    assert!(removed);
    assert!(store.list_files_in_folder(folder.id).unwrap().is_empty());
    assert!(!store.delete_watched_folder(folder.id).unwrap());
}

#[test]
fn pending_files_are_listed_newest_first_and_support_updates_and_deletes() {
    let (_dir, mut store) = open_store();
    let folder = store
        .add_watched_folder("/home/me/Downloads", "Downloads", 1_000)
        .unwrap();

    let first_id = store
        .insert_pending_file(&NewFile {
            folder_id: folder.id,
            path: "/home/me/Downloads/first.pdf".to_owned(),
            detected_at_ms: 2_000,
            metadata: meta("first.pdf", FileKind::Document, 100, 1_900),
        })
        .unwrap();
    let second_id = store
        .insert_pending_file(&NewFile {
            folder_id: folder.id,
            path: "/home/me/Downloads/second.zip".to_owned(),
            detected_at_ms: 3_000,
            metadata: meta("second.zip", FileKind::Archive, 200, 2_900),
        })
        .unwrap();

    assert_eq!(store.pending_count().unwrap(), 2);
    let inbox = store.list_pending_inbox().unwrap();
    assert_eq!(inbox.len(), 2);
    assert_eq!(inbox[0].id, second_id);
    assert_eq!(inbox[0].name, "second.zip");
    assert_eq!(inbox[0].folder_name, "Downloads");
    assert_eq!(inbox[0].kind, FileKind::Archive);
    assert_eq!(inbox[0].size_bytes, 200);
    assert_eq!(inbox[1].id, first_id);

    let row = store
        .file_by_path("/home/me/Downloads/first.pdf")
        .unwrap()
        .unwrap();
    assert_eq!(row.state, FILE_STATE_PENDING);
    assert_eq!(row.tokens, ["sample"]);
    assert!(
        store
            .file_by_path("/home/me/Downloads/missing.pdf")
            .unwrap()
            .is_none()
    );

    let mut updated = meta("first.pdf", FileKind::Document, 150, 2_500);
    updated.tokens = vec!["first".to_owned(), "pdf".to_owned()];
    assert!(
        store
            .update_file_metadata(first_id, &updated, 4_000)
            .unwrap()
    );
    let inbox = store.list_pending_inbox().unwrap();
    assert_eq!(inbox[1].size_bytes, 150);
    assert_eq!(inbox[1].modified_at_ms, 2_500);
    let row = store
        .file_by_path("/home/me/Downloads/first.pdf")
        .unwrap()
        .unwrap();
    assert_eq!(row.tokens, ["first", "pdf"]);
    // Detection time is preserved across metadata refreshes.
    assert_eq!(row.detected_at_ms, 2_000);

    assert!(
        store
            .update_file_snapshot(second_id, 250, 2_950, 4_100)
            .unwrap()
    );
    assert_eq!(
        store
            .file_by_path("/home/me/Downloads/second.zip")
            .unwrap()
            .unwrap()
            .size_bytes,
        250
    );

    assert!(store.delete_file(first_id).unwrap());
    assert!(!store.delete_file(first_id).unwrap());
    assert_eq!(store.pending_count().unwrap(), 1);
    let if_exists: i64 = store
        .connection()
        .query_row(
            "SELECT count(*) FROM files WHERE id = ?1",
            [first_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(if_exists, 0);
}
