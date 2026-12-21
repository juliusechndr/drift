use drift_core::WatchedFolder;
use rusqlite::{ErrorCode, Row, params};

use crate::{Store, StoreError};

fn folder_from_row(row: &Row<'_>) -> rusqlite::Result<WatchedFolder> {
    Ok(WatchedFolder {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        added_at_ms: row.get(3)?,
        // The store does not touch the filesystem; the service fills this in.
        missing: false,
    })
}

impl Store {
    /// Records a new watched folder. Returns [`StoreError::AlreadyWatched`] when the same
    /// canonical path is already present.
    pub fn add_watched_folder(
        &mut self,
        path: &str,
        name: &str,
        added_at_ms: i64,
    ) -> Result<WatchedFolder, StoreError> {
        let result = self.conn.execute(
            "INSERT INTO watched_folders (path, name, added_at_ms) VALUES (?1, ?2, ?3)",
            params![path, name, added_at_ms],
        );
        match result {
            Ok(_) => Ok(WatchedFolder {
                id: self.conn.last_insert_rowid(),
                name: name.to_owned(),
                path: path.to_owned(),
                added_at_ms,
                missing: false,
            }),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == ErrorCode::ConstraintViolation =>
            {
                Err(StoreError::AlreadyWatched {
                    path: path.to_owned(),
                })
            }
            Err(err) => Err(StoreError::Sqlite(err)),
        }
    }

    /// All watched folders ordered by display name (case-insensitive for ASCII).
    pub fn list_watched_folders(&self) -> Result<Vec<WatchedFolder>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, path, added_at_ms FROM watched_folders
             ORDER BY name COLLATE NOCASE, id",
        )?;
        let folders = stmt
            .query_map([], folder_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(folders)
    }

    pub fn watched_folder_by_path(&self, path: &str) -> Result<Option<WatchedFolder>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, path, added_at_ms FROM watched_folders WHERE path = ?1",
        )?;
        let mut rows = stmt.query_map(params![path], folder_from_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Deletes a watched folder; its file rows are removed by `ON DELETE CASCADE`.
    /// Returns `false` when no folder had that id.
    pub fn delete_watched_folder(&mut self, id: i64) -> Result<bool, StoreError> {
        let changed = self
            .conn
            .execute("DELETE FROM watched_folders WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }
}
