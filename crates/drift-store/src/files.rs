use drift_core::{FileKind, InboxItem};
use rusqlite::{Connection, Row, params};

use crate::{Store, StoreError};

/// `files.state` for files waiting in the inbox.
pub const FILE_STATE_PENDING: &str = "pending";
/// `files.state` for files that already existed when their folder was added.
pub const FILE_STATE_BASELINE: &str = "baseline";

/// Extracted metadata of a probed file, stored alongside its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub name: String,
    pub ext: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_at_ms: i64,
    pub tokens: Vec<String>,
}

/// A newly discovered file to insert into the inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFile {
    pub folder_id: i64,
    pub path: String,
    pub detected_at_ms: i64,
    pub metadata: FileMetadata,
}

/// An already-present file recorded silently when a folder is first watched. Baseline
/// rows exist so the startup rescan can tell "was already there" from "arrived while
/// Drift was closed".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineFile {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_at_ms: i64,
}

/// A row of `files`, as needed by the watcher and reconciliation logic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub id: i64,
    pub folder_id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_at_ms: i64,
    pub tokens: Vec<String>,
    pub state: String,
    pub detected_at_ms: i64,
    /// Lazily computed BLAKE3 hex digest of the file's bytes; cleared when metadata changes.
    pub content_hash: Option<String>,
}

fn tokens_to_text(tokens: &[String]) -> String {
    tokens.join(" ")
}

fn tokens_from_text(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn kind_from_db(value: &str) -> FileKind {
    FileKind::parse(value).unwrap_or(FileKind::Other)
}

fn size_from_db(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn size_to_db(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn file_row_from_row(row: &Row<'_>) -> rusqlite::Result<FileRow> {
    let kind: String = row.get(5)?;
    let tokens: String = row.get(8)?;
    Ok(FileRow {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        path: row.get(2)?,
        name: row.get(3)?,
        ext: row.get(4)?,
        kind: kind_from_db(&kind),
        size_bytes: size_from_db(row.get(6)?),
        modified_at_ms: row.get(7)?,
        tokens: tokens_from_text(&tokens),
        state: row.get(9)?,
        detected_at_ms: row.get(10)?,
        content_hash: row.get(11)?,
    })
}

const FILE_ROW_COLUMNS: &str = "id, folder_id, path, name, ext, kind, size_bytes, modified_at_ms, \
                                 tokens, state, detected_at_ms, content_hash";

/// Inserts a `pending` row using any connection or transaction. Shared with the operations
/// repository so undoing a move can restore the inbox row atomically.
pub(crate) fn insert_pending_row(conn: &Connection, file: &NewFile) -> rusqlite::Result<i64> {
    let metadata = &file.metadata;
    conn.execute(
        "INSERT INTO files
            (folder_id, path, name, ext, kind, size_bytes, modified_at_ms, tokens,
             state, detected_at_ms, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?9)",
        params![
            file.folder_id,
            file.path,
            metadata.name,
            metadata.ext,
            metadata.kind.as_str(),
            size_to_db(metadata.size_bytes),
            metadata.modified_at_ms,
            tokens_to_text(&metadata.tokens),
            file.detected_at_ms,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

impl Store {
    /// Inserts already-present files as `baseline` rows in one transaction. Paths that
    /// are already tracked are skipped. Returns the number of rows inserted.
    pub fn insert_baseline_files(
        &mut self,
        folder_id: i64,
        files: &[BaselineFile],
    ) -> Result<usize, StoreError> {
        let tx = self.conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO files
                    (folder_id, path, name, ext, kind, size_bytes, modified_at_ms, tokens,
                     state, detected_at_ms, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '', 'baseline', ?8, ?8)",
            )?;
            for file in files {
                let changed = stmt.execute(params![
                    folder_id,
                    file.path,
                    file.name,
                    file.ext,
                    file.kind.as_str(),
                    size_to_db(file.size_bytes),
                    file.modified_at_ms,
                    file.modified_at_ms,
                ])?;
                inserted += changed;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    /// Inserts a file into the inbox as `pending` and returns its row id.
    pub fn insert_pending_file(&mut self, file: &NewFile) -> Result<i64, StoreError> {
        Ok(insert_pending_row(&self.conn, file)?)
    }

    /// Refreshes metadata for an existing row without changing its state or detection time.
    pub fn update_file_metadata(
        &mut self,
        id: i64,
        metadata: &FileMetadata,
        updated_at_ms: i64,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE files
             SET name = ?1, ext = ?2, kind = ?3, size_bytes = ?4, modified_at_ms = ?5,
                 tokens = ?6, updated_at_ms = ?7, content_hash = NULL
             WHERE id = ?8",
            params![
                metadata.name,
                metadata.ext,
                metadata.kind.as_str(),
                size_to_db(metadata.size_bytes),
                metadata.modified_at_ms,
                tokens_to_text(&metadata.tokens),
                updated_at_ms,
                id,
            ],
        )?;
        Ok(changed > 0)
    }

    /// Updates only the size and modification time, used for silent baseline refreshes.
    pub fn update_file_snapshot(
        &mut self,
        id: i64,
        size_bytes: u64,
        modified_at_ms: i64,
        updated_at_ms: i64,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE files SET size_bytes = ?1, modified_at_ms = ?2, updated_at_ms = ?3,
                 content_hash = NULL WHERE id = ?4",
            params![size_to_db(size_bytes), modified_at_ms, updated_at_ms, id],
        )?;
        Ok(changed > 0)
    }

    /// Caches a lazily computed BLAKE3 digest for a tracked file.
    pub fn set_file_hash(&mut self, id: i64, content_hash: &str) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE files SET content_hash = ?1 WHERE id = ?2",
            params![content_hash, id],
        )?;
        Ok(changed > 0)
    }

    /// Other tracked (pending or baseline) files with the same size, baselines first and
    /// then oldest id. Candidate list for lazy duplicate detection.
    pub fn active_files_with_size(
        &self,
        size_bytes: u64,
        exclude_id: i64,
    ) -> Result<Vec<FileRow>, StoreError> {
        let sql = format!(
            "SELECT {FILE_ROW_COLUMNS} FROM files
             WHERE size_bytes = ?1 AND id != ?2 AND state IN ('pending', 'baseline')
             ORDER BY CASE state WHEN 'baseline' THEN 0 ELSE 1 END, id"
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt
            .query_map(
                params![size_to_db(size_bytes), exclude_id],
                file_row_from_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn file_by_path(&self, path: &str) -> Result<Option<FileRow>, StoreError> {
        let sql = format!("SELECT {FILE_ROW_COLUMNS} FROM files WHERE path = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query_map(params![path], file_row_from_row)?;
        Ok(rows.next().transpose()?)
    }

    pub fn file_by_id(&self, id: i64) -> Result<Option<FileRow>, StoreError> {
        let sql = format!("SELECT {FILE_ROW_COLUMNS} FROM files WHERE id = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query_map(params![id], file_row_from_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Every tracked file in a folder, in any state, ordered by row id.
    pub fn list_files_in_folder(&self, folder_id: i64) -> Result<Vec<FileRow>, StoreError> {
        let sql = format!("SELECT {FILE_ROW_COLUMNS} FROM files WHERE folder_id = ?1 ORDER BY id");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt
            .query_map(params![folder_id], file_row_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Deletes a tracked file row; any suggestions referencing it cascade away.
    pub fn delete_file(&mut self, id: i64) -> Result<bool, StoreError> {
        let changed = self
            .conn
            .execute("DELETE FROM files WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn pending_count(&self) -> Result<usize, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE state = 'pending'",
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Inbox items newest first, joined with their folder's display name.
    pub fn list_pending_inbox(&self) -> Result<Vec<InboxItem>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT f.id, f.name, f.folder_id, w.name, f.path, f.kind, f.ext, f.size_bytes,
                    f.detected_at_ms, f.modified_at_ms
             FROM files f
             JOIN watched_folders w ON w.id = f.folder_id
             WHERE f.state = 'pending'
             ORDER BY f.detected_at_ms DESC, f.id DESC",
        )?;
        let items = stmt
            .query_map([], |row| {
                let kind: String = row.get(5)?;
                Ok(InboxItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    folder_id: row.get(2)?,
                    folder_name: row.get(3)?,
                    path: row.get(4)?,
                    kind: kind_from_db(&kind),
                    ext: row.get(6)?,
                    size_bytes: size_from_db(row.get(7)?),
                    detected_at_ms: row.get(8)?,
                    modified_at_ms: row.get(9)?,
                    suggestion: None,
                    duplicate: None,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(items)
    }
}
