# Drift

A calm inbox for the files that pile up on your desktop.

Drift watches the folders where downloads and screenshots accumulate and suggests where each new file should go. You stay in charge: nothing moves without a keypress, and every action can be undone.

> **Status: M1 complete — watch & list.** Pick folders, and finished files dropped into them show up live in the palette with the right kind and metadata. Rules, suggestions, and filing arrive in M2–M3 (see [Roadmap](#roadmap)); the inbox is a view-only list until then.

## What works today

- **Tray app** that stays out of the way. Left-clicking the tray icon toggles the palette on Windows and macOS; the menu has _Open Drift_, _Pause watching_ / _Resume watching_, and _Quit Drift_. Linux tray implementations (AppIndicator) only expose the menu, so _Open Drift_ is the way in there.
- **Global hotkey**, `Ctrl+Shift+Space` (`⌘⇧Space` on macOS) by default, toggles the palette. It opens centered near the top of the monitor under the cursor, takes focus, and closes on `Esc`, on clicking elsewhere, or on `Alt+F4`/`Cmd+W` without quitting the app.
- **Watched folders.** First run shows a _Start with a folder_ empty state with an **Add folder…** button that opens the native folder picker. Existing files are recorded as a silent baseline; only new arrivals are collected. The header toggle (`Folders`) switches to a list of watched folders with paths, a _Not found_ chip if a folder has disappeared, an **Add folder…** button, and _Remove_.
- **Live inbox.** Finished files appear newest-first with a per-kind icon, name, `EXT · size · age`, and the folder they came from. Arrivals update the palette without reopening it. The header pill shows the inbox count (`3 to review`) or `Watching N folders` when the inbox is clear, `Paused`, `No folders watched`, or `Tray only` when the hotkey is unavailable.
- **Stability gate.** A new file is only analyzed once its size and modification time stay unchanged for 1.2 s. In-progress downloads with temp names (`.crdownload`, `.part`, `.partial`, `.download`, `.opdownload`, `.filepart`, `.tmp`, `.temp`, `.!ut`, `.!qb`, `.bc!`, `.aria2`) are ignored until the client renames them, and dotfiles, `~$` Office lock files, `Thumbs.db`, and `desktop.ini` are never queued.
- **Metadata.** Name, lowercased extension, kind, size, modification time, and name tokens (for example `Q3 Invoice (Final).pdf` → `q3 invoice final`). Kinds are extension-first — so `.docx` stays a document — with magic-byte fallback via `infer` for extensionless or unknown files. Kinds: image, document, archive, installer, audio, video, code, other.
- **Offline reconciliation.** On startup, and when resuming from pause, every watched folder is diffed against the database: files that arrived while Drift was closed enter the inbox (after settling if they were just written), pending files that vanished are forgotten, changed pending files re-enter the gate and refresh their metadata, and changes to baseline files are absorbed silently. Pending files keep their identity across restarts.
- **Pause is real.** _Pause watching_ drops queued checks and ignores filesystem events, including when Drift starts paused. Resuming reconciles, so files that arrived during the pause appear without being lost. Existing inbox items stay visible while paused.
- **Single instance**: launching Drift again just shows the palette of the running copy.
- **Defensive config and logging**: a missing or malformed `settings.json` never blocks startup; daily log files are written to the data directory.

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

- Toggle the palette with the hotkey or a left-click on the tray icon; `Esc`, a click outside, or the footer's `Esc Close` hint dismisses it.
- **Add a folder** from the first-run empty state or from the _Folders_ view. Watching is non-recursive: files dropped directly into the folder are tracked, subfolders are not.
- **Folders view**: click the header's `Folders N` toggle to see watched folders, add another, or remove one (removing also clears its pending inbox items). Click `Inbox N` to return.
- **Inbox**: once a folder is watched and the inbox is empty, the empty state tells you which folder to drop a new file into. New, finished files appear as rows in real time.
- **Pause**: use the tray menu. While paused, the header pill turns amber. Files that arrive during the pause are analyzed when you resume.

### settings.json

Stored in the config directory (see [Where data lives](#where-data-lives)):

```json
{
  "hotkey": "CommandOrControl+Shift+Space",
  "paused": false
}
```

| Field    | Meaning                                                                                                                         |
| -------- | ------------------------------------------------------------------------------------------------------------------------------- |
| `hotkey` | Global shortcut in Tauri accelerator syntax: modifiers (`CommandOrControl`, `Ctrl`, `Alt`, `Shift`, `Super`) joined with `+` to a key name (`Space`, `D`, …), no spaces. |
| `paused` | Set by the tray menu; preserved across restarts.                                                                               |

Notes:

- **Changing the hotkey requires restarting Drift** in M0/M1. Hot reload comes with the settings UI in a later milestone.
- Blank, whitespace-padded, or otherwise unusable values fall back to the default shortcut. If the file is not valid JSON it is renamed to `settings.json.invalid` and defaults are used, so a typo never stops the app from starting.
- If the OS refuses to register the shortcut (already in use, or unsupported on Wayland), the app still starts; the tray icon remains available and the palette says "Tray only".

## How it's put together

| Path                        | What it does                                                                                                                                                                                                 |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `crates/drift-core`         | Pure domain types shared with the UI: `Settings`, `AppStatus`, `WatchedFolder`, `InboxItem`, `FileKind`, name tokenizing, ignored-name rules, hotkey validation and display formatting. No Tauri, SQLite, or OS APIs. |
| `crates/drift-platform`     | OS-facing helpers: per-user directories, `SettingsStore` (atomic writes, `.invalid` backup, defaults), and file probing — size/mtime snapshots for the gate plus metadata and magic-byte kind detection via `infer`. |
| `crates/drift-store`        | SQLite persistence with bundled `rusqlite` (WAL, foreign keys on, `PRAGMA user_version` migrations, refuses newer schemas). Schema v2 holds `watched_folders`, `files` (baseline/pending rows, tokens), and forward tables `suggestions` and `operations`. |
| `crates/drift-service`      | Headless watcher engine on one dedicated thread. Owns the store, one `notify` watcher, the stability gate's timers, reconciliation, and the `Library` handle the app calls. See [its README](crates/drift-service/README.md). |
| `apps/desktop`              | Svelte 5 + TypeScript + Vite frontend. `src-tauri` is the thin Tauri v2 shell: tray, global shortcut, single-instance lock, dialog plugin, rolling `tracing` logs, managed state, IPC commands, and the palette window. |
| `.github/workflows/ci.yml`  | Matrix CI on Ubuntu 24.04, Windows, and macOS.                                                                                                                                                               |

**Pipeline.** `notify` events for direct children of watched folders → ignored names dropped → new paths become candidates due after `settle` (events that change the file debounce the deadline) → when the due check sees an unchanged size+mtime snapshot, `probe_file` extracts metadata and the row is inserted as `pending` → the engine pushes a fresh inbox snapshot through a callback → the Tauri layer updates cached counts, emits `inbox-changed` and `status-changed`, and the palette re-renders. Deleting a pending file starts a short `remove_grace` timer before the row is forgotten, so atomic replaces don't flicker.

**Folders at add time.** The folder row and a baseline of its current files are written first, then the OS watch is installed and a reconcile runs immediately to catch anything created in that gap. If installing the watch fails, the folder is rolled back and the error is shown in the palette.

**M1 IPC contract** (the frontend talks to nothing else):

| Kind     | Name                  | Payload / args                         | Purpose                                                              |
| -------- | --------------------- | -------------------------------------- | -------------------------------------------------------------------- |
| Command  | `get_status`          | → `AppStatus`                          | Snapshot fetched on mount.                                           |
| Command  | `get_inbox`           | → `InboxItem[]`                        | Complete inbox, newest first.                                        |
| Command  | `get_watched_folders` | → `WatchedFolder[]`                    | Folders with their `missing` flag filled in.                         |
| Command  | `add_watch_folder`    | `{ path }` → `WatchedFolder`           | Starts watching a folder from the native picker.                     |
| Command  | `remove_watch_folder` | `{ id }`                               | Stops watching and forgets its tracked files.                        |
| Command  | `hide_palette`        | —                                      | Called by `Esc` / the Close hint.                                    |
| Command  | `set_modal_open`      | `{ open }`                             | Suppresses click-away hiding while the native dialog is open; refocuses on close. |
| Event    | `palette-shown`       | none                                   | Lets the palette reset to the inbox, refresh, and replay its animation. |
| Event    | `status-changed`      | `AppStatus`                            | Paused flag, hotkey state, and mirrored folder/inbox counts changed. |
| Event    | `inbox-changed`       | `InboxItem[]`                          | A complete new inbox snapshot.                                       |
| Event    | `folders-changed`     | `WatchedFolder[]`                      | A complete new watched-folder snapshot.                              |

**Testing.** 43 tests across the workspace. Unit tests cover settings and hotkey formatting (`drift-core`), settings recovery, paths, and file probing (`drift-platform`), SQLite migrations (`drift-store`), repository round-trips (`drift-store/tests`), and shortcut parsing and palette placement math (`drift-desktop`). Five integration tests in `drift-service/tests/library.rs` drive a real `notify` watcher against temporary folders and verify the M1 guarantees: a chunked file never surfaces while still being written; pending files keep their identity across a restart while offline additions, removals, and baseline edits reconcile correctly; `.crdownload` files wait for their real name; pause defers work including on a paused start and resume picks it up; adding baselines existing files, rejects duplicates, and removing clears the inbox. The tests are headless, so CI runs them without a display.

## Where data lives

| Kind                   | Windows                          | macOS                                    | Linux                                              |
| ---------------------- | -------------------------------- | ---------------------------------------- | -------------------------------------------------- |
| Config (`settings.json`) | `%APPDATA%\Drift`              | `~/Library/Application Support/Drift`    | `$XDG_CONFIG_HOME/drift` or `~/.config/drift`      |
| Data (`drift.db`, logs)  | `%LOCALAPPDATA%\Drift`         | `~/Library/Application Support/Drift`    | `$XDG_DATA_HOME/drift` or `~/.local/share/drift`   |
| Cache (regenerable)      | `%LOCALAPPDATA%\Drift`         | `~/Library/Caches/Drift`                 | `$XDG_CACHE_HOME/drift` or `~/.cache/drift`        |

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
| **M1 — Watch & list** (done) | Folder management, debounced watcher with a file-stability gate, metadata extraction (extension, magic-byte kind, size, tokens), schema for watched folders/files/suggestions/operations, live-updating inbox, startup rescan that reconciles changes made while Drift was closed, pause honored with reconcile on resume. |
| **M2 — Suggest & file** | `rules.toml` loader with validation, hot reload, and last-known-good fallback; rule evaluation (highest priority wins, ties by file order); destination planning without overwrites; approve/ignore/open/reveal; journaled moves with undo; tray count. |
| **M3 — Learn & polish** | Lazy BLAKE3 duplicate detection, trash via the OS recycle bin with undo, history view, manual destination picker, "Always do this" rule creation, autostart toggle, complete keymap. |
| **M4 — Platform hardening** | macOS and Linux builds, Wayland fallback guidance, packaging, installers, README for end users. |

## Known limits (M1)

- Watching is **non-recursive**: only direct children of a watched folder are tracked.
- The inbox is **view-only** for now — no approve, ignore, open, reveal, or undo actions until M2. It also has no search or keyboard selection yet.
- No rules, suggestions, or filing yet, and no full-text content indexing.
- Hotkey changes need an app restart.
- Existing files at add time are a silent baseline: edits to them are not queued. Deleting one and later creating a new file with that name counts as a new arrival. Replacing a baseline file by rename inside the grace period keeps it baseline.
- A file that keeps growing forever (no temp extension) stays in the gate and never reaches the inbox.
- On Wayland there is no generic global-hotkey API for apps; Drift runs tray-only there. On Linux trays, only the menu is available, so use _Open Drift_.
- A transparent, frameless overlay needs a compositor on Linux.
- macOS and Linux runtime behavior has not been smoke-tested on real hardware yet; CI covers compile, lint, and tests on all three platforms once the repository is pushed.

## License

[MIT](LICENSE)
