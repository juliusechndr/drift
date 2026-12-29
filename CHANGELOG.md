# Changelog

All notable changes to Drift are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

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
