use drift_core::FileKind;
use drift_store::{
    BaselineFile, FileMetadata, NewFile, NewFiledFile, OPERATION_KIND_MOVE, OPERATION_KIND_TRASH,
    Store,
};
use tempfile::tempdir;

fn meta(name: &str, size: u64, modified: i64) -> FileMetadata {
    FileMetadata {
        name: name.to_owned(),
        ext: name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_owned())
            .unwrap_or_default(),
        kind: FileKind::Document,
        size_bytes: size,
        modified_at_ms: modified,
        tokens: vec!["sample".to_owned()],
    }
}

fn pending(folder_id: i64, path: &str, name: &str, size: u64) -> NewFile {
    NewFile {
        folder_id,
        path: path.to_owned(),
        detected_at_ms: 100,
        metadata: meta(name, size, 90),
    }
}

#[test]
fn filing_records_a_filed_copy_and_undo_removes_it() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let folder = store.add_watched_folder("/watch", "watch", 1).unwrap();
    let file_id = store
        .insert_pending_file(&pending(folder.id, "/watch/report.pdf", "report.pdf", 42))
        .unwrap();
    assert!(store.set_file_hash(file_id, "abc123").unwrap());
    let op_id = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{}", 200)
        .unwrap();

    let filed = NewFiledFile {
        path: "/filed/report.pdf",
        original_name: "report.pdf",
        size_bytes: 42,
        content_hash: Some("abc123"),
        filed_at_ms: 300,
    };
    assert!(
        store
            .complete_filing_operation(op_id, file_id, &filed, 300)
            .unwrap()
    );

    assert!(store.file_by_id(file_id).unwrap().is_none());
    let row = store.filed_file_by_operation(op_id).unwrap().unwrap();
    assert_eq!(row.path, "/filed/report.pdf");
    assert_eq!(row.original_name, "report.pdf");
    assert_eq!(row.size_bytes, 42);
    assert_eq!(row.content_hash.as_deref(), Some("abc123"));
    assert_eq!(store.filed_files_with_size(42).unwrap(), vec![row.clone()]);
    assert!(store.filed_files_with_size(41).unwrap().is_empty());

    // Lazy hash of the filed copy can be filled in later.
    assert!(store.set_filed_file_hash(row.id, "def456").unwrap());
    assert_eq!(
        store.filed_files_with_size(42).unwrap()[0]
            .content_hash
            .as_deref(),
        Some("def456")
    );

    // Undo restores the pending row and drops the filed copy.
    let restored = pending(folder.id, "/watch/report.pdf", "report.pdf", 42);
    let new_file_id = store
        .complete_move_undo(op_id, &restored, 400)
        .unwrap()
        .unwrap();
    assert!(store.file_by_id(new_file_id).unwrap().is_some());
    assert!(store.filed_file_by_operation(op_id).unwrap().is_none());
    assert!(store.filed_files_with_size(42).unwrap().is_empty());

    // Completing again is refused and changes nothing.
    assert!(
        !store
            .complete_filing_operation(op_id, file_id, &filed, 500)
            .unwrap()
    );
    assert!(store.filed_files_with_size(42).unwrap().is_empty());
}

#[test]
fn trash_operations_share_the_journal_without_filed_records() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let folder = store.add_watched_folder("/watch", "watch", 1).unwrap();
    let file_id = store
        .insert_pending_file(&pending(folder.id, "/watch/notes.txt", "notes.txt", 5))
        .unwrap();
    let op_id = store
        .insert_pending_operation(OPERATION_KIND_TRASH, "{}", 10)
        .unwrap();

    assert!(
        store
            .complete_move_operation(op_id, Some(file_id), 20)
            .unwrap()
    );
    assert!(store.file_by_id(file_id).unwrap().is_none());
    assert!(store.filed_file_by_operation(op_id).unwrap().is_none());
    assert!(store.filed_files_with_size(5).unwrap().is_empty());

    let restored = pending(folder.id, "/watch/notes.txt", "notes.txt", 5);
    assert!(
        store
            .complete_move_undo(op_id, &restored, 30)
            .unwrap()
            .is_some()
    );
    assert_eq!(store.pending_count().unwrap(), 1);
}

#[test]
fn metadata_and_snapshot_updates_clear_the_cached_hash() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let folder = store.add_watched_folder("/watch", "watch", 1).unwrap();
    let file_id = store
        .insert_pending_file(&pending(folder.id, "/watch/a.txt", "a.txt", 5))
        .unwrap();

    assert!(store.set_file_hash(file_id, "h1").unwrap());
    assert_eq!(
        store
            .file_by_id(file_id)
            .unwrap()
            .unwrap()
            .content_hash
            .as_deref(),
        Some("h1")
    );
    assert!(
        store
            .update_file_metadata(file_id, &meta("a.txt", 6, 95), 120)
            .unwrap()
    );
    assert_eq!(
        store.file_by_id(file_id).unwrap().unwrap().content_hash,
        None
    );

    assert!(store.set_file_hash(file_id, "h2").unwrap());
    assert!(store.update_file_snapshot(file_id, 7, 96, 130).unwrap());
    assert_eq!(
        store.file_by_id(file_id).unwrap().unwrap().content_hash,
        None
    );
}

#[test]
fn active_candidates_match_size_exclude_self_and_prefer_baselines() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let folder = store.add_watched_folder("/watch", "watch", 1).unwrap();
    store
        .insert_baseline_files(
            folder.id,
            &[BaselineFile {
                path: "/watch/base.txt".to_owned(),
                name: "base.txt".to_owned(),
                ext: "txt".to_owned(),
                kind: FileKind::Document,
                size_bytes: 12,
                modified_at_ms: 1,
            }],
        )
        .unwrap();
    let first = store
        .insert_pending_file(&pending(folder.id, "/watch/first.txt", "first.txt", 12))
        .unwrap();
    let second = store
        .insert_pending_file(&pending(folder.id, "/watch/second.txt", "second.txt", 12))
        .unwrap();
    store
        .insert_pending_file(&pending(folder.id, "/watch/other.txt", "other.txt", 99))
        .unwrap();

    let candidates = store.active_files_with_size(12, second).unwrap();
    let paths: Vec<&str> = candidates.iter().map(|row| row.path.as_str()).collect();
    assert_eq!(paths, ["/watch/base.txt", "/watch/first.txt"]);
    assert!(candidates.iter().all(|row| row.id != second));

    let for_first = store.active_files_with_size(12, first).unwrap();
    let paths: Vec<&str> = for_first.iter().map(|row| row.path.as_str()).collect();
    assert_eq!(paths, ["/watch/base.txt", "/watch/second.txt"]);
}

#[test]
fn operations_list_newest_first_with_a_limit() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let a = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{\"a\":1}", 10)
        .unwrap();
    let b = store
        .insert_pending_operation(OPERATION_KIND_TRASH, "{\"b\":1}", 20)
        .unwrap();
    let c = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{\"c\":1}", 30)
        .unwrap();

    let all: Vec<i64> = store
        .list_operations(50)
        .unwrap()
        .into_iter()
        .map(|op| op.id)
        .collect();
    assert_eq!(all, [c, b, a]);
    let two: Vec<i64> = store
        .list_operations(2)
        .unwrap()
        .into_iter()
        .map(|op| op.id)
        .collect();
    assert_eq!(two, [c, b]);
    assert!(store.list_operations(0).unwrap().is_empty());
    let listed = &store.list_operations(1).unwrap()[0];
    assert_eq!(listed.kind, OPERATION_KIND_MOVE);
    assert_eq!(listed.payload, "{\"c\":1}");
}
