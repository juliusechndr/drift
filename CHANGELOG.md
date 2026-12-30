# Changelog

All notable changes to Drift are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [0.2.1] - 2026-12-30

### Added

- **In-app updates**: installed Windows copies, macOS app bundles, and Linux AppImages can download, verify, install, and relaunch into a newer GitHub release. Settings → About shows download progress, verification state, retry actions, and **Install and restart**; an **Update ready** banner appears on other tabs with **Install and restart** and **Later**.
- **Automatic updates**: release builds check GitHub shortly after launch and once every 24 hours, then download a compatible signed update in the background. The new `autoUpdate` preference (on by default, also in Settings) controls background checks and downloads; installing and restarting always ask first.
- **Clear manual fallbacks**: Linux `.deb` and Pacman installs, development builds, portable Windows copies, and apps run from a DMG show **View release** with an explanation.
- **Signed release pipeline**: tagged builds sign update packages with cargo-packager's minisign key, publish `.sig` files and the macOS `.app.tar.gz`, validate that the tag matches the workspace version, and generate `latest.json` from the release assets.
- Tests for version labels, release comparison, macOS bundle detection, AppImage path validation, and Windows install-location matching.

### Changed

- The update checker uses `cargo-packager-updater` 0.2.3 against the release `latest.json` manifest instead of only querying the GitHub Releases API. Builds without `DRIFT_UPDATE_PUBKEY` keep the old check-and-open-release behavior.
- Installing closes Drift's engine, database, watcher, tray, hotkey, and single-instance listener before replacing program files. Rules, folders, history, and settings are untouched.
- CI pins cargo-packager to 0.11.8 and uploads signatures and updater archives with the release bundles.

### Notes

- `0.2.0` and older cannot update themselves; install `0.2.1` manually once. Automatic updates begin with the next release after `0.2.1`.
- Update signatures are distinct from OS code signing, so Windows SmartScreen and macOS Gatekeeper warnings are unchanged. macOS may ask for an administrator password when replacing an app in `/Applications`.

## [0.2.0] - 2026-12-29

### Added

- **UI-first Rules**: manage rules directly in the Rules tab with rule cards, an enabled switch, **Up** / **Down** ordering (list order is priority, first match wins), **Edit**, **Delete** with confirmation, and **New rule**.
- **Visual rule editor**: optional auto-generated name, file type (Any, multi-select Kinds, or specific Extensions), case-insensitive **Name contains**, destination folder picker with optional `{{year}}` subfolder, and a live plain-language preview with the number of matching Inbox files.
- **Advanced rule options**: regex and glob name matching, minimum/maximum size, filename rename template, and raw destination template, with inline validation.
- **Rules in SQLite**: rules are stored in the `drift.db` `rules` table and recompile immediately on every change, refreshing pending Inbox suggestions.
- **One-time legacy import**: an existing `rules.toml` is imported on first launch into an empty rules list, preserving priority order, conditions, and templates; the old file is left untouched and any import problem appears as a non-blocking Rules warning.
- Unit/store/service tests for structured rules, `name_contains`, ordering, CRUD, per-database import-once behavior, and learned rules.

### Changed

- Learned **Always** rules use the same database rule path and are inserted at the top of the list so they win; names keep numeric suffixes such as `TXT files 2`.
- Rule mutations re-evaluate pending Inbox suggestions immediately, including while watching is paused.
- Fresh installations start with no rules; create the first rule in the Rules tab.
- Rules UI no longer displays a `rules.toml` path or Edit/Reveal/Reload buttons; the config directory is no longer watched for rule edits.

### Removed

- Runtime `rules.toml` hot reload, file watcher, starter rules file, and TOML rule-editing UI/backend paths.

## [0.1.2] - 2026-12-29

### Fixed

- Windows titlebar and taskbar icon: load both icon sizes directly from the embedded executable resource after window creation, and stop eframe from replacing them with its default icon.
- Windows Start Menu and taskbar icon resolution: set the explicit AppUserModelID before opening windows, register a PNG `IconUri`, and write a valid shortcut icon location (without a stray `,0` suffix).
- Refresh Explorer's shell icon cache for the executable and Start Menu shortcut, and include the Drift icon on the installer plus a shell refresh after installation.

## [0.1.1] - 2026-12-29

### Added

- **About**: Settings now shows Drift's version and a link to `juliusechndr`, plus a manual **Check for updates** button backed by GitHub Releases.
- **Windows icon**: embedded the application icon into the executable so taskbar, Alt-Tab, Start Menu, and notification shortcuts display it correctly.

### Changed

- **Simpler UI**: trimmed verbose descriptions across Settings and page headers, and removed the accent color swatch and hex code.

## [0.1.0] — 2026-12-22

First complete M0–M4 build of the tray app.

### Added

- **Watcher and inbox** — watch folders from a native picker, non-recursive `notify` watcher, stability gate for partial downloads, metadata extraction with file-kind detection, offline reconciliation, and real pause/resume.
- **Rules and filing** — `rules.toml` with validation, hot reload, last-known-good fallback, priority and tie-breaking, path/date/filename templates; approval moves files with unique-name planning, cross-volume safety, folder creation, journaling, and startup crash recovery.
- **Review tools** — open, reveal, ignore; session undo (`Ctrl+Z`); Lazy BLAKE3 duplicate detection with watched and filed-copy chips; manual destination picker (`e`).
- **Trash and history** — `Delete` moves pending files to the OS recycle bin with undo (Windows and freedesktop Linux); a History tab lists the latest 100 moves and trashes with per-row Undo across restarts.
- **“Always do this”** — turn a manual filing into a persistent rule for that extension or kind, validated and appended atomically to `rules.toml`.
- **Launch at login** — switch in the Folders tab and matching checkable tray item, synchronized with the OS registration.
- **Platform guidance** — Wayland/no-hotkey status hint and persistent guidance banner; `drift-desktop --toggle` CLI flag that opens the palette on a cold start or second launch.
- **Packaging (M4)** — Tauri bundle metadata for Windows NSIS + MSI (per-machine install under Program Files), Linux `.deb` + AppImage (with declared runtime dependencies), and macOS app + DMG (10.15+, tray-only `LSUIElement`, accessory activation policy).
- **CI/release (M4)** — three-OS tests; installer builds on main, tags, and manual runs; tag-triggered GitHub Release publishing bundles; end-user README, development guide, service README, and changelog.

### Known limitations

- Unsigned builds by default (no Windows code signing, no Apple Developer ID/notarization).
- macOS cannot programmatically restore from the Trash; use Finder's Put Back.
- No global hotkey on Wayland; use a desktop shortcut running `drift-desktop --toggle`.
- Duplicate hashing is size-gated and lazy; History is capped at 100 entries; learned rules match whole extensions/kinds.
