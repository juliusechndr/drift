# drift-store

SQLite persistence for Drift, via bundled `rusqlite` (WAL mode, foreign keys on).
`Store::open` creates missing parent directories and applies migrations tracked with
`PRAGMA user_version`. It refuses to open a database written by a newer schema.

## Schema (v2)

- `meta` — key/value scratch table from the M0 bootstrap.
- `watched_folders` — canonical path (unique), display name, added time.
- `files` — one row per tracked path (unique), with folder, name, extension, kind, size,
  modification time, space-joined name tokens, and state: `baseline` (already present when
  the folder was added) or `pending` (in the inbox). Later milestones add their own states.
- `suggestions` and `operations` — forward tables for rule suggestions and the undo
  journal; nothing writes them yet.

## Repositories

- Folders: `add_watched_folder`, `list_watched_folders`, `watched_folder_by_path`,
  `delete_watched_folder` (files cascade). Duplicate paths return
  `StoreError::AlreadyWatched`.
- Files: `insert_baseline_files` (transactional, `INSERT OR IGNORE`), `insert_pending_file`,
  `update_file_metadata`, `update_file_snapshot`, `file_by_path`, `list_files_in_folder`,
  `delete_file`, `pending_count`, and `list_pending_inbox` (newest first, joined with the
  folder name).

The store never touches the filesystem; the service crate fills in `WatchedFolder.missing`
and drives all state transitions.
