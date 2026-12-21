# drift-platform

OS-facing services for Drift.

- `Paths::discover()` resolves per-user config, data, and cache directories using the
  `directories` crate, with `Drift` appended to each root.
- `SettingsStore` loads `settings.json` defensively (missing -> defaults, malformed ->
  moved to `settings.json.invalid`, unusable hotkey -> default) and saves atomically
  via a temp file and rename.
- `probe_file` extracts name, extension, kind, size, mtime, and name tokens. The kind is
  extension-first (so `.docx` stays a document rather than a ZIP archive) and falls back
  to magic bytes via `infer` for unknown or missing extensions. `snapshot_regular_file`
  is the cheap size+mtime identity used by the stability gate.

The filesystem watcher, trash, and open/reveal helpers join the service crate in later
milestones.
