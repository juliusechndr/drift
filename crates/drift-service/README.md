# drift-service

Headless orchestration for Drift: a single `drift-engine` thread owns the SQLite store,
one `notify` watcher (watched folders only), the active rule set loaded from the database, and
every timing check. A second `drift-hash` worker computes lazy BLAKE3 digests off the
engine thread and posts results back to the engine as messages. The native egui desktop app
uses `Library` as its service boundary.

## Watch pipeline

1. **Events** — `notify` reports non-`Access` events. Only direct children of a watched
   root matter; ignored names (`.crdownload`, `.part`, `.tmp`, dotfiles, `~$` lock files,
   `Thumbs.db`, …) never queue. Rule edits are service commands handled by the engine even while paused.
2. **Stability gate** — a new file becomes a candidate due after `settle` (1.2 s by
   default). While it is a candidate, each change event refreshes the snapshot and pushes
   the due time out. When the due check sees the same size + mtime snapshot, the file has
   been quiet for a full settle window and is probed and inserted into the inbox.
3. **Suggestions** — inbox listings evaluate the active rules for every pending item
   (top/first match wins), render destination/filename templates
   with the local date and home directory, and plan a unique target name. Nothing about a
   suggestion is cached in the database, so any rule change refreshes every row.
4. **Inbox** — pending files live in `files` with state `pending`. The engine publishes
   complete inbox snapshots, folder lists, the rules state, history, and counts through
   the `Change` callback.
5. **Reconciliation** — on startup (and on resume from pause) every watched folder is
   diffed against the database. Already-present files were recorded as `baseline` rows
   when the folder was added, so untracked files on disk are arrivals; pending files that
   vanished are forgotten; changed pending files re-enter the gate; baseline edits are
   refreshed silently. Freshly modified arrivals still settle before entering the inbox.
6. **Pause** — pausing drops checks and ignores file events (including while starting
   paused). Resuming reconciles, so files that arrived during the pause appear without
   being lost. Rule edits still update suggestions while paused.
7. **Removal** — a vanished tracked file gets `remove_grace` (500 ms) to reappear (atomic
   saves and browser rename dances) before its row is deleted.

## Rules

Rules live in the `rules` table of `drift.db` and are loaded into a compiled `RuleSet` at
startup. Stored order is evaluation order (top/first match wins); disabling a rule skips
it without deleting it. Rule mutations (`create_rule`, `update_rule`, `delete_rule`,
`move_rule`, `set_rule_enabled`) normalize and path-validate the draft through
`drift-core`, write the store in a transaction, recompile the active set, and publish a
fresh rules state plus refreshed inbox so pending suggestions update immediately.

Startup migration runs once per database: if the `legacy_rules_imported` meta key is not
set, the rules table is empty, and `rules.toml` exists at the legacy path, the engine
imports its rules in descending priority order (declaration order for ties), preserving
matchers and filename/destination templates, then records the meta marker. The old file is
never modified. Import errors become a non-blocking `RulesState.error` warning and the
marker is still recorded so the broken file is not retried forever. Fresh profiles start
with an empty rules table and no starter file.

The engine no longer watches the config directory or hot-reloads `rules.toml`.

## Duplicate detection

When an inbox snapshot is built, each pending row with a non-zero size asks the store for
active (`pending`/`baseline`) files and `filed_files` rows with the same size. With no
candidates nothing is hashed. Otherwise the engine queues one BLAKE3 job per
owner/file-id/size/metadata-stamp through a bounded channel to the `drift-hash` thread.
The worker streams the file in 64 KiB chunks and sends the digest back as
`Message::Hashed`; the engine verifies the row still has the same path, size, and stamp
(`modified_at_ms` for tracked rows, `filed_at_ms` for filed copies), caches the hash
(`files.content_hash` or `filed_files.content_hash`), and republishes the inbox.
Metadata updates clear cached hashes. Candidates are considered in order: baselines,
older pending files, then filed copies; only the newer of two identical pending files is
flagged. Zero-byte files are skipped. Hashing is lazy and cached, so a file is hashed at
most once per content version per process, and the UI never waits on it.

## Filing

- **Approve** evaluates rules fresh, creates missing destination folders (remembering them
  for undo), plans a unique target, journals a `pending` `move` operation carrying the
  source path, target path, created folders, the full file metadata, and the cached hash
  if any, moves with `move_no_replace`, then in one transaction deletes the pending row,
  inserts a `filed_files` record, and marks the operation `done`. Failures before
  confirmation roll the file and folders back, so the journal and inbox stay consistent.
- **Manual filing** (`file_to_folder`) checks the destination is an existing directory
  chosen by the user, keeps the original name as the base (unique-name planning may add
  ` (1)`), and records `rule_name = "Manual"`.
- **Crash recovery** runs at startup: pending moves whose destination exists and source is
  gone are completed (including the `filed_files` record); moves whose source still exists
  and destination is gone are discarded and their empty folders removed; ambiguous cases
  (both or neither present, unreadable payloads) are marked `failed` for inspection.
  Pending trashes whose source is present are discarded; those whose source is gone are
  completed so the row and history agree.

## Trash and undo

`trash_file` checks the pending row and source file, journals a `pending` `trash`
operation with the metadata needed to restore the row, calls `move_to_trash` (the OS
recycle bin via `trash`), and completes the operation by deleting the pending row and
marking it `done` in one transaction. Failures before the OS call remove the journal
entry; a confirmation failure after a successful OS trash tries to restore the file from
the bin and otherwise leaves the pending operation for startup recovery.

`undo_operation` accepts any operation in the `done` state and dispatches on kind:

- **Move:** checks the original folder is still watched and present, the original path is
  free, and the filed file is still at its destination; moves it back with
  `move_no_replace`; atomically marks the operation `undone`, deletes its `filed_files`
  row, and re-inserts the pending row with its original metadata and detection time; then
  removes empty folders the move created. Any failure rolls the filesystem back so the
  operation stays undoable.
- **Trash:** restores the newest item with the same name from the same original parent
  folder out of the recycle bin (Windows and freedesktop Linux; macOS returns a clear
  unsupported error), verifies the file landed at its original path, and atomically marks
  the operation `undone` and re-inserts the pending row. A journal failure puts the file
  back in the trash.

## Rules learned from manual filings

`learn_rule_from_operation` accepts only a `done` `move` whose payload has
`rule_name = "Manual"`. It derives the destination folder from the target path and turns
it into a template (`{{home}}/...` when under the home directory, otherwise an absolute
path with `/` separators), picks a name from the extension (`TXT files`) or kind
(`Image files`) with numeric suffixes on collision, validates a draft through the same
path as UI-created rules, and inserts it at the top of the ordered rules table so it wins.
The engine recompiles and publishes refreshed rules and pending suggestions immediately.

## History

`history` returns up to 100 `operations` rows newest first, parsed into `HistoryEntry`:
moves include destination path/display, rule name (omitted for manual filings), and
timestamps; trashes include the file name and original path. `can_undo` is true only for
`done` operations. History is republished with `Change.history` whenever an operation is
journaled, completed, undone, or recovered.

## IPC-adjacent commands

`Library` covers inbox/folders/rules/pause, `add_folder`, `remove_folder`, rule CRUD (`rules`, `create_rule`, `update_rule`, `delete_rule`, `move_rule`, `set_rule_enabled`),
`approve_file`, `file_to_folder`, `ignore_file`, `trash_file`, `undo_operation`,
`history`, `learn_rule_from_operation`, and `file_path`. It blocks the caller until the
engine replies; dropping it sends a shutdown command and joins the engine thread.
Integration tests in `tests/library.rs` use real temporary folders and real OS events with
shortened timings; one ignored test exercises the real recycle bin and is run explicitly
with `--ignored`.
