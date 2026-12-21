# Drift

A calm inbox for the files that pile up on your desktop.

Drift watches the folders where downloads and screenshots accumulate, matches each finished file against your rules, and suggests where it should go. You stay in charge: nothing moves without your keypress, collisions never overwrite anything, and every move can be undone.

> **Status: M2 complete — suggest & file.** New files show up with a rule-based suggestion; `Enter` files them, `i` ignores, `o` opens, `r` reveals, and `Ctrl+Z` undoes a filed move. Rules live in `rules.toml` and hot-reload. See [Roadmap](#roadmap) for what comes next.

## What works today

- **Tray app + global hotkey.** `Ctrl+Shift+Space` (`⌘⇧Space` on macOS) toggles the palette near the top of the monitor under the cursor. Left-clicking the tray icon toggles it on Windows/macOS; the tray menu has _Open Drift_, _Pause watching_ / _Resume watching_, and _Quit Drift_ (Linux trays expose only the menu). The tray tooltip shows the inbox count: `Drift — 3 to review`, or `Drift — paused · 3 to review`.
- **Watched folders.** First run offers **Add folder…** with the native picker. Existing files become a silent baseline; only new arrivals are collected. The **Folders** tab lists watched folders with paths, a _Not found_ chip if a folder disappeared, add, and remove. Watching is non-recursive (direct children only).
- **Stability gate.** A file is analyzed only once its size and modification time stay unchanged for 1.2 s. Partial downloads (`.crdownload`, `.part`, `.partial`, `.download`, `.opdownload`, `.filepart`, `.tmp`, `.temp`, `.!ut`, `.!qb`, `.bc!`, `.aria2`), dotfiles, `~$` Office lock files, `Thumbs.db`, and `desktop.ini` are never queued.
- **Metadata.** Name, lowercased extension, kind, size, modification time, and name tokens (`Q3 Invoice (Final).pdf` → `q3 invoice final`). Kinds are extension-first (so `.docx` is a document) with magic-byte fallback via `infer` for extensionless or unknown files.
- **Suggestions from `rules.toml`.** Each inbox row shows its current best match: the destination (`~/Documents/Finance/2026`), the rule name, and whether the file will be renamed. Rules are compiled, validated, and hot-reloaded with last-known-good fallback. A first-run starter file with four example rules is written automatically.
- **Keyboard-first inbox.** `↑`/`↓` or `j`/`k` select, `Enter` (or double-click) files, `i` ignores, `o` opens, `r` reveals in the file manager, `Ctrl+Z` (`⌘Z`) undoes the last filed move, `Esc` closes. A strip under the list always shows these keys.
- **Safe filing.** Approving creates destination folders as needed, renames via `filename` templates when configured, and picks a unique `name (1).ext` instead of overwriting anything. Same-volume moves are a rename; cross-volume moves copy to a temp file beside the destination, flush, check the size, rename into place, and only then remove the source.
- **Journaled moves with undo.** Every move is written to the `operations` table before the file is touched and confirmed in one SQLite transaction together with removing the inbox row. Undo restores the original file, puts the item back in the inbox with its original detection time, and removes empty destination folders the move created. Interrupted moves are recovered at the next startup; ambiguous ones are marked `failed` for inspection.
- **Rules tab.** Lists the active rules in evaluation order with priority, matcher summary, and destination templates; shows load errors while noting that the previous rules are still active; and offers **Reload**, **Reveal**, and **Edit rules.toml**. A small alert dot on the tab appears when the file needs attention.
- **Pause is real.** Pausing drops queued checks and ignores file events, including when starting paused. Resuming reconciles, so files that arrived during the pause appear without being lost. Rules still reload while paused.
- **Offline reconciliation.** On startup/resume, every folder is diffed against the database: files that arrived while Drift was closed enter the inbox (after settling if just written), vanished pending files are forgotten, changed pending files re-enter the gate, and baseline edits are absorbed silently. Pending files and their ids survive restarts.
- **Single instance, defensive config, rolling logs** as in M0/M1.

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
- The header has three tabs: **Inbox** (with pending count), **Folders** (with watched count), and **Rules** (with an alert dot if the rules file has a problem). A status pill shows `N to review`, `Watching N folders`, `Paused`, `No folders watched`, or `Tray only`.
- **Inbox keys:** `↑`/`k` and `↓`/`j` move the selection, `Enter` files the selected item under its suggestion, `i` ignores it (the file stays where it is on disk), `o` opens it, `r` reveals it in the file manager, `Ctrl+Z`/`⌘Z` undoes the last move made in this session, and `Esc` closes the palette. Double-clicking a row also files it. If no rule matches, the row shows an amber `No rule` pill and `Enter` explains that in a notice instead of moving anything.
- **After filing** a success notice shows the destination (and the new name if a filename template or collision suffix applied). The move joins the session's undo stack; undo works from any tab as long as the palette remains open.
- **Undo checks:** it refuses with a clear message if the original path is occupied again, the filed file is no longer at its destination, the original folder is missing or no longer watched, or the operation is no longer available.
- **Folders tab:** **Add folder…**, **Remove** (also forgets that folder's pending items), and `Not found` for missing directories.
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

## How it's put together

| Path | What it does |
| ---- | ------------ |
| `crates/drift-core` | Pure domain types and rules: `Settings`, `AppStatus`, `WatchedFolder`, `InboxItem`, `SuggestionView`, `FiledFile`, `RuleSet`, `RulesState`, `FileKind`, tokenizing, ignored-name rules, template parsing/rendering, validation, evaluation, and the starter `rules.toml`. No Tauri, SQLite, or OS APIs. |
| `crates/drift-platform` | OS-facing helpers: per-user directories, atomic settings, file probing (`infer` magic fallback), and filesystem operations — unique collision planning, no-replace moves with cross-volume copy fallback, missing/empty directory helpers. |
| `crates/drift-store` | SQLite via bundled `rusqlite` (WAL, foreign keys, `user_version` migrations, refuses newer schemas). Tables: `watched_folders`, `files` (baseline/pending rows with tokens), `suggestions` (forward table), `operations` (undo journal: `pending` → `done` / `undone` / `failed`). |
| `crates/drift-service` | The `drift-engine` thread: owns the store, the `notify` watcher (watched folders plus the rules directory), rules loading, the stability gate, suggestions, approve/ignore/undo, crash recovery, and reconciliation. Exposes `Library`. See [its README](crates/drift-service/README.md). |
| `apps/desktop` | Svelte 5 + TypeScript + Vite frontend with three tabs, keyboard-first inbox, action strip, notices, and Rules view. `src-tauri` is the thin Tauri v2 shell: tray, hotkey, single instance, dialog + opener plugins, logging, state, IPC commands. |
| `.github/workflows/ci.yml` | Matrix CI on Ubuntu 24.04, Windows, and macOS. |

**Pipeline.** `notify` events for direct children of watched folders → ignored names dropped → new paths become candidates due after `settle` (change events debounce the deadline) → when the due check sees an unchanged size+mtime snapshot, `probe_file` extracts metadata and the row is inserted as `pending` → the engine pushes a fresh inbox snapshot with each item's current suggestion → the Tauri layer updates cached counts and the tray tooltip, emits `inbox-changed` / `status-changed`, and the palette re-renders. Deleting a pending file starts a short `remove_grace` timer before the row is forgotten, so atomic replaces don't flicker.

**Approving a file.** Evaluate the current rules for the row → create missing destination folders (recorded for undo) → pick a unique target name → journal a `pending` `move` operation with every field needed to finish or reverse it → move with `move_no_replace` → in one transaction delete the pending row and mark the operation `done` → publish the inbox snapshot. A failure before confirmation rolls the file and folders back so the journal and inbox agree. On startup, pending operations are reconciled against the filesystem: destination present + source gone means finish it; source present + destination gone means discard it and clean up empty folders; anything ambiguous becomes `failed`. Undo moves the file back to its original path (refusing if occupied or missing), then in one transaction marks the operation `undone` and re-inserts the pending row with the original metadata and detection time, and finally removes empty folders the move had created.

**Rules loading.** The engine watches the config directory non-recursively and treats events for `rules.toml` as a 250 ms-debounced reload (even while paused). `RuleSet::parse` reports TOML and validation errors; `validate_paths` checks that every destination resolves to an absolute path for the real home directory. A reload that fails keeps the last good `RuleSet` and publishes only the error; a successful reload publishes the new rules and a refreshed inbox so suggestions change immediately. The starter file is written at startup before the engine starts watching, using a temp file + rename so the watcher never sees a half-written file.

**M2 IPC contract** (additions on top of `get_status`, `get_inbox`, `get_watched_folders`, `add_watch_folder`, `remove_watch_folder`, `hide_palette`, `set_modal_open`, and events `palette-shown`, `status-changed`, `inbox-changed`, `folders-changed`):

| Kind | Name | Payload / args | Purpose |
| ---- | ---- | -------------- | ------- |
| Command | `get_rules` | → `RulesState` | Active rules in evaluation order plus the last load error. |
| Command | `reload_rules` | — | Force an immediate re-read of `rules.toml`. |
| Command | `approve_file` | `{ id }` → `FiledFile` | File a pending item; returns where it went and the undo operation id. |
| Command | `ignore_file` | `{ id }` | Drop a pending item; the file stays on disk. |
| Command | `undo_move` | `{ operationId }` | Reverse a filed move and restore the inbox item. |
| Command | `open_inbox_file` / `reveal_inbox_file` | `{ id }` | Open or reveal a pending item via the opener plugin (Rust-side only). |
| Command | `open_rules_file` / `reveal_rules_file` | — | Open `rules.toml` in the default editor or show it in the file manager, creating the starter if needed. |
| Event | `rules-changed` | `RulesState` | Rules reloaded or their error changed. |

**Testing.** 64 tests across the workspace. `drift-core`: rule parsing/validation errors, matcher semantics, priority and declaration-order tie-breaking, template rendering and fallbacks, size parsing/formatting, starter rules, file kinds/tokens/ignored names, settings and status DTOs. `drift-platform`: settings recovery, paths, probing, unique-name planning, no-replace moves, copy fallback, missing/empty directory helpers. `drift-store`: migrations, repositories, and operation journal transitions (including single-use undo). `drift-service` runs nine integration tests against real temporary folders and OS events: the M1 guarantees (stability, restart reconciliation, partial downloads, pause/resume, baseline/remove) plus M2's rule suggestions with filename templates, approval with folder creation, `(1)` collision handling, undo restoring the row and cleaning folders, ignore, hot reload with last-known-good and manual reload, broken rules at startup, and crash recovery of pending moves. `drift-desktop` covers shortcut parsing and palette placement math. All tests are headless and run in CI without a display.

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
```

The frontend must be built before any Cargo command that compiles `drift-desktop`, because `tauri::generate_context!` embeds `apps/desktop/dist` at compile time. The CI workflow does this in that order.

## Roadmap

| Milestone | Scope |
| --------- | ----- |
| **M0 — Skeleton** (done) | Workspace, Tauri + Svelte shell, tray, global hotkey, palette overlay, single instance, settings, SQLite bootstrap, logs, three-OS CI. |
| **M1 — Watch & list** (done) | Folder management, debounced watcher with a file-stability gate, metadata extraction, schema for watched folders/files/suggestions/operations, live-updating inbox, startup reconciliation, pause honored with reconcile on resume. |
| **M2 — Suggest & file** (done) | `rules.toml` loader with validation, hot reload, and last-known-good fallback; rule evaluation (highest priority wins, ties by file order) with templates; unique destination planning without overwrites; approve/ignore/open/reveal; journaled moves with crash recovery and session undo; Rules view; tray tooltip count. |
| **M3 — Learn & polish** | Lazy BLAKE3 duplicate detection, trash via the OS recycle bin with undo, history view, manual destination picker for files without a rule, "Always do this" rule creation, autostart toggle, complete keymap. |
| **M4 — Platform hardening** | macOS and Linux builds, Wayland fallback guidance, packaging, installers, README for end users. |

## Known limits (M2)

- Watching is **non-recursive**: only direct children of a watched folder are tracked.
- **No manual destination picker yet.** A file with `No rule` can be ignored, opened, or revealed, but not filed until a rule matches it (M3 adds manual filing). Because of that, `Enter` is the only action that moves files; there is no trash/`Delete` key yet.
- **Undo is session-scoped.** `Ctrl+Z` reverses moves approved while this Drift process has been running; restarting clears the UI undo stack (the journal still exists in `operations` for crash recovery, but there is no history view yet). Undoing refuses when the original path is occupied, the filed file is missing, or the original folder is missing/unwatched. If several undone moves shared a newly created parent folder, that empty parent can remain behind.
- **No duplicate detection or full-text search yet**; `suggestions` is a forward table not written to in this milestone.
- Hotkey changes need an app restart.
- Existing files at add time are a silent baseline: edits to them are not queued. Deleting one and later creating a new file with that name counts as a new arrival. Replacing a baseline file by rename inside the grace period keeps it baseline.
- A file that keeps growing forever (no temp extension) stays in the gate and never reaches the inbox.
- Opening `rules.toml` with **Edit rules.toml** relies on the OS having a default program for `.toml`; if none is configured, use **Reveal** and open it manually.
- On Wayland there is no generic global-hotkey API for apps; Drift runs tray-only there. Linux tray implementations (AppIndicator) expose only the menu, so use _Open Drift_.
- A transparent, frameless overlay needs a compositor on Linux.
- macOS and Linux runtime behavior has not been smoke-tested on real hardware yet; CI covers compile, lint, and tests on all three platforms once the repository is pushed.

## License

[MIT](LICENSE)
