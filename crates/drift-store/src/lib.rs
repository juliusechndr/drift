//! SQLite-backed state for Drift.
//!
//! The store owns connection setup and the migration runner, plus small repositories for
//! watched folders and files. Suggestions and operations tables exist from schema v2 so
//! the undo journal and rule engine in M2/M3 land on a stable schema.

mod filed;
mod files;
mod folders;
mod operations;
mod rules;

pub use filed::{FiledFileRow, NewFiledFile};
pub use files::{
    BaselineFile, FILE_STATE_BASELINE, FILE_STATE_PENDING, FileMetadata, FileRow, NewFile,
};
pub use operations::{
    OPERATION_DONE, OPERATION_FAILED, OPERATION_KIND_MOVE, OPERATION_KIND_TRASH, OPERATION_PENDING,
    OPERATION_UNDONE, OperationRow,
};

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use thiserror::Error;

/// Schema migrations in application order; index 0 upgrades version 0 -> 1.
const MIGRATIONS: &[&str] = &[
    // 1 — M0 bootstrap.
    "CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;",
    // 2 — M1 watched folders, inbox files, and forward tables for suggestions/operations.
    "CREATE TABLE watched_folders (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        path        TEXT NOT NULL UNIQUE,
        name        TEXT NOT NULL,
        added_at_ms INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE files (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        folder_id      INTEGER NOT NULL REFERENCES watched_folders(id) ON DELETE CASCADE,
        path           TEXT NOT NULL UNIQUE,
        name           TEXT NOT NULL,
        ext            TEXT NOT NULL,
        kind           TEXT NOT NULL,
        size_bytes     INTEGER NOT NULL,
        modified_at_ms INTEGER NOT NULL,
        tokens         TEXT NOT NULL DEFAULT '',
        state          TEXT NOT NULL,
        detected_at_ms INTEGER NOT NULL,
        updated_at_ms  INTEGER NOT NULL
    ) STRICT;

    CREATE INDEX files_folder_state_idx ON files(folder_id, state);
    CREATE INDEX files_state_idx ON files(state);

    CREATE TABLE suggestions (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        file_id         INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        rule_name       TEXT,
        destination_dir TEXT NOT NULL,
        proposed_name   TEXT NOT NULL,
        reason          TEXT,
        status          TEXT NOT NULL,
        created_at_ms   INTEGER NOT NULL,
        resolved_at_ms  INTEGER,
        updated_at_ms   INTEGER
    ) STRICT;

    CREATE INDEX suggestions_file_idx ON suggestions(file_id);

    CREATE TABLE operations (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        kind          TEXT NOT NULL,
        payload       TEXT NOT NULL,
        status        TEXT NOT NULL,
        created_at_ms INTEGER NOT NULL,
        completed_at_ms INTEGER,
        undone_at_ms  INTEGER
    ) STRICT;",
    // 3 — M3: lazy content hashes, filed-copy index for duplicates, trash journal kind.
    "ALTER TABLE files ADD COLUMN content_hash TEXT;

    CREATE INDEX files_size_idx ON files(size_bytes);
    CREATE INDEX files_content_hash_idx ON files(content_hash) WHERE content_hash IS NOT NULL;

    CREATE TABLE filed_files (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        operation_id  INTEGER NOT NULL UNIQUE REFERENCES operations(id) ON DELETE CASCADE,
        path          TEXT NOT NULL,
        original_name TEXT NOT NULL,
        size_bytes    INTEGER NOT NULL,
        content_hash  TEXT,
        filed_at_ms   INTEGER NOT NULL
    ) STRICT;

    CREATE INDEX filed_files_size_idx ON filed_files(size_bytes);",
    // 5 — Rules move from rules.toml into the app database (schema v5).
    "CREATE TABLE rules (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        position      INTEGER NOT NULL,
        name          TEXT NOT NULL COLLATE NOCASE UNIQUE,
        enabled       INTEGER NOT NULL DEFAULT 1,
        ext           TEXT NOT NULL DEFAULT '[]',
        kind          TEXT NOT NULL DEFAULT '[]',
        name_contains TEXT,
        name_regex    TEXT,
        name_glob     TEXT,
        size_min      INTEGER,
        size_max      INTEGER,
        destination   TEXT NOT NULL,
        filename      TEXT,
        created_at_ms INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL
    ) STRICT;

    CREATE INDEX rules_position_idx ON rules(position, id);",
];

/// Schema version this build expects, equal to the number of migrations.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("failed to create database directory `{path}`: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "database schema version {found} is newer than this build supports (max {supported}); refusing to open it"
    )]
    SchemaTooNew { found: u32, supported: u32 },
    #[error("`{path}` is already watched")]
    AlreadyWatched { path: String },
    #[error("a rule named `{name}` already exists")]
    RuleNameTaken { name: String },
}

/// A handle to the state database. Kept on the engine thread; `rusqlite::Connection` is
/// `Send` but not `Sync`.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens the database at `path`, creating parent directories and applying pending migrations.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|source| StoreError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(18))?;
        // WAL lets readers (tests, external tools) inspect the database while the engine
        // writes. The pragma returns the effective mode as a row, hence query_row.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;

        Self::migrate(&mut conn)?;
        Ok(Self { conn })
    }

    fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
        let current: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if current > SCHEMA_VERSION {
            return Err(StoreError::SchemaTooNew {
                found: current,
                supported: SCHEMA_VERSION,
            });
        }

        for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let next = index as u32 + 1;
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", next)?;
            tx.commit()?;
            tracing::info!(version = next, "applied database migration");
        }
        Ok(())
    }

    /// Schema version recorded in the database file.
    pub fn schema_version(&self) -> Result<u32, StoreError> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    /// Raw connection for tests and diagnostics.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Reads a value from the `meta` key/value table.
    pub fn meta_value(&self, key: &str) -> Result<Option<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = stmt.query_map(rusqlite::params![key], |row| row.get(0))?;
        Ok(rows.next().transpose()?)
    }

    /// Writes a value to the `meta` key/value table.
    pub fn set_meta_value(&mut self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn creates_the_database_and_missing_parent_directories() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested/state/drift.db");

        let store = Store::open(&path).unwrap();

        assert!(path.exists());
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn reopening_an_existing_database_is_idempotent() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("drift.db");

        drop(Store::open(&path).unwrap());
        let store = Store::open(&path).unwrap();

        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        let meta_tables: i64 = store
            .connection()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(meta_tables, 1);
    }

    #[test]
    fn creates_the_m1_tables() {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("drift.db")).unwrap();

        for table in [
            "watched_folders",
            "files",
            "suggestions",
            "operations",
            "filed_files",
            "rules",
        ] {
            let count: i64 = store
                .connection()
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "missing table {table}");
        }
    }

    #[test]
    fn refuses_a_database_written_by_a_newer_build() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("drift.db");
        let store = Store::open(&path).unwrap();
        store
            .connection()
            .pragma_update(None, "user_version", 99u32)
            .unwrap();
        drop(store);

        let result = Store::open(&path);

        assert!(matches!(
            result,
            Err(StoreError::SchemaTooNew {
                found: 99,
                supported: SCHEMA_VERSION
            })
        ));
    }
}
