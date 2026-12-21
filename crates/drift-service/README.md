# drift-service

Headless orchestration for Drift: a single `drift-engine` thread owns the SQLite store,
one `notify` watcher (watched folders plus the rules directory), the active rule set, and
every timing check. The desktop app is a thin Tauri shell over `Library`.

## Watch pipeline

1. **Events** — `notify` reports non-`Access` events. Only direct children of a watched
   root matter; ignored names (`.crdownload`, `.part`, `.tmp`, dotfiles, `~$` lock files,
   `Thumbs.db`, …) never queue. Events for `rules.toml` schedule a debounced rules reload
   instead (even while paused).
2. **Stability gate** — a new file becomes a candidate due after `settle` (1.2 s by
   default). While it is a candidate, each change event refreshes the snapshot and pushes
   the due time out. When the due check sees the same size + mtime snapshot, the file has
   been quiet for a full settle window and is probed and inserted into the inbox.
3. **Suggestions** — inbox listings evaluate the active rules for every pending item
   (highest priority, declaration order for ties), render destination/filename templates
   with the local date and home directory, and plan a unique target name. Nothing about a
   suggestion is cached in the database, so a rules reload refreshes every row.
4. **Inbox** — pending files live in `files` with state `pending`. The engine publishes
   complete inbox snapshots, folder lists, the rules state, and counts through the `Change`
   callback.
5. **Reconciliation** — on startup (and on resume from pause) every watched folder is
   diffed against the database. Already-present files were recorded as `baseline` rows
   when the folder was added, so untracked files on disk are arrivals; pending files that
   vanished are forgotten; changed pending files re-enter the gate; baseline edits are
   refreshed silently. Freshly modified arrivals still settle before entering the inbox.
6. **Pause** — pausing drops checks and ignores file events (including while starting
   paused). Resuming reconciles, so files that arrived during the pause appear without
   being lost. Rules edits still reload while paused.
7. **Removal** — a vanished tracked file gets `remove_grace` (500 ms) to reappear (atomic
   saves and browser rename dances) before its row is deleted.

## Rules

The engine reads `rules.toml` at startup and whenever its directory reports a change for
that file (250 ms debounce). `RuleSet::parse` performs TOML and semantic validation;
`validate_paths` confirms every destination resolves to an absolute path for the real home
directory. Any error keeps the last known good set and is published as `RulesState.error`;
a missing file is a valid empty set. A successful reload publishes the rules and a fresh
inbox so suggestions update immediately. The rules directory is watched separately from
watched folders; if the user watches the config directory itself, the two share one watch.

## Filing

- **Approve** evaluates rules fresh, creates missing destination folders (remembering them
  for undo), plans a unique target, journals a `pending` `move` operation carrying the
  source path, target path, created folders, and the full file metadata, moves with
  `move_no_replace`, then deletes the pending row and marks the operation `done` in one
  transaction. Failures before confirmation roll the file and folders back, so the journal
  and inbox stay consistent.
- **Crash recovery** runs at startup: pending moves whose destination exists and source is
  gone are completed; moves whose source still exists and destination is gone are discarded
  and their empty folders removed; ambiguous cases (both or neither present, unreadable
  payloads) are marked `failed` for inspection.
- **Undo** checks the operation is a `done` move, the original folder is still watched and
  present, the original path is free, and the filed file is still at its destination; then
  moves it back, atomically marks the operation `undone` and re-inserts the pending row with
  its original metadata and detection time, and removes empty folders the move created.
- **Ignore** deletes the pending row and leaves the file untouched. `file_path` serves
  open/reveal for pending items.

`Library` blocks the caller until the engine replies; dropping it sends a shutdown command
and joins the engine thread. Integration tests in `tests/library.rs` use real temporary
folders and real OS events with shortened timings.
