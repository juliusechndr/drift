use rusqlite::{Row, params};

use crate::{Store, StoreError};

/// Record of a successfully filed copy, used as a candidate for lazy duplicate detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiledFileRow {
    pub id: i64,
    pub operation_id: i64,
    pub path: String,
    pub original_name: String,
    pub size_bytes: u64,
    pub content_hash: Option<String>,
    pub filed_at_ms: i64,
}

/// What to record when a moved file is confirmed at its destination.
#[derive(Debug, Clone, Copy)]
pub struct NewFiledFile<'a> {
    pub path: &'a str,
    pub original_name: &'a str,
    pub size_bytes: u64,
    pub content_hash: Option<&'a str>,
    pub filed_at_ms: i64,
}

const FILED_COLUMNS: &str =
    "id, operation_id, path, original_name, size_bytes, content_hash, filed_at_ms";

fn filed_row_from_row(row: &Row<'_>) -> rusqlite::Result<FiledFileRow> {
    let size: i64 = row.get(4)?;
    Ok(FiledFileRow {
        id: row.get(0)?,
        operation_id: row.get(1)?,
        path: row.get(2)?,
        original_name: row.get(3)?,
        size_bytes: u64::try_from(size).unwrap_or(0),
        content_hash: row.get(5)?,
        filed_at_ms: row.get(6)?,
    })
}

impl Store {
    /// Filed copies with the given size, oldest first. Candidate list for duplicate checks.
    pub fn filed_files_with_size(&self, size_bytes: u64) -> Result<Vec<FiledFileRow>, StoreError> {
        let size = i64::try_from(size_bytes).unwrap_or(i64::MAX);
        let sql =
            format!("SELECT {FILED_COLUMNS} FROM filed_files WHERE size_bytes = ?1 ORDER BY id");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt
            .query_map(params![size], filed_row_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn filed_file_by_operation(
        &self,
        operation_id: i64,
    ) -> Result<Option<FiledFileRow>, StoreError> {
        let sql = format!("SELECT {FILED_COLUMNS} FROM filed_files WHERE operation_id = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query_map(params![operation_id], filed_row_from_row)?;
        Ok(rows.next().transpose()?)
    }

    pub fn filed_file_by_id(&self, id: i64) -> Result<Option<FiledFileRow>, StoreError> {
        let sql = format!("SELECT {FILED_COLUMNS} FROM filed_files WHERE id = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query_map(params![id], filed_row_from_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Caches a lazily computed BLAKE3 digest for a filed copy.
    pub fn set_filed_file_hash(&mut self, id: i64, content_hash: &str) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE filed_files SET content_hash = ?1 WHERE id = ?2",
            params![content_hash, id],
        )?;
        Ok(changed > 0)
    }
}
