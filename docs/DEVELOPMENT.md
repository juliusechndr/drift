# Developing Drift

This guide is for building, testing, packaging, and changing Drift. For installing and using the app, see the [README](../README.md).

## Prerequisites

- Rust stable (1.90 or newer; required by the global-shortcut plugin) and Cargo.
- Node.js 22.12 or newer (CI uses 24) with npm.
- **Linux build dependencies** (Ubuntu 24.04):

  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
    librsvg2-dev libxdo-dev libssl-dev libgtk-3-dev patchelf
  ```

- **Windows**: MSVC build tools are recommended. A MinGW-w64 GNU toolchain
  (`stable-x86_64-pc-windows-gnu`, with `gcc` and `windres` on `PATH`) also builds and
  runs the app; GNU `ld` prints a harmless `multiple non-default manifests` warning.
- **macOS**: Xcode command line tools. The bundle targets macOS 10.15+.

## Build and test

```sh
# Frontend (apps/desktop)
npm install
npm run check          # svelte-check
npm run build          # emits apps/desktop/dist, embedded by the desktop crate at compile time

# Rust (repository root)
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Run with hot reload
cd apps/desktop && npm run tauri dev

# Runnable release binary (no installers)
npm run tauri build -- --no-bundle
# -> target/release/drift-desktop(.exe)

# Installers for the current OS
npm run tauri build -- --bundles nsis,msi        # Windows
npm run tauri build -- --bundles deb,appimage    # Linux
npm run tauri build -- --bundles app,dmg         # macOS
# Outputs under target/release/bundle/
```

> **Use the Tauri CLI for runnable builds.** A plain `cargo build` does not enable the
> `custom-protocol` feature that Tauri 2 uses to embed the frontend, so it produces a
> development binary that tries to load `http://localhost:1420` and shows "connection
> refused" unless the Vite dev server is running. Cargo tests/clippy are unaffected, but
> the frontend must be built (`npm run build`) before any Cargo command compiles
> `drift-desktop`, because `tauri::generate_context!` embeds `apps/desktop/dist`.

### Tests

- `cargo test --workspace --locked`: **85 tests** (25 core, 19 platform, 15 store, 17
  service, 9 desktop, including `--toggle` CLI parsing, Wayland hotkey guidance, and a
  canonical-fixture guard so temp-dir symlinks/short names cannot break path assertions).
  They are headless and pass on Linux, Windows, and macOS in CI.
- The service integration tests in `crates/drift-service/tests/library.rs` use real
  temporary folders and OS watcher events with shortened timings (`settle` 400 ms,
  `remove_grace` 250 ms).
- One test is ignored by default because it touches the real OS recycle bin:

  ```sh
  cargo test -p drift-service --test library -- --ignored
  ```

  It trashes a temp file and restores it twice through undo; verified on Windows.
- Frontend: `npm run check` (svelte-check) and `npm run build`.
- Runtime smoke checks of the desktop UI have been done on Windows using WebView2 remote
  debugging (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=...`); this is
  a development technique, not a product feature.

## Repository layout

| Path | What it does |
| ---- | ------------ |
| `crates/drift-core` | Pure domain types and rules: `Settings`, `AppStatus`, `WatchedFolder`, `InboxItem`, `SuggestionView`, `DuplicateView`, `FiledFile`, `TrashedFile`, `HistoryEntry`, `RuleSet`, `RulesState`, `FileKind`, tokenizing, ignored names, templates, validation, evaluation, starter `rules.toml`. No Tauri, SQLite, or OS APIs. |
| `crates/drift-platform` | OS helpers: per-user directories, atomic settings/text writes, file probing (`infer`), streaming BLAKE3 hashing, recycle-bin move/restore (`trash`), unique-name planning, no-replace moves with cross-volume copy fallback, empty-directory helpers. |
| `crates/drift-store` | SQLite via bundled `rusqlite` (WAL, foreign keys, `user_version` migrations to v3, refuses newer schemas). Tables: `watched_folders`, `files` (baseline/pending with tokens and lazy `content_hash`), `suggestions`, `operations` (journal kinds `move`/`trash`, states `pending`/`done`/`undone`/`failed`), `filed_files` (filed-copy index for duplicates). |
| `crates/drift-service` | The `drift-engine` thread plus one `drift-hash` worker: store, `notify` watcher (watched folders + rules directory), rules loading, stability gate, suggestions, duplicates, approve/manual-file/ignore/trash, generic undo, rule learning, history, crash recovery, reconciliation. Exposes `Library`. See [its README](../crates/drift-service/README.md). |
| `apps/desktop` | Svelte 5 + TypeScript + Vite frontend (four tabs, keyboard-first inbox, duplicate chips, notices with follow-up actions, autostart switch, platform guidance banner). |
| `apps/desktop/src-tauri` | Thin Tauri v2 shell: tray, hotkey, single instance, dialog/opener/autostart plugins, logging, state, IPC commands, `Info.plist`, bundle config. |
| `apps/desktop/src-tauri/Info.plist` | macOS-only keys merged into the app bundle (`LSUIElement` for a tray-only accessory app). |
| `.github/workflows/ci.yml` | Three-OS tests, installer builds on main/tags/manual runs, tag-triggered GitHub Release. |
| `docs/DEVELOPMENT.md` | This guide. |

## Architecture and flows

### Watch pipeline

1. **Events** — `notify` reports non-`Access` events. Only direct children of a watched
   root matter; ignored names (`.crdownload`, `.part`, `.tmp`, dotfiles, `~$` lock files,
   `Thumbs.db`, …) never queue. Events for `rules.toml` schedule a debounced reload instead
   (even while paused).
2. **Stability gate** — a new file is a candidate due after `settle` (1.2 s default).
   Change events refresh the snapshot and push the deadline out. When the due check sees an
   unchanged size+mtime snapshot, the file is probed and inserted as `pending`.
3. **Suggestions** — each inbox snapshot evaluates the active rules for every pending item
   (highest priority, declaration order for ties), renders templates with the local date
   and home directory, and plans a unique target. Suggestions are never cached in SQLite.
4. **Reconciliation** — startup and resume diff every watched folder against the database:
   untracked files are arrivals (freshly written ones settle first), vanished pending rows
   are forgotten, changed pending rows re-enter the gate, baseline edits refresh silently.
5. **Pause** — pausing drops queued checks and ignores file events (including when
   starting paused); resuming reconciles, so files that arrived during the pause appear.
   Rules edits still reload while paused.
6. **Removal** — a vanished tracked file gets `remove_grace` (500 ms) to reappear before
   its row is deleted, covering atomic-save replacements.

### Lazy duplicate detection

When building an inbox snapshot, each non-zero-size pending row asks the store for active
(`pending`/`baseline`) files and `filed_files` rows with the same size. With no candidates
nothing is hashed. Otherwise the engine queues at most one BLAKE3 job per
owner/file-id/size/metadata-stamp to the `drift-hash` thread, which streams files in 64 KiB
chunks and posts results back as `Message::Hashed`. The engine verifies the row still has
the same path, size, and stamp (`modified_at_ms` for tracked rows, `filed_at_ms` for filed
copies), caches the hash (`files.content_hash` or `filed_files.content_hash`), and
republishes the inbox. Metadata updates clear cached hashes.

Candidates are considered in order: baselines (any), older pending files, then filed
copies. Only the newer of two identical pending files is flagged, and zero-byte files are
skipped. Hash errors are logged and left uncached; they retry only after metadata changes.

### Filing, manual destination, and “Always do this”

- **Approve** evaluates rules fresh, creates missing destination folders (recorded for
  undo), plans a unique target, journals a `pending` `move` operation (source, target,
  created folders, metadata, cached hash if any), moves with `move_no_replace`, then in one
  transaction deletes the pending row, inserts a `filed_files` record, and marks the
  operation `done`. Failures before confirmation roll back files and folders.
- **Manual filing** (`file_to_folder`) requires an existing destination folder, keeps the
  original name as the base (unique-name planning may add ` (1)`), and records
  `rule_name = "Manual"`.
- **Crash recovery** at startup: a move with destination present + source gone is
  completed and recorded as a filed copy; source present + destination gone is discarded;
  ambiguous cases (both/neither present, unreadable payload) become `failed`. Pending
  trashes whose source is present are discarded; those whose source is gone are completed.
- **Learning a rule** (`learn_rule_from_operation`) accepts only a `done` manual move. It
  derives the destination folder from the target path and turns it into a template
  (`{{home}}/...` when under home, else absolute with `/` separators), names the rule from
  the extension (`TXT files`) or kind (`Image files`) with numeric suffixes on collision,
  and assigns `priority = max(existing, 0) + 10`. The new `[[rules]]` block is appended to
  the existing `rules.toml`, the combined document is parsed and path-validated, written
  atomically, and reloaded synchronously. Errors leave the file unchanged.

### Trash, undo, and history

`trash_file` journals a `pending` `trash` operation with the metadata needed to restore
the inbox row, moves the file with the OS recycle bin (`move_to_trash`), then deletes the
pending row and marks the operation `done` in one transaction. A failure before the OS
call removes the journal entry; a confirmation failure after a successful trashed call
tries to restore the file and otherwise leaves the pending operation for startup recovery.

`undo_operation` accepts any operation in the `done` state:

- **Move:** original folder still watched/present, original path free, filed file still at
  its destination → move back with `move_no_replace` → one transaction marks `undone`,
  deletes the `filed_files` row, re-inserts the pending row with original metadata and
  detection time → remove empty folders the move created. Failures roll the filesystem
  back.
- **Trash:** restores the newest item with the same name from the same original parent in
  the recycle bin (Windows and freedesktop Linux; macOS returns a clear unsupported
  error), verifies it landed at the original path, then marks `undone` and re-inserts the
  pending row.

`history` returns up to 100 operations newest first; moves include destination path/display
and rule name (omitted for manual filings); trashes include file name and original path.
`can_undo` is true only for `done` operations. History is republished with inbox changes
via `Change.history` and the `history-changed` event.

### Rules loading

The engine watches the config directory (non-recursively) and reloads `rules.toml` on
changes with a 250 ms debounce, even while paused. `RuleSet::parse` performs TOML and
semantic validation; `validate_paths` confirms destinations resolve to absolute paths for
the real home directory. Errors keep the last-known-good rule set and publish
`RulesState.error`; a missing file is an empty set. A successful reload publishes the new
rules and a refreshed inbox. If the user watches the config directory itself, the folder
watch and rules watch share one OS watch.

## Desktop shell, hotkey, and wayland

### Startup and `--toggle`

The palette window is hidden at startup; Drift lives in the tray. `drift-desktop --toggle`
makes a cold start show the palette immediately. When a first instance is already running,
launching Drift again (with or without `--toggle`) triggers the single-instance plugin,
which shows and focuses the existing palette. Startup flags are parsed in
`src-tauri/src/lib.rs` (`should_show_on_start`).

On Wayland, global shortcuts are not available to apps. The hotkey plugin registration is
non-fatal; `AppState.hotkey_registered` becomes false, and the status snapshot carries
`hotkeyHint`, chosen from `WAYLAND_DISPLAY` / `XDG_SESSION_TYPE=wayland` detection. The
palette renders a persistent amber guidance banner and a `No hotkey` status pill, telling
the user to use the tray or a desktop shortcut running `drift-desktop --toggle`. On other
platforms the same banner appears if the hotkey is already owned by another app. The
banner is advice only; no runtime behavior differs besides the hint text.

### Tray and autostart

- The tray menu has _Open Drift_, _Pause watching_ / _Resume watching_, a checkable
  _Launch at login_ item, and _Quit Drift_. Left-clicking the icon toggles the palette on
  Windows/macOS; Linux AppIndicator trays only expose the menu.
- `tauri-plugin-autostart` registers the current executable: Windows `HKCU\...\Run` value
  `Drift`, macOS LaunchAgent, Linux XDG autostart entry. The tray check state, the Folders
  switch, and the real OS registration are kept in sync via `state::set_autostart`.
  Enabling registers whatever executable is running (including dev builds); moving an
  installed app requires toggling off and on.
- On macOS the app sets `ActivationPolicy::Accessory` and the bundle `Info.plist` adds
  `LSUIElement`, so there is no Dock icon and no app-switcher entry.
- `set_modal_open` suppresses hide-on-blur while a native dialog is open; closing the
  dialog refocuses the palette.

### Platform differences

| Area | Windows | macOS | Linux |
| ---- | ------- | ----- | ----- |
| Tray click toggles | yes | yes | menu only (AppIndicator) |
| Global hotkey | yes | yes | X11 yes; Wayland no (use `--toggle`) |
| Trash | OS recycle bin via `trash`; undo restores | OS Trash via `trash`; undo reports unsupported | freedesktop trash; undo restores newest matching item |
| Autostart | HKCU Run entry | LaunchAgent | XDG autostart `.desktop` entry |
| Window transparency | yes | yes | needs a compositor |
| Data dirs | `%APPDATA%\Drift`, `%LOCALAPPDATA%\Drift` | `~/Library/Application Support/Drift`, `~/Library/Caches/Drift` | `$XDG_CONFIG_HOME/drift`, `$XDG_DATA_HOME/drift`, `$XDG_CACHE_HOME/drift` |

## IPC contract

Desktop → Tauri commands (all payloads camelCase):

| Kind | Name | Payload / args | Purpose |
| ---- | ---- | -------------- | ------- |
| Command | `get_status` | → `AppStatus` | Paused, hotkey, counts, registered, autostart, `hotkeyHint`. |
| Command | `get_inbox` | → `InboxItem[]` | Pending items with suggestions and duplicate matches. |
| Command | `get_watched_folders` | → `WatchedFolder[]` | Watched folders and missing flags. |
| Command | `add_watch_folder` / `remove_watch_folder` | `{ path }` / `{ id }` | Manage watched folders. |
| Command | `set_paused` | `{ paused }` | Persist and apply pause/resume. |
| Command | `get_rules` | → `RulesState` | Active rules in evaluation order plus last load error. |
| Command | `reload_rules` | — | Force an immediate re-read of `rules.toml`. |
| Command | `approve_file` | `{ id }` → `FiledFile` | File a pending item under its suggestion. |
| Command | `file_to_folder` | `{ id, destination }` → `FiledFile` | Manually file to a chosen folder. |
| Command | `ignore_file` | `{ id }` | Drop a pending item; file stays on disk. |
| Command | `trash_file` | `{ id }` → `TrashedFile` | Move a pending item to the OS recycle bin. |
| Command | `undo_operation` | `{ operationId }` | Reverse a completed move or trash. |
| Command | `get_history` | → `HistoryEntry[]` | Latest 100 journal entries, newest first. |
| Command | `learn_rule_from_operation` | `{ operationId }` → rule name | Append a rule for a manual filing. |
| Command | `set_autostart` | `{ enabled }` | Register/remove OS login item. |
| Command | `open_inbox_file` / `reveal_inbox_file` | `{ id }` | Open or reveal a pending item (Rust-side). |
| Command | `open_rules_file` / `reveal_rules_file` | — | Open/reveal `rules.toml`, creating the starter if needed. |
| Command | `hide_palette` / `set_modal_open` | — / `{ open }` | Hide palette; suppress click-away hiding during dialogs. |
| Event | `palette-shown` | — | Palette became visible; reset view and refresh. |
| Event | `status-changed` | `AppStatus` | Counts, pause, hotkey, autostart, or hint changed. |
| Event | `inbox-changed` | `InboxItem[]` | Complete fresh inbox snapshot. |
| Event | `folders-changed` | `WatchedFolder[]` | Complete folder list. |
| Event | `rules-changed` | `RulesState` | Rules reloaded or their error changed. |
| Event | `history-changed` | `HistoryEntry[]` | A move, trash, or undo changed the journal. |

Capabilities (`src-tauri/capabilities/default.json`) allow only `core:default` and
`dialog:allow-open` for the palette window; everything else goes through Drift commands.

## Packaging and releasing

Bundle metadata lives in `apps/desktop/src-tauri/tauri.conf.json`:

- **Windows (`nsis` + `msi`)**: `installMode: "perMachine"` installs into
  `Program Files\Drift` and requires elevation. This is deliberate: NSIS `currentUser`
  installs into `%LOCALAPPDATA%\Drift`, which is also Drift's data directory. The NSIS
  installer carries the app icon, uses the `Drift` Start Menu folder, and removes the
  autostart Run value on uninstall. WebView2 uses Tauri's default download bootstrapper.
- **Linux (`deb` + `appimage`)**: the `.deb` declares runtime dependencies
  `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`, `librsvg2-2` in section
  `utils`. The AppImage bundles most libraries; FUSE 2 or `--appimage-extract-and-run` may
  be needed on minimal systems.
- **macOS (`app` + `dmg`)**: minimum system version 10.15; `Info.plist` adds `LSUIElement`.
  CI builds are unsigned/ad-hoc signed (no Developer ID, no notarization), so Gatekeeper
  requires right-click → Open the first time. Add signing/notarization secrets later
  without changing the workflow shape.
- **Icons**: `icons/32x32.png`, `icons/128x128.png`, `icons/128x128@2x.png`,
  `icons/icon.icns`, `icons/icon.ico` (generated from `icons/source.svg`).
- Version numbers live in `Cargo.toml` (workspace), `tauri.conf.json`, and
  `apps/desktop/package.json`; keep them in sync.

### CI workflow (`.github/workflows/ci.yml`)

1. **`test`** runs on every push, PR, tag, or manual dispatch across
   `ubuntu-24.04`, `windows-latest`, `macos-latest`: install Linux deps, `npm ci`,
   `npm run check`, `npm run build`, `cargo fmt --check`, `cargo clippy ... -D warnings`,
   `cargo test --workspace --locked`.
2. **`bundle`** runs on pushes to `main`, tags `v*`, and manual dispatches (not PRs), after
   `test` passes. It builds `deb,appimage` on Ubuntu 24.04, `nsis,msi` on Windows, and
   `app,dmg` on macOS, and uploads each installer set as a workflow artifact
   (`drift-linux-x64`, `drift-windows-x64`, `drift-macos`) for 14 days. Builds are unsigned
   unless signing secrets are configured in the environment.
3. **`release`** runs only on tags matching `v*`, after `bundle`. It downloads all
   artifacts and creates or updates the GitHub Release named after the tag with
   auto-generated notes and the installers attached.

Typical release:

```sh
# bump versions in Cargo.toml, tauri.conf.json, package.json first
git tag v0.1.0
git push origin v0.1.0
```

The workflow uses only the built-in `GITHUB_TOKEN` (`contents: write` on the release job).

### Known CI/runtime coverage gaps

- Runtime UI smoke tests have been performed on Windows only. macOS and Linux are covered
  by compile, lint, headless tests, and bundle builds in CI; actual tray/hotkey behavior on
  Wayland, GNOME, KDE, and macOS should be verified on real hardware before a wide release.
- The real recycle-bin test is ignored in CI because it modifies the runner's trash; it is
  run explicitly on Windows. macOS cannot restore from Trash programmatically with the
  `trash` crate.
- Installers are not code-signed or notarized in this repository's default configuration.

## License

[MIT](../LICENSE)
