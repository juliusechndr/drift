# Developing Drift

This guide is for building, testing, packaging, and changing Drift. For installing and using the app, see the [README](../README.md).

## Prerequisites

- Rust stable (1.90 or newer) and Cargo.
- `cargo-packager` for installer and app-bundle builds (`cargo install cargo-packager --locked`).
- **Linux build dependencies** (Ubuntu 24.04):

  ```sh
  sudo apt-get install -y libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev \
    libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev \
    libxi-dev libxinerama-dev libxcb-render0-dev libxcb-shape0-dev \
    libxcb-xfixes0-dev patchelf libfuse2
  ```

- **Windows**: MSVC build tools are recommended. A MinGW-w64 GNU toolchain
  (`stable-x86_64-pc-windows-gnu`, with `gcc` and `windres` on `PATH`) also builds and
  runs the app; GNU `ld` prints a harmless `multiple non-default manifests` warning.
- **macOS**: Xcode command line tools. The bundle targets macOS 10.15+.

## Build and test

```sh
# Rust (repository root; the desktop interface is native egui)
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Run the native desktop app and show its window
cargo run -p drift-desktop -- --toggle

# Runnable release binary
cargo build --release -p drift-desktop --locked
# -> target/release/drift-desktop(.exe)

# Installers/app bundles for the current OS (cargo-packager required)
cargo packager --release
# Outputs under target/release/bundle/
```

The interface is an `eframe`/egui native window; there is no web frontend, browser runtime,
or JavaScript build step.

### Tests

- `cargo test --workspace --locked`: exercises the core, platform, store, service, and
  desktop crates, including a canonical-fixture guard so temp-dir symlinks/short names
  cannot break path assertions.
  They are headless and pass on Linux, Windows, and macOS in CI.
- The service integration tests in `crates/drift-service/tests/library.rs` use real
  temporary folders and OS watcher events with shortened timings (`settle` 400 ms,
  `remove_grace` 250 ms).
- One test is ignored by default because it touches the real OS recycle bin:

  ```sh
  cargo test -p drift-service --test library -- --ignored
  ```

  It trashes a temp file and restores it twice through undo; verified on Windows.
- Runtime UI checks should cover the native window, tray, and global shortcut on each OS.

## Repository layout

| Path | What it does |
| ---- | ------------ |
| `crates/drift-core` | Pure domain types and rules: `Settings`, `AppStatus`, `WatchedFolder`, `InboxItem`, `SuggestionView`, `DuplicateView`, `FiledFile`, `TrashedFile`, `HistoryEntry`, `Rule`, `RuleDraft`, `RuleMatchers`, `RuleSet`, `RulesState`, `FileKind`, tokenizing, ignored names, templates, draft validation, legacy `rules.toml` import, evaluation. No persistence or OS APIs. |
| `crates/drift-platform` | OS helpers: per-user directories, atomic settings/text writes, file probing (`infer`), streaming BLAKE3 hashing, recycle-bin move/restore (`trash`), unique-name planning, no-replace moves with cross-volume copy fallback, empty-directory helpers. |
| `crates/drift-store` | SQLite via bundled `rusqlite` (WAL, foreign keys, `user_version` migrations to v5, refuses newer schemas). Tables: `watched_folders`, `files` (baseline/pending with tokens and lazy `content_hash`), `suggestions`, `operations` (journal kinds `move`/`trash`, states `pending`/`done`/`undone`/`failed`), `filed_files` (filed-copy index for duplicates), `rules` (ordered database rules), `meta`. |
| `crates/drift-service` | The `drift-engine` thread plus one `drift-hash` worker: store, `notify` watcher (watched folders only), database rules loading/CRUD, stability gate, suggestions, duplicates, approve/manual-file/ignore/trash, generic undo, rule learning, history, crash recovery, reconciliation. Exposes `Library`. See [its README](../crates/drift-service/README.md). |
| `apps/desktop/native` | Native Rust/egui desktop app: UI, theme/font tokens, tray, global hotkey, native folder picker, autostart, logging, service adapter, and in-app updates. Key modules: `ui.rs` (views and interaction), `updates.rs` (update check, download, verification, install handoff), `theme.rs` (contrast-derived palettes and bundled fonts), `events.rs` (notification actions, protocol URIs, single-instance commands), `notify.rs` plus `notify/windows.rs` and `notify/other.rs`. |
| `apps/desktop/native/Info.plist` | macOS-only keys merged into the app bundle (`LSUIElement` for a tray-only accessory app). |
| `apps/desktop/native/Cargo.toml` | Native UI dependencies and cargo-packager bundle metadata. |
| `.github/workflows/ci.yml` | Three-OS tests, installer builds on main/tags/manual runs, signed update artifacts on tags, tag-triggered GitHub Release. |
| `scripts/generate-update-manifest.py` | Builds the `latest.json` manifest from signed release assets for the in-app updater. |
| `docs/DEVELOPMENT.md` | This guide. |

## Architecture and flows

### Watch pipeline

1. **Events** — `notify` reports non-`Access` events. Only direct children of a watched
   root matter; ignored names (`.crdownload`, `.part`, `.tmp`, dotfiles, `~$` lock files,
   `Thumbs.db`, …) never queue. Rule edits are engine commands and still update suggestions while paused.
2. **Stability gate** — a new file is a candidate due after `settle` (1.2 s default).
   Change events refresh the snapshot and push the deadline out. When the due check sees an
   unchanged size+mtime snapshot, the file is probed and inserted as `pending`.
3. **Suggestions** — each inbox snapshot evaluates the active rules for every pending item
   (top to bottom in stored order; first match wins), renders templates with the local date
   and home directory, and plans a unique target. Suggestions are never cached in SQLite.
4. **Reconciliation** — startup and resume diff every watched folder against the database:
   untracked files are arrivals (freshly written ones settle first), vanished pending rows
   are forgotten, changed pending rows re-enter the gate, baseline edits refresh silently.
5. **Pause** — pausing drops queued checks and ignores file events (including when
   starting paused); resuming reconciles, so files that arrived during the pause appear.
   Rule edits still update suggestions while paused.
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

### Filing, manual destination, and “Always”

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
  validates the draft like a UI rule, and inserts it at the top of the ordered `rules`
  table so it wins. The engine recompiles and publishes refreshed rules and pending
  suggestions immediately. Errors leave the database unchanged.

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

### Rules loading and editing

Rules are stored in the ordered `rules` table in `drift.db` (schema v5) and compiled with
`RuleSet::from_rules` at startup in stored order; disabled rules are skipped. The Rules
tab edits them through `Library` commands (`rules`, `create_rule`, `update_rule`,
`delete_rule`, `move_rule`, `set_rule_enabled`). Drafts are normalized and path-validated
against the real home directory before writing; duplicate names are rejected
case-insensitively. Successful mutations recompile the active set and publish refreshed
rules plus inbox snapshots so pending suggestions update immediately, including while
paused. `RulesState.error` carries non-blocking warnings (for example a legacy import
problem) and is cleared by the next successful rule edit.

At startup, once per database, if the `legacy_rules_imported` meta marker is absent, the
rules table is empty, and the legacy `rules.toml` exists, the engine imports it via
`import_rules_toml` (descending priority, declaration order for ties), preserving matchers
and templates and leaving the old file untouched. Import errors are reported through
`RulesState.error` without blocking startup. The config directory is not watched for rule
edits and there is no runtime `rules.toml` hot reload.
### In-app updates

Release builds compiled with a `DRIFT_UPDATE_PUBKEY` environment variable use
`cargo-packager-updater` (pinned to `=0.2.3` to match cargo-packager `0.11.8`) to
check the manifest at
`https://github.com/juliusechndr/drift/releases/latest/download/latest.json`,
download the entry for the current `OS-ARCH`, verify its minisign signature with
the embedded public key, and install it. The public key is compiled in with
`option_env!("DRIFT_UPDATE_PUBKEY")`; a build without it (local development,
forks) falls back to checking the GitHub Releases API and showing **View
release** instead of installing. Automatic background checks run only when the
build is a release build with a configured key.

The update flow lives in `updates.rs` and `ui.rs`:

- **Checking:** about eight seconds after startup, then every 24 hours. Manual
  **Check for updates** works even when `autoUpdate` is disabled. Checks run on
  a worker thread; automatic failures are logged and stay quiet, while manual
  failures appear in Settings → About.
- **Downloading:** when automatic updates are enabled, a compatible update is
  downloaded and signature-verified in the background. Progress is reported to
  the UI. With automatic updates off, the user first chooses **Download update**.
  The verified bytes stay in memory; they are not written to disk before
  installation.
- **Installing:** once verified, **Update ready** appears in Settings → About
  and as a banner on other tabs. **Install and restart** asks for confirmation
  (warning if the rule editor has an unsaved draft). The UI then closes
  cleanly, dropping `Backend`/`Library` so the engine, database, watcher, tray,
  hotkey, and single-instance listener stop.
- **Platform handoffs:** on Windows, `main` runs the verified NSIS installer
  in passive mode (`/P /R`) after `run_native` returns and the app has been
  dropped; the installer upgrades the per-user install and relaunches Drift. On
  macOS and Linux, a worker calls `Update::install` while the app is still
  running (so administrator prompts and failures can still be shown), then the
  UI closes and `main` spawns the replacing executable with `--hidden` after the
  old app has been dropped.
- **Eligibility:** Windows requires the running executable to be in the
  registered uninstall location (`Drift`). macOS requires a `.app` bundle that
  is not under `/Volumes` or `AppTranslocation`. Linux requires `APPIMAGE` to
  point at an existing file. Debug builds never install. Everything else gets
  **View release** with a platform-specific explanation. Linux `.deb` and
  Pacman installs are intentionally package-manager managed.

The update signing key is a minisign key handled by cargo-packager. It is
separate from OS code signing (which is still not configured). Published
`cargo-packager-updater 0.2.3` verifies the signature of the artifact but does
not bind the release version into the signed comment; an attacker who controls
the release channel without the signing key could therefore only replay an
older legitimately signed package as a downgrade, not install arbitrary code.
Upstream's newer signed-version binding is a future hardening step.

## Desktop app, hotkey, and tray

The egui window is hidden at startup while Drift remains in the tray. Running
`drift-desktop --toggle` starts the app with its window visible; when Drift is already
running, a second launch signals the existing process to show and focus its window over a
per-user local socket. The configured global shortcut toggles visibility.

On Wayland, global shortcuts are not generally available to applications. Hotkey
registration is non-fatal; the UI shows guidance to open Drift from the tray or bind a
desktop shortcut to `drift-desktop --toggle`. The same guidance appears on other platforms
if another app already owns the configured shortcut.

The tray menu provides _Open Drift_, _Pause watching_ / _Resume watching_, a checkable
_Launch at login_ item, and _Quit Drift_. Left-click toggles the window where the platform
tray supports click events; Linux AppIndicator menus remain available. Autostart uses the
current executable through the native OS login mechanism. On macOS the package is marked
as a background app (`LSUIElement`) to keep it out of the Dock.

New-file notifications fire from the UI change-drain when genuinely new inbox IDs appear
while the window is hidden or not focused (`was_visible` is tracked so a hidden window is
never suppressed by a stale focus flag). Arrivals are debounced for 700 ms, then one to
three files get individual toasts; larger bursts become one summary toast with Review.
Files that arrive while the window is visibly focused are marked seen without queuing stale
notifications, and the persisted `notifications` setting gates everything (default on).

`notify.rs` builds the platform-neutral `Toast` model:

- **Windows (`notify/windows.rs`)** uses the `windows` crate directly. At startup
  `notify::prepare()` registers a per-user Start Menu shortcut carrying the
  AppUserModelID (`com.slipperydrunk.drift`, or `...drift.dev` for debug builds), the
  matching `AppUserModelId` registry metadata, and a `drift://` (or `drift-dev://`) protocol
  handler. Toasts use `ToastNotificationManager::CreateToastNotifierWithId` and
  `activationType="protocol"` buttons/body launch, so clicks never depend on a waiting
  thread and keep working from Action Center or after relaunch. Windows renders four inline
  buttons (File, Choose, Ignore, Trash when suggested) to avoid wrapping; Open/Reveal and
  history stay reachable through Review.
- **macOS/Linux (`notify/other.rs`)** uses `notify-rust` actions and sends the same
  `NotifyAction` keys back through the event channel. Action presentation depends on the
  platform/notification server.

Protocol URIs (`drift://review/0`, `drift://file/42`, `drift://undo/7`, …) and single-instance
socket commands are parsed and validated in `events.rs`. The socket accepts `show` or
`action <kind>:<id>`; the existing instance applies the action on the UI thread. Starting the
binary with a protocol URI when no instance is running applies the action after startup
(hidden for File/Trash/Ignore/Open/Reveal/Undo, visible for Review/Choose). `Choose` opens
Drift on the selected item and launches the folder picker.

Action handling lives in `DriftApp::handle_notify_action` in `ui.rs`. File and Trash run
without opening the window and send a follow-up toast with an Undo button; Undo restores and
confirms; stale or already-handled item ids fail safely with an error toast and refresh.
Notifications Settings probes policy-level blocks (not the stale legacy `ToastEnabled`
value, which Windows 11 can leave at `0` while notifications are enabled), never changes OS
settings, and always offers `Send test notification` and `Open notification settings`.

The visual theme lives in `theme.rs`. Desktop light/dark appearance and the resolved desktop
accent are inputs; `theme::palette` derives neutral surfaces plus contrast-safe accent text,
edges, fills, hover states, and on-accent foregrounds. Bundled Inter (regular/medium/
semibold) and JetBrains Mono Medium fonts are installed once in `DriftApp::new`. Tokens and
all text/control pairs are covered by unit tests across representative accents, and
`apply_theme` also replaces egui's translucent floating scroll bars with visible solid bars.
The native event pump requests repaints continuously so changes are drained even while the
window is hidden.

| Area | Windows | macOS | Linux |
| ---- | ------- | ----- | ----- |
| Tray click toggles | yes | yes | menu only (AppIndicator) |
| Global hotkey | yes | yes | X11 yes; Wayland no |
| Trash | OS recycle bin via `trash`; undo restores | OS Trash via `trash`; undo reports unsupported | freedesktop trash; undo restores newest matching item |
| Autostart | HKCU Run entry | LaunchAgent | XDG autostart `.desktop` entry |
| Data dirs | `%APPDATA%\Drift`, `%LOCALAPPDATA%\Drift` | `~/Library/Application Support/Drift`, `~/Library/Caches/Drift` | `$XDG_CONFIG_HOME/drift`, `$XDG_DATA_HOME/drift`, `$XDG_CACHE_HOME/drift` |

## Packaging and releasing

The native binary and installer metadata live in `apps/desktop/native/Cargo.toml` under
`package.metadata.packager`. The project uses [cargo-packager](https://github.com/crabnebula-dev/cargo-packager),
pinned in CI to `0.11.8` to match `cargo-packager-updater = "=0.2.3"`. Linux builds produce
Debian/AppImage/Pacman packages, Windows builds produce an NSIS installer, and macOS builds
produce an app bundle and DMG. macOS uses the existing `Info.plist` to hide the app from the
Dock. OS code signing is not configured; update-package signing is separate. Runtime data
remains in the same per-user config, data, and cache directories.

### Update signing keys

In-app updates require a cargo-packager minisign key pair. Generate it once, outside the
repository, and keep an offline backup:

```sh
cargo packager signer generate --path /secure/path/drift-updater.key
# Creates drift-updater.key (private) and drift-updater.key.pub (public).
```

Store these in the repository's Actions settings:

| Name | Type | Value |
| ---- | ---- | ----- |
| `DRIFT_UPDATE_PUBKEY` | Repository **variable** | entire contents of `drift-updater.key.pub` |
| `CARGO_PACKAGER_SIGN_PRIVATE_KEY` | Repository **secret** | entire contents of `drift-updater.key` |
| `CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD` | Repository **secret** | the key's password |

Never commit the private key or its password. Losing the private key means future releases
cannot update existing installs; recovering requires shipping a manually installed release
with a new public key. The public key is compiled into release builds through
`DRIFT_UPDATE_PUBKEY`; local builds without it can still check for releases and open the
release page, but cannot install updates. A local signed package build needs the same
environment variables as CI:

```sh
DRIFT_UPDATE_PUBKEY="$(cat /secure/path/drift-updater.key.pub)" \
CARGO_PACKAGER_SIGN_PRIVATE_KEY="$(cat /secure/path/drift-updater.key)" \
CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD='…' \
cargo packager --release --packages drift-desktop
```

cargo-packager signs every output, writes `.sig` files, and archives the macOS `.app` as
`*.app.tar.gz` before signing. The updater verifies the downloaded bytes against
`DRIFT_UPDATE_PUBKEY` before installation.

### CI workflow (`.github/workflows/ci.yml`)

1. **`test`** runs on every push, PR, tag, or manual dispatch across Ubuntu, Windows, and
   macOS. It installs native Linux development libraries, then runs formatting, Clippy,
   and the workspace tests; no Node.js or web build is needed.
2. **`bundle`** runs on pushes to `main`, tags `v*`, and manual dispatches (not PRs), after
   tests pass. It builds native packages and uploads platform artifacts (including `.sig`
   files and the macOS `.app.tar.gz`) for 14 days. Tag builds require the signing secrets and
   `DRIFT_UPDATE_PUBKEY` variable; non-tag builds remain unsigned previews.
3. **`release`** runs only on tags matching `v*`. It checks that the tag matches the
   workspace version in `Cargo.toml`, downloads the artifacts, generates `latest.json` with
   `scripts/generate-update-manifest.py` (failing if any platform package or signature is
   missing), and creates or updates the GitHub Release with auto-generated notes. The
   manifest maps `windows-x86_64` to the NSIS `.exe`, `macos-x86_64` to `.app.tar.gz`, and
   `linux-x86_64` to the raw `.AppImage`.

Typical release:

```sh
# Bump [workspace.package] version in Cargo.toml and refresh Cargo.lock, then:
git tag v0.2.2
git push origin v0.2.2
```

The tag must equal the workspace version with a `v` prefix. `v0.2.1` is the first release
with the updater, so it must be installed manually on machines running `0.2.0` or older.
Exercise a live update once with `0.2.1 → 0.2.2` on Windows, macOS (both `~/Applications`
and `/Applications`), and a Linux AppImage before relying on it more widely.

### Known CI/runtime coverage gaps

- CI compiles and packages all three platforms, but tray, hotkey, accessibility, and window
  behavior should still be smoke-tested on real Windows, macOS, X11, and Wayland desktops.
- The real recycle-bin test is ignored in CI because it modifies the runner's trash; it is
  run explicitly on Windows. macOS cannot restore from Trash programmatically with the
  `trash` crate.
- Installers are not code-signed or notarized in the default configuration.
- CI checks the signed update artifacts and generated `latest.json`, but it cannot run a real
  in-app install. Smoke-test Windows NSIS updates, macOS bundle replacement (including the
  administrator prompt), and AppImage replacement on real machines with a newer published
  release.

## License

[MIT](../LICENSE)
