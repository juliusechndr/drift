# drift-platform

OS-facing services for Drift.

- `Paths::discover()` resolves per-user config, data, and cache directories using the
  `directories` crate, with `Drift` appended to each root. `home_dir()` returns the home
  directory used to expand `{{home}}` in rule templates.
- `SettingsStore` loads `settings.json` defensively (missing -> defaults, malformed ->
  moved to `settings.json.invalid`, unusable hotkey -> default) and saves atomically
  via a temp file and rename.
- `probe_file` extracts name, extension, kind, size, mtime, and name tokens. The kind is
  extension-first (so `.docx` stays a document rather than a ZIP archive) and falls back
  to magic bytes via `infer` for unknown or missing extensions. `snapshot_regular_file`
  is the cheap size+mtime identity used by the stability gate.
- `fsops`: `plan_unique_path` picks `name`, `name (1).ext`, `name (2).ext`, … without
  touching the disk; `move_no_replace` renames within a volume and, when the OS reports
  different volumes, copies to an exclusive temp file beside the destination, flushes,
  checks the size, renames into place, and only then removes the source; `missing_dirs`
  and `remove_empty_dirs` track and clean up folders created for a destination.

The filesystem watcher, trash, and open/reveal wiring live in `drift-service` and the
desktop shell.
