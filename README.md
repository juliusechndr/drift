# Drift

A calm inbox for the files that pile up on your desktop.

Drift watches the folders where downloads and screenshots accumulate, matches each finished file against your rules, and suggests where it should go. You stay in charge: nothing moves without your keypress, collisions never overwrite anything, and every move or trash can be reviewed and undone.

> **Status: M3 complete — learn & polish.** Rules suggest destinations; `Enter` files them, `e` picks any folder and offers **Always do this** to learn a rule, `Delete` moves a file to the OS recycle bin, and `Ctrl+Z` or the new **History** tab reverses moves and trashes. Byte-identical files are flagged by lazy BLAKE3 hashing, and a **Launch at login** switch lives under Folders. See [Roadmap](#roadmap) for what comes next.

## What works today

- **Tray app + global hotkey.** `Ctrl+Shift+Space` (`⌘⇧Space` on macOS) toggles the palette near the top of the monitor under the cursor. Left-clicking the tray icon toggles it on Windows/macOS; the tray menu has _Open Drift_, _Pause watching_ / _Resume watching_, a checkable _Launch at login_ item, and _Quit Drift_ (Linux trays expose only the menu). The tray tooltip shows the inbox count: `Drift — 3 to review`, or `Drift — paused · 3 to review`.
- **Watched folders.** First run offers **Add folder…** with the native picker. Existing files become a silent baseline; only new arrivals are collected. The **Folders** tab lists watched folders with paths, a _Not found_ chip if a folder disappeared, add, remove, and a **Launch at login** switch. Watching is non-recursive (direct children only).
- **Stability gate.** A file is analyzed only once its size and modification time stay unchanged for 1.2 s. Partial downloads (`.crdownload`, `.part`, `.partial`, `.download`, `.opdownload`, `.filepart`, `.tmp`, `.temp`, `.!ut`, `.!qb`, `.bc!`, `.aria2`), dotfiles, `~$` Office lock files, `Thumbs.db`, and `desktop.ini` are never queued.
- **Metadata.** Name, lowercased extension, kind, size, modification time, and name tokens (`Q3 Invoice (Final).pdf` → `q3 invoice final`). Kinds are extension-first (so `.docx` is a document) with magic-byte fallback via `infer` for extensionless or unknown files.
- **Suggestions from `rules.toml`.** Each inbox row shows its current best match: the destination (`~/Documents/Finance/2026`), the rule name, and whether the file will be renamed. Rules are compiled, validated, and hot-reloaded with last-known-good fallback. A first-run starter file with four example rules is written automatically.
- **Lazy duplicate detection.** When another tracked file (pending or baseline) or a previously filed copy has the same size, a background worker streams BLAKE3 over the candidates. If the bytes match, the newer pending row gets a blue `Same as name` chip (violet for a filed copy) with the full path on hover. Nothing is hashed until a same-size peer exists, digests are cached in SQLite, zero-byte files are skipped, and detection never blocks the UI or moves anything by itself.
- **Manual destination picker.** Press `e` (or double-click a row with `No rule`) to choose any folder in the native picker. Drift files the item there with its original name (adding ` (1)` if needed), journals the move, and shows it in the history.
- **"Always do this" rules.** After a manual filing, the success notice offers an **Always do this** button. It appends a rule to `rules.toml` matching that file's extension (or kind, when there is no extension) to the chosen folder, names it like `TXT files` (or `TXT files 2`), and gives it a priority 10 above the current highest rule so it wins. The combined file is validated before an atomic write, then reloaded immediately.
- **Trash with undo.** `Delete` moves the selected pending file to the OS recycle bin / trash and leaves a reversible journal entry. `Ctrl+Z` or the History tab's Undo restores the file to its original folder and returns it to the inbox with its original detection time and metadata. Restoration from the recycle bin is implemented on Windows and freedesktop Linux; macOS can trash but cannot programmatically restore (see [Known limits](#known-limits-m3)).
- **Keyboard-first inbox.** `↑`/`↓` or `j`/`k` select, `Enter` (or double-click) files under the suggestion, `e` opens the destination picker, `Delete` moves to the Trash, `i` ignores (leaving the file in place), `o` opens, `r` reveals in the file manager, `Ctrl+Z` (`⌘Z`) undoes the last move or trash from this session, `1`–`4` switch tabs, and `Esc` closes. A strip under the list always shows the inbox keys and a tooltip on each tab names its digit.
- **Safe filing.** Approving creates destination folders as needed, renames via `filename` templates when configured, and picks a unique `name (1).ext` instead of overwriting anything. Same-volume moves are a rename; cross-volume moves copy to a temp file beside the destination, flush, check the size, rename into place, and only then remove the source. The same no-replace move is used for manual destinations and undo.
- **Journaled operations with undo.** Every move and trash is written to the `operations` table before the file is touched and confirmed in one SQLite transaction together with removing the inbox row. Move confirmations also record the filed copy in `filed_files` (with its hash when known) so later arrivals can be recognized as duplicates. Undo restores the original file, re-inserts the pending row with its original metadata, drops the filed-copy record, and removes empty destination folders the move created. Interrupted moves and trashes are recovered at startup; ambiguous ones are marked `failed` for inspection.
- **History tab.** Lists the 100 most recent moves and trashes, newest first, with the file name, destination (or "Moved to the Trash"), rule name when a rule chose the destination, relative time, and status chips for undone, failed, or in-progress entries. Each completed entry has an **Undo** button that works across restarts, not just this session; the session's `Ctrl+Z` stack remains alongside it.
- **Rules tab.** Lists the active rules in evaluation order with priority, matcher summary, and destination templates; shows load errors while noting that the previous rules are still active; and offers **Reload**, **Reveal**, and **Edit rules.toml**. A small alert dot on the tab appears when the file needs attention.
- **Launch at login.** The switch under **Folders** and the tray's checkable _Launch at login_ item call the same autostart plugin, stay in sync, and reflect the real OS registration. If the OS refuses the change, the switch and check mark snap back and an error notice explains why.
- **Pause is real.** Pausing drops queued checks and ignores file events, including when starting paused. Resuming reconciles, so files that arrived during the pause appear without being lost. Rules still reload while paused.
- **Offline reconciliation.** On startup/resume, every folder is diffed against the database: files that arrived while Drift was closed enter the inbox (after settling if just written), vanished pending files are forgotten, changed pending files re-enter the gate, and baseline edits are absorbed silently. Pending files and their ids survive restarts.
- **Single instance, defensive config, rolling logs** as in M0–M2.

## Getting started

Prerequisites:

- Rust stable (1.90 or newer; required by the global-shortcut plugin) and Cargo.
- Node.js 22.12 or newer (CI uses 24) with npm.
- **Linux only**: WebKitGTK 4.1, GTK 3, AppIndicator, and friends. On Ubuntu 24.04:

  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
    librsvg2-dev libxdo-dev libssl-dev libgtk-3-dev patchelf
  ```

- **Windows**: the MSVC build tools are recommended. A MinGW-w64 GNU toolchain
  (`stable-x86_64-pc-windows-gnu`, with `gcc` and `windres` on `PATH`) also builds and
  runs the app, which is how it was developed on the machine that had no MSVC linker.

```sh
cd apps/desktop
npm install
npm run tauri dev      # run with hot reload
npm run tauri build    # produce installers under target/release/bundle/
```

`npm run tauri build -- --no-bundle` builds the release executable without packaging it.

> Use the Tauri CLI commands above for runnable builds. A plain `cargo build` does not enable the `custom-protocol` feature that Tauri 2 uses to embed the frontend, so it produces a development binary that tries to load `http://localhost:1420` and shows a "connection refused" page without `npm run dev` running. Cargo commands such as `cargo test` and `cargo clippy` are unaffected.

## Using Drift

- Toggle the palette with the hotkey or a left-click on the tray icon. `Esc`, a click outside, or `Esc Close` dismisses it.
- The header has four tabs: **Inbox** (with pending count), **Folders** (with watched count), **Rules** (with an alert dot if the rules file has a problem), and **History**. A status pill shows `N to review`, `Watching N folders`, `Paused`, `No folders watched`, or `Tray only`. Press `1`, `2`, `3`, or `4` to switch tabs.
- **Inbox keys:** `↑`/`k` and `↓`/`j` move the selection, `Enter` files the selected item under its suggestion, `e` opens the destination picker, `Delete` moves it to the Trash, `i` ignores it (the file stays where it is on disk), `o` opens it, `r` reveals it in the file manager, `Ctrl+Z`/`⌘Z` undoes the last move or trash made in this session, and `Esc` closes the palette. Double-clicking a row files it when it has a suggestion, or opens the destination picker when it shows `No rule`.
- **If no rule matches:** the row shows an amber `No rule` pill. `Enter` explains that in a notice and points to `e`; `e` or double-click lets you choose a folder directly.
- **Manual filing + Always do this:** after choosing a destination, the success notice shows where the file went with an **Always do this** button. Clicking it adds and activates a rule for that extension or kind; the notice then names the new rule and folder. The rule is also visible in the Rules tab and can be edited or removed in `rules.toml`. Cancelling the folder dialog leaves the item untouched.
- **After filing:** a success notice shows the destination (and the new name if a filename template or collision suffix applied). The move joins the session's undo stack; undo works from any tab as long as the palette remains open.
- **Trash:** `Delete` moves the file to the OS recycle bin and shows a notice. The removed row disappears immediately; the history entry has a trash-can icon. `Ctrl+Z` (or **Undo** in History) brings the file back from the Trash and returns it to the inbox.
- **Duplicates:** a blue `Same as name` chip means the file is byte-identical to a tracked file in a watched folder (baseline or pending); a violet chip means it matches a previously filed copy. The chip's tooltip shows that file's full path. Between two identical pending files, only the newer one is flagged as a duplicate of the older/baseline; identical earlier files are still usable normally. Hashing happens in the background, so a chip can appear a moment after a row does.
- **Undo checks:** undo refuses with a clear message if the original path is occupied again, the filed file is no longer at its destination, the original folder is missing or no longer watched, the trashed item is no longer in the recycle bin, or the operation is no longer available.
- **Folders tab:** **Add folder…**, **Remove** (also forgets that folder's pending items), `Not found` for missing directories, and the **Launch at login** switch.
- **History tab:** every move and trash, newest first, up to 100 entries. Done rows show an **Undo** button; undone, failed, and in-progress rows are marked with chips. A move names the rule that chose its destination, or just shows the destination for manual filings; a trash with no destination is described in words.
- **Rules tab:** **Reload** forces an immediate re-read (saving the file already hot-reloads after a 250 ms pause), **Reveal** shows the file in the file manager, and **Edit rules.toml** opens it in the default editor (creating the starter file first if needed).

### rules.toml

Stored in the config directory next to `settings.json` (`%APPDATA%\Drift\rules.toml` on Windows). A missing file means "no rules". The app creates a commented starter with four rules on first run:

```toml
[[rules]]
name = "Invoices"
priority = 100
match = { ext = ["pdf"], name_regex = "(?i)invoice|receipt" }
destination = "{{home}}/Documents/Finance/{{year}}"

[[rules]]
name = "Screenshots"
priority = 50
match = { kind = ["image"], name_glob = "Screen*shot*" }
# filename = "{{stem}} - {{rule}}.{{ext}}"   # optional rename
destination = "{{home}}/Pictures/Screenshots"
```

**Fields**

| Field | Required | Meaning |
| ----- | -------- | ------- |
| `name` | yes | Unique (case-insensitively), non-empty, no path separators or control characters. Shown in the palette. |
| `priority` | no | Integer, default `0`. Higher wins. Ties go to the rule declared first in the file. |
| `match` | yes | Inline table or `[rules.match]` sub-table with at least one matcher; everything listed must apply (AND). |
| `destination` | yes | Absolute path or a template starting with `{{home}}` (or a drive/root prefix). `/` separators are converted for Windows. |
| `filename` | no | Template for the name at the destination. Omit to keep the original name. Must not contain `/` or `\`. If a template renders empty, the original name is kept. |

**Matchers**

| Matcher | Example | Semantics |
| ------- | ------- | --------- |
| `ext` | `["pdf", "docx"]` | Any listed extension, case-insensitive, leading dot optional; single extensions only. |
| `kind` | `["image", "archive"]` | Any of `image`, `document`, `archive`, `installer`, `audio`, `video`, `code`, `other`. |
| `name_regex` | `"(?i)invoice\|receipt"` | Rust `regex` expression tested against the whole file name (extension included). No lookaround or backreferences. |
| `name_glob` | `"Screen*shot*"` | Case-insensitive glob against the whole file name. |
| `size_min` / `size_max` | `"500 KB"`, `"2 GB"` | Inclusive bounds. Plain integers are bytes; strings accept `B`, `KB`, `MB`, `GB`, `TB` (1024-based, decimals allowed like `"1.5 MB"`). |

**Templates**

| Placeholder | `destination` | `filename` | Value |
| ----------- | :-----------: | :--------: | ----- |
| `{{home}}` | yes | no | Current user's home directory. |
| `{{year}}`, `{{month}}`, `{{day}}` | yes | yes | Local date at evaluation time (`2026`, `12`, `21`). |
| `{{stem}}` | no | yes | Original file stem (`archive.tar` for `archive.tar.gz`). |
| `{{ext}}` | no | yes | Lowercased original extension without dot (empty if none). |
| `{{rule}}` | no | yes | The rule's `name`. |

Unknown fields, unknown placeholders or kinds, invalid regex/glob, bad sizes, relative destinations, duplicate names, and empty `match` tables are rejected with an error naming the rule. Saving a broken file shows the error in the Rules tab with a dot on the tab, keeps the previous rules active, and clears the error automatically once the file is valid again. Deleting `rules.toml` switches to an empty rule set.

**Rules learned with "Always do this"** are appended as ordinary `[[rules]]` entries. A `notes.txt` filed to `~/Notes` becomes:

```toml
[[rules]]
name = "TXT files"
priority = 10
match = { ext = ["txt"] }
destination = "{{home}}/Notes"
```

The destination is written as `{{home}}/...` when the chosen folder is inside your home directory, otherwise as an absolute path with `/` separators. The rule matches every file with that extension (or that kind, for extensionless files, e.g. `Image files`), so it can affect more files than the one you filed; edit `rules.toml` to narrow it. Each learned rule gets a priority 10 above the highest rule in the active set (at least 10), so it wins ties and old rules until you change it. Names are numbered (`TXT files 2`) when the base name is taken. The rule is only appended when the existing file plus the new block parses and validates; a broken existing file, or a destination path containing template braces, produces an error notice and no change.

### settings.json

Stored in the config directory (`%APPDATA%\Drift\settings.json` on Windows):

```json
{
  "hotkey": "CommandOrControl+Shift+Space",
  "paused": false
}
```

| Field    | Meaning |
| -------- | ------- |
| `hotkey` | Global shortcut in Tauri accelerator syntax: modifiers (`CommandOrControl`, `Ctrl`, `Alt`, `Shift`, `Super`) joined with `+` to a key name (`Space`, `D`, …), no spaces. **Changing it requires restarting Drift.** |
| `paused` | Set by the tray menu; preserved across restarts. |

Blank, whitespace-padded, or unusable hotkeys fall back to the default. A file that is not valid JSON is renamed to `settings.json.invalid` and defaults are used. If the OS refuses the shortcut (already in use, or Wayland), the app starts tray-only and the palette says "Tray only".

Launch at login is stored by the OS (Windows `Run` registry entry, macOS Launch Agent, Linux XDG autostart entry), not in `settings.json`. Drift reads the real OS state at startup.

## How it's put together

| Path | What it does |
| ---- | ------------ |
| `crates/drift-core` | Pure domain types and rules: `Settings`, `AppStatus`, `WatchedFolder`, `InboxItem`, `SuggestionView`, `DuplicateView`, `FiledFile`, `TrashedFile`, `HistoryEntry`, `RuleSet`, `RulesState`, `FileKind`, tokenizing, ignored-name rules, template parsing/rendering, validation, evaluation, and the starter `rules.toml`. No Tauri, SQLite, or OS APIs. |
| `crates/drift-platform` | OS-facing helpers: per-user directories, atomic settings and text writes, file probing (`infer` magic fallback), streaming BLAKE3 hashing, recycle-bin move/restore (`trash`), and filesystem operations — unique collision planning, no-replace moves with cross-volume copy fallback, missing/empty directory helpers. |
| `crates/drift-store` | SQLite via bundled `rusqlite` (WAL, foreign keys, `user_version` migrations to v3, refuses newer schemas). Tables: `watched_folders`, `files` (baseline/pending rows with tokens and lazy `content_hash`), `suggestions` (forward table), `operations` (journal: `pending` → `done` / `undone` / `failed`, kinds `move` and `trash`), and `filed_files` (one record per filed copy: path, original name, size, lazy hash, filing time, operation id). |
| `crates/drift-service` | The `drift-engine` thread plus one `drift-hash` worker: owns the store, the `notify` watcher (watched folders plus the rules directory), rules loading, the stability gate, suggestions, duplicate detection, approve/manual-file/ignore/trash/open, generic undo, rule learning, history, crash recovery, and reconciliation. Exposes `Library`. See [its README](crates/drift-service/README.md). |
| `apps/desktop` | Svelte 5 + TypeScript + Vite frontend with four tabs (Inbox, Folders, Rules, History), keyboard-first inbox, duplicate chips, action strip, notices with follow-up actions, and the autostart switch. `src-tauri` is the thin Tauri v2 shell: tray with checkable launch item, hotkey, single instance, dialog + opener + autostart plugins, logging, state, IPC commands. |
| `.github/workflows/ci.yml` | Matrix CI on Ubuntu 24.04, Windows, and macOS. |

**Pipeline.** `notify` events for direct children of watched folders → ignored names dropped → new paths become candidates due after `settle` (change events debounce the deadline) → when the due check sees an unchanged size+mtime snapshot, `probe_file` extracts metadata and the row is inserted as `pending` → the engine pushes a fresh inbox snapshot with each item's current suggestion, duplicate match, and lazily queues any needed hashes → the Tauri layer updates cached counts and the tray tooltip, emits `inbox-changed` / `history-changed` / `status-changed`, and the palette re-renders. Deleting a pending file starts a short `remove_grace` timer before the row is forgotten, so atomic replaces don't flicker.

**Duplicate detection.** When the inbox is snapshotted, each pending row with a non-zero size asks the store for active (pending/baseline) files and filed copies with the same size. If there are none, nothing happens. Otherwise the engine queues at most one BLAKE3 job per owner/id/size/metadata stamp for the row and every candidate whose hash is not cached; the `drift-hash` thread streams each file and posts the digest back. The engine verifies the row still matches the job (path, size, stamp), caches the hash, and republishes the inbox. A row is flagged only when its digest equals a candidate's: baselines (any), older pending files, then filed copies, in that order. Each candidate is queued at most once per owner/id/size/metadata stamp; hash errors are logged and left uncached, retried only if the file's metadata changes.

**Approving or manually filing a file.** Evaluate rules (approve only) → create missing destination folders (recorded for undo) → pick a unique target name → journal a `pending` `move` operation with every field needed to finish or reverse it, including the pending row's cached hash if known → move with `move_no_replace` → in one transaction delete the pending row, insert the `filed_files` record, and mark the operation `done` → publish inbox + history. A manual filing skips rule evaluation, accepts only an existing destination folder, uses the original name as the base, and records the rule name `Manual`. A failure before confirmation rolls the file and folders back so the journal and inbox agree. On startup, pending moves are reconciled against the filesystem: destination present + source gone means finish it (and record the filed copy); source present + destination gone means discard it and clean up empty folders; anything ambiguous becomes `failed`.

**Trash.** `Delete` checks the file is still present, journals a `pending` `trash` operation with the pending row's metadata, and calls the OS recycle bin via the `trash` crate. On success one transaction deletes the pending row and marks the operation `done`. If trashing fails, the journal entry is removed and the item stays pending. If confirmation fails after the trash call, Drift tries to restore the file from the bin and remove the journal entry; otherwise startup recovery finishes the operation. Undo locates the newest matching trashed item (same name and original parent folder), restores it, checks it landed at the original path, then atomically marks the operation `undone` and re-inserts the pending row.

**Undo (moves and trash).** `undo_operation` accepts any operation id in the `done` state. A move must still have its file at the destination, a free original path, and a watched, present original folder; the file moves back with `move_no_replace`, then one transaction marks the operation `undone`, deletes its `filed_files` row, and re-inserts the pending inbox row with the original metadata and detection time; empty folders the move created are removed. A trash uses the recycle-bin restore path, then the same transaction (without a filed record). Any failure rolls the filesystem back to where it was so the operation remains undoable. Both the History Undo button and the session `Ctrl+Z` stack call this command.

**Rules loading and learning.** The engine watches the config directory non-recursively and treats events for `rules.toml` as a 250 ms-debounced reload (even while paused). `RuleSet::parse` reports TOML and validation errors; `validate_paths` checks that every destination resolves to an absolute path for the real home directory. A reload that fails keeps the last good `RuleSet` and publishes only the error; a successful reload publishes the new rules and a refreshed inbox so suggestions change immediately. The starter file is written at startup before the engine starts watching, using a temp file + rename. "Always do this" builds a new rule block from the manual operation's payload (extension or kind, destination folder converted to a template), validates the existing file plus the block, writes it atomically, and reloads immediately.

**M3 IPC contract** (desktop → Tauri):

| Kind | Name | Payload / args | Purpose |
| ---- | ---- | -------------- | ------- |
| Command | `get_status` | → `AppStatus` | Paused, hotkey, counts, hotkey-registered, and `autostartEnabled`. |
| Command | `get_inbox` | → `InboxItem[]` | Pending items with suggestions and duplicate matches. |
| Command | `get_watched_folders` | → `WatchedFolder[]` | Watched folders and missing flags. |
| Command | `add_watch_folder` / `remove_watch_folder` | `{ path }` / `{ id }` | Manage watched folders. |
| Command | `set_paused` | `{ paused }` | Persist and apply pause/resume. |
| Command | `get_rules` | → `RulesState` | Active rules in evaluation order plus the last load error. |
| Command | `reload_rules` | — | Force an immediate re-read of `rules.toml`. |
| Command | `approve_file` | `{ id }` → `FiledFile` | File a pending item under its suggestion. |
| Command | `file_to_folder` | `{ id, destination }` → `FiledFile` | Manually file a pending item to a chosen folder. |
| Command | `ignore_file` | `{ id }` | Drop a pending item; the file stays on disk. |
| Command | `trash_file` | `{ id }` → `TrashedFile` | Move a pending item to the OS recycle bin. |
| Command | `undo_operation` | `{ operationId }` | Reverse a completed move or trash (replaces M2 `undo_move`). |
| Command | `get_history` | → `HistoryEntry[]` | Latest 100 journal entries, newest first. |
| Command | `learn_rule_from_operation` | `{ operationId }` → rule name | Append a rule for a manual filing to `rules.toml`. |
| Command | `set_autostart` | `{ enabled }` | Register or remove Drift from the OS login items. |
| Command | `open_inbox_file` / `reveal_inbox_file` | `{ id }` | Open or reveal a pending item via the opener plugin (Rust-side only). |
| Command | `open_rules_file` / `reveal_rules_file` | — | Open `rules.toml` in the default editor or show it in the file manager, creating the starter if needed. |
| Command | `hide_palette` / `set_modal_open` | — / `{ open }` | Hide the palette; suppress click-away hiding while a native dialog is open. |
| Event | `palette-shown` | — | Palette became visible; reset the view and refresh. |
| Event | `status-changed` | `AppStatus` | Counts, pause state, hotkey state, or autostart changed. |
| Event | `inbox-changed` | `InboxItem[]` | A complete fresh inbox snapshot (including duplicate matches). |
| Event | `folders-changed` | `WatchedFolder[]` | A complete folder list. |
| Event | `rules-changed` | `RulesState` | Rules reloaded or their error changed. |
| Event | `history-changed` | `HistoryEntry[]` | A move, trash, or undo changed the journal. |

**Testing.** 81 tests pass across the workspace (one additional real-recycle-bin test is ignored by default). `drift-core`: rule parsing/validation errors, matcher semantics, priority and declaration-order tie-breaking, template rendering and fallbacks, size parsing/formatting, starter rules, file kinds/tokens/ignored names, settings, status, inbox/history/trash DTO serialization. `drift-platform`: settings recovery, paths, probing, streaming BLAKE3 hashing, unique-name planning, no-replace moves, copy fallback, atomic text writes, missing/empty directory helpers. `drift-store`: migrations to v3, repositories, operation journal transitions, filed-copy records and hash caching/invalidation, history listing. `drift-service`: 4 unit tests for learned-rule rendering/escaping and destination templates, plus 12 headless integration tests against real temporary folders and OS events covering the M1/M2 guarantees and M3's lazy duplicate detection (watched baseline and filed copies, same-size-different-bytes negatives), manual filing plus "Always do this" numbering/priority/winning suggestions, history entries, undo of rule/manual moves, and invalid manual destinations. The ignored test (`cargo test -p drift-service --test library -- --ignored`) moves a real file to the OS recycle bin on Windows and restores it twice via undo. `drift-desktop` covers shortcut parsing and palette placement math; autostart and the Tauri event wiring are compile-checked and smoke-tested in the running app.

## Where data lives

| Kind | Windows | macOS | Linux |
| ---- | ------- | ----- | ----- |
| Config (`settings.json`, `rules.toml`) | `%APPDATA%\Drift` | `~/Library/Application Support/Drift` | `$XDG_CONFIG_HOME/drift` or `~/.config/drift` |
| Data (`drift.db`, logs) | `%LOCALAPPDATA%\Drift` | `~/Library/Application Support/Drift` | `$XDG_DATA_HOME/drift` or `~/.local/share/drift` |
| Cache (regenerable) | `%LOCALAPPDATA%\Drift` | `~/Library/Caches/Drift` | `$XDG_CACHE_HOME/drift` or `~/.cache/drift` |

Logs are daily files named `drift.YYYY-MM-DD.log` in `<data>/logs`, with the newest seven kept. Set `RUST_LOG` to change verbosity (for example `RUST_LOG=debug`).

## Development

```sh
# Frontend (apps/desktop)
npm run check          # svelte-check
npm run build          # emits apps/desktop/dist, which the desktop crate embeds

# Rust (repository root)
cargo fmt --all
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# Optional, touches the real recycle bin:
cargo test -p drift-service --test library -- --ignored
```

The frontend must be built before any Cargo command that compiles `drift-desktop`, because `tauri::generate_context!` embeds `apps/desktop/dist` at compile time. The CI workflow does this in that order.

## Roadmap

| Milestone | Scope |
| --------- | ----- |
| **M0 — Skeleton** (done) | Workspace, Tauri + Svelte shell, tray, global hotkey, palette overlay, single instance, settings, SQLite bootstrap, logs, three-OS CI. |
| **M1 — Watch & list** (done) | Folder management, debounced watcher with a file-stability gate, metadata extraction, schema for watched folders/files/suggestions/operations, live-updating inbox, startup reconciliation, pause honored with reconcile on resume. |
| **M2 — Suggest & file** (done) | `rules.toml` loader with validation, hot reload, and last-known-good fallback; rule evaluation with templates; unique destination planning without overwrites; approve/ignore/open/reveal; journaled moves with crash recovery and session undo; Rules view; tray tooltip count. |
| **M3 — Learn & polish** (done) | Lazy BLAKE3 duplicate detection, trash via the OS recycle bin with undo, history view, manual destination picker, "Always do this" rule creation, autostart toggle, complete keymap. |
| **M4 — Platform hardening** | macOS and Linux builds, Wayland fallback guidance, packaging, installers, README for end users. |

## Known limits (M3)

- Watching is **non-recursive**: only direct children of a watched folder are tracked.
- **Duplicate detection is lazy and size-gated.** A file is only hashed when another tracked or filed file shares its size, so renamed same-bytes copies are found but files with different sizes never match (impossible for identical bytes anyway, so only hash-cache timing differs). Zero-byte files are skipped as duplicate noise. Hashes are cached; a metadata change (size or modification time) clears the cache, but a silent same-size, same-mtime content rewrite can keep a stale hash. Very large same-size candidates are hashed sequentially on one background worker and do not block the UI. Duplicate chips are informational and never block filing, trashing, or ignoring.
- **macOS cannot restore from the Trash.** Trashing works through the OS on all three platforms, but the `trash` crate only supports programmatic listing/restoring on Windows and freedesktop Linux. On macOS a trashed entry still appears in History with an Undo button, and clicking it returns a clear "restoring from the Recycle Bin is not supported on this platform" message; use Finder's **Put Back**. On Windows and freedesktop Linux, undo restores the newest trashed item with the same name from the same parent folder.
- **"Always do this" rules are broad.** They match every file with that extension (or kind) to the chosen folder and take priority above all existing rules (highest + 10). They can be narrowed or removed in `rules.toml`. Learning fails with a notice when `rules.toml` is currently invalid or the chosen folder path contains template braces; the manual move itself still succeeds.
- **History is capped at 100 entries** and has no search, filtering, or clear button. Startup recovery simplifies interrupted trash operations: if the source file is gone, the pending operation is marked done; if it is still present, the journal entry is discarded.
- **Undo is not a backup.** Moves refuse when the destination file is missing or the original path is occupied. Undoing several moves that shared a newly created parent folder can leave that empty parent behind, as in M2. Trash undo restores a file from the recycle bin; if the user emptied the bin, undo reports that the item was not found.
- **Launch at login registers the executable that is running.** A dev build registers the dev binary path; moving the app after enabling it requires toggling the switch off and back on so the OS entry points at the new location.
- **Undo from `Ctrl+Z` is session-scoped**, but the History tab's Undo button works for any completed entry still in the journal, across restarts.
- Hotkey changes need an app restart.
- Existing files at add time are a silent baseline: edits to them are not queued, though they remain duplicate candidates. Deleting one and later creating a new file with that name counts as a new arrival. Replacing a baseline file by rename inside the grace period keeps it baseline.
- A file that keeps growing forever (no temp extension) stays in the gate and never reaches the inbox.
- Opening `rules.toml` with **Edit rules.toml** relies on the OS having a default program for `.toml`; if none is configured, use **Reveal** and open it manually.
- On Wayland there is no generic global-hotkey API for apps; Drift runs tray-only there. Linux tray implementations (AppIndicator) expose only the menu, so use _Open Drift_.
- A transparent, frameless overlay needs a compositor on Linux.
- macOS and Linux runtime behavior has not been smoke-tested on real hardware yet; CI covers compile, lint, and headless tests on all three platforms once the repository is pushed. The real recycle-bin test is Windows-only and ignored in CI.

## License

[MIT](LICENSE)
