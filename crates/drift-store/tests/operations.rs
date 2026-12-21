use drift_core::FileKind;
use drift_store::{
    FileMetadata, NewFile, OPERATION_DONE, OPERATION_KIND_MOVE, OPERATION_PENDING,
    OPERATION_UNDONE, Store,
};
use tempfile::tempdir;

fn pending_file(folder_id: i64, path: &str, detected_at_ms: i64) -> NewFile {
    NewFile {
        folder_id,
        path: path.to_owned(),
        detected_at_ms,
        metadata: FileMetadata {
            name: "report.pdf".to_owned(),
            ext: "pdf".to_owned(),
            kind: FileKind::Document,
            size_bytes: 42,
            modified_at_ms: detected_at_ms - 10,
            tokens: vec!["report".to_owned()],
        },
    }
}

#[test]
fn completing_a_move_forgets_the_pending_row_and_marks_the_operation_done() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let folder = store.add_watched_folder("/watch", "watch", 1).unwrap();
    let file_id = store
        .insert_pending_file(&pending_file(folder.id, "/watch/report.pdf", 100))
        .unwrap();
    let op_id = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{\"from\":\"a\"}", 200)
        .unwrap();

    let pending = store.operation_by_id(op_id).unwrap().unwrap();
    assert_eq!(pending.status, OPERATION_PENDING);
    assert_eq!(pending.kind, OPERATION_KIND_MOVE);
    assert_eq!(store.list_pending_operations().unwrap().len(), 1);

    assert!(
        store
            .complete_move_operation(op_id, Some(file_id), 300)
            .unwrap()
    );

    let done = store.operation_by_id(op_id).unwrap().unwrap();
    assert_eq!(done.status, OPERATION_DONE);
    assert_eq!(done.completed_at_ms, Some(300));
    assert_eq!(done.undone_at_ms, None);
    assert!(store.list_pending_operations().unwrap().is_empty());
    assert!(store.file_by_id(file_id).unwrap().is_none());
    assert_eq!(store.pending_count().unwrap(), 0);
    assert!(store.file_by_path("/watch/report.pdf").unwrap().is_none());

    // Completing twice changes nothing and never touches other rows.
    assert!(
        !store
            .complete_move_operation(op_id, Some(file_id), 400)
            .unwrap()
    );
    assert_eq!(
        store
            .operation_by_id(op_id)
            .unwrap()
            .unwrap()
            .completed_at_ms,
        Some(300)
    );
}

#[test]
fn undo_restores_the_inbox_row_atomically_and_can_only_run_once() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let folder = store.add_watched_folder("/watch", "watch", 1).unwrap();
    let file_id = store
        .insert_pending_file(&pending_file(folder.id, "/watch/report.pdf", 100))
        .unwrap();
    let op_id = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{}", 200)
        .unwrap();

    // Undoing before the move completed is refused without touching anything.
    let restored = pending_file(folder.id, "/watch/report.pdf", 100);
    assert_eq!(
        store.complete_move_undo(op_id, &restored, 250).unwrap(),
        None
    );
    assert_eq!(
        store.operation_by_id(op_id).unwrap().unwrap().status,
        OPERATION_PENDING
    );
    assert_eq!(store.pending_count().unwrap(), 1);

    assert!(
        store
            .complete_move_operation(op_id, Some(file_id), 300)
            .unwrap()
    );
    assert_eq!(store.pending_count().unwrap(), 0);

    let new_id = store
        .complete_move_undo(op_id, &restored, 400)
        .unwrap()
        .expect("undo should restore the row");
    let undone = store.operation_by_id(op_id).unwrap().unwrap();
    assert_eq!(undone.status, OPERATION_UNDONE);
    assert_eq!(undone.undone_at_ms, Some(400));
    assert_eq!(undone.completed_at_ms, Some(300));

    let row = store.file_by_id(new_id).unwrap().unwrap();
    assert_eq!(row.state, "pending");
    assert_eq!(row.path, "/watch/report.pdf");
    assert_eq!(row.detected_at_ms, 100);
    assert_eq!(row.tokens, ["report"]);
    assert_eq!(store.pending_count().unwrap(), 1);
    assert_eq!(store.list_pending_inbox().unwrap()[0].name, "report.pdf");

    // A second undo is refused and leaves the restored row alone.
    assert_eq!(
        store.complete_move_undo(op_id, &restored, 500).unwrap(),
        None
    );
    assert_eq!(store.pending_count().unwrap(), 1);
}

#[test]
fn failed_and_deleted_operations_leave_the_journal_clean() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("drift.db")).unwrap();
    let first = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{}", 1)
        .unwrap();
    let second = store
        .insert_pending_operation(OPERATION_KIND_MOVE, "{}", 2)
        .unwrap();
    assert_eq!(store.list_pending_operations().unwrap().len(), 2);

    assert!(store.delete_operation(first).unwrap());
    assert!(!store.delete_operation(first).unwrap());
    assert!(store.fail_operation(second, 9).unwrap());
    assert!(!store.fail_operation(second, 10).unwrap());

    let failed = store.operation_by_id(second).unwrap().unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.completed_at_ms, Some(9));
    assert!(store.list_pending_operations().unwrap().is_empty());
    assert!(store.operation_by_id(first).unwrap().is_none());
}
