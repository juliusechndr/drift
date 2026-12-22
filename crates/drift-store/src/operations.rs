use rusqlite::{Row, params};

use crate::filed::NewFiledFile;
use crate::files::insert_pending_row;
use crate::{NewFile, Store, StoreError};

/// `operations.kind` for a file move from a watched folder to a destination.
pub const OPERATION_KIND_MOVE: &str = "move";
/// `operations.kind` for a file moved to the OS recycle bin / trash.
pub const OPERATION_KIND_TRASH: &str = "trash";
/// The filesystem work was journaled but has not been confirmed yet.
pub const OPERATION_PENDING: &str = "pending";
/// The move finished and the pending file row was replaced by history in `operations`.
pub const OPERATION_DONE: &str = "done";
/// The move was reversed; the file is back in the inbox.
pub const OPERATION_UNDONE: &str = "undone";
/// Recovery could not tell whether the move happened; left for a person to inspect.
pub const OPERATION_FAILED: &str = "failed";

/// One row of the undo journal. `payload` is JSON owned by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRow {
    pub id: i64,
    pub kind: String,
    pub payload: String,
    pub status: String,
    pub created_at_ms: i64,
    pub completed_at_ms: Option<i64>,
    pub undone_at_ms: Option<i64>,
}

const OPERATION_COLUMNS: &str =
    "id, kind, payload, status, created_at_ms, completed_at_ms, undone_at_ms";

fn operation_from_row(row: &Row<'_>) -> rusqlite::Result<OperationRow> {
    Ok(OperationRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        payload: row.get(2)?,
        status: row.get(3)?,
        created_at_ms: row.get(4)?,
        completed_at_ms: row.get(5)?,
        undone_at_ms: row.get(6)?,
    })
}

impl Store {
    /// Journals an operation as `pending` before its filesystem work starts.
    pub fn insert_pending_operation(
        &mut self,
        kind: &str,
        payload: &str,
        created_at_ms: i64,
    ) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO operations (kind, payload, status, created_at_ms)
             VALUES (?1, ?2, 'pending', ?3)",
            params![kind, payload, created_at_ms],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn operation_by_id(&self, id: i64) -> Result<Option<OperationRow>, StoreError> {
        let sql = format!("SELECT {OPERATION_COLUMNS} FROM operations WHERE id = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query_map(params![id], operation_from_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Pending operations awaiting startup recovery, oldest first.
    pub fn list_pending_operations(&self) -> Result<Vec<OperationRow>, StoreError> {
        let sql = format!(
            "SELECT {OPERATION_COLUMNS} FROM operations WHERE status = 'pending' ORDER BY id"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt
            .query_map([], operation_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Finishes a journaled operation in one transaction: forgets the pending source row
    /// and marks the operation `done`. Used after moving a file to the Trash and by crash
    /// recovery of trash operations. Returns `false`, changing nothing, if the operation
    /// was not `pending` anymore.
    pub fn complete_move_operation(
        &mut self,
        operation_id: i64,
        file_id: Option<i64>,
        completed_at_ms: i64,
    ) -> Result<bool, StoreError> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE operations SET status = 'done', completed_at_ms = ?1
             WHERE id = ?2 AND status = 'pending'",
            params![completed_at_ms, operation_id],
        )?;
        if changed == 0 {
            // Dropping the transaction rolls back; nothing was changed.
            return Ok(false);
        }
        if let Some(file_id) = file_id {
            tx.execute("DELETE FROM files WHERE id = ?1", params![file_id])?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Finishes a journaled move in one transaction: forgets the pending source row,
    /// records the filed copy (so later arrivals can be detected as duplicates), and marks
    /// the operation `done`. Used after moving a file to its destination and by crash
    /// recovery. Returns `false`, changing nothing, if the operation was not `pending`.
    pub fn complete_filing_operation(
        &mut self,
        operation_id: i64,
        file_id: i64,
        filed: &NewFiledFile<'_>,
        completed_at_ms: i64,
    ) -> Result<bool, StoreError> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE operations SET status = 'done', completed_at_ms = ?1
             WHERE id = ?2 AND status = 'pending'",
            params![completed_at_ms, operation_id],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute("DELETE FROM files WHERE id = ?1", params![file_id])?;
        tx.execute(
            "INSERT INTO filed_files
                (operation_id, path, original_name, size_bytes, content_hash, filed_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                operation_id,
                filed.path,
                filed.original_name,
                i64::try_from(filed.size_bytes).unwrap_or(i64::MAX),
                filed.content_hash,
                filed.filed_at_ms,
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Reverses a journaled move or trash in one transaction: drops any filed-copy record,
    /// restores the file as a `pending` inbox row, and marks the operation `undone`.
    /// Returns the new inbox row id, or `None` (changing nothing) when the operation was
    /// not in the `done` state.
    pub fn complete_move_undo(
        &mut self,
        operation_id: i64,
        restored: &NewFile,
        undone_at_ms: i64,
    ) -> Result<Option<i64>, StoreError> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE operations SET status = 'undone', undone_at_ms = ?1
             WHERE id = ?2 AND status = 'done'",
            params![undone_at_ms, operation_id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        tx.execute(
            "DELETE FROM filed_files WHERE operation_id = ?1",
            params![operation_id],
        )?;
        let file_id = insert_pending_row(&tx, restored)?;
        tx.commit()?;
        Ok(Some(file_id))
    }

    /// Operations for the History view, newest first, capped at `limit`.
    pub fn list_operations(&self, limit: usize) -> Result<Vec<OperationRow>, StoreError> {
        let sql = format!("SELECT {OPERATION_COLUMNS} FROM operations ORDER BY id DESC LIMIT ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt
            .query_map(params![limit], operation_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn delete_operation(&mut self, operation_id: i64) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "DELETE FROM operations WHERE id = ?1",
            params![operation_id],
        )?;
        Ok(changed > 0)
    }

    /// Flags a pending operation whose outcome could not be determined as `failed`.
    pub fn fail_operation(
        &mut self,
        operation_id: i64,
        completed_at_ms: i64,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE operations SET status = 'failed', completed_at_ms = ?1
             WHERE id = ?2 AND status = 'pending'",
            params![completed_at_ms, operation_id],
        )?;
        Ok(changed > 0)
    }
}
