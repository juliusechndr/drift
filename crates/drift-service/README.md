# drift-service

Headless orchestration for Drift: a single `drift-engine` thread owns the SQLite store,
one `notify` watcher for all watched folders, and every timing check. The desktop app is a
thin Tauri shell over `Library`.

## Pipeline

1. **Events** — `notify` reports non-`Access` events. Only direct children of a watched
   root matter; ignored names (`.crdownload`, `.part`, `.tmp`, dotfiles, `~$` lock files,
   `Thumbs.db`, …) never queue.
2. **Stability gate** — a new file becomes a candidate due after `settle` (1.2 s by
   default). While it is a candidate, each change event refreshes the snapshot and pushes
   the due time out. When the due check sees the same size + mtime snapshot, the file has
   been quiet for a full settle window and is probed and inserted into the inbox.
3. **Inbox** — pending files live in `files` with state `pending`. The engine publishes
   complete inbox snapshots, folder lists, and counts through the `Change` callback.
4. **Reconciliation** — on startup (and on resume from pause) every watched folder is
   diffed against the database. Already-present files were recorded as `baseline` rows
   when the folder was added, so untracked files on disk are arrivals; pending files that
   vanished are forgotten; changed pending files re-enter the gate; baseline edits are
   refreshed silently. Freshly modified arrivals still settle before entering the inbox.
5. **Pause** — pausing drops checks and ignores events (including while starting paused).
   Resuming reconciles, so files that arrived during the pause appear without being lost.
6. **Removal** — a vanished tracked file gets `remove_grace` (500 ms) to reappear (atomic
   saves and browser rename dances) before its row is deleted.

Folders are watched non-recursively: only files dropped directly into a watched folder
are tracked. Existing files at add time are recorded as a baseline and left out of the
inbox.

`Library` blocks the caller until the engine replies; dropping it sends a shutdown
command and joins the engine thread. Integration tests in `tests/library.rs` use real
temporary folders and real OS events with shortened timings.
