# Drift 0.2.0 - UI-first Rules

Working checklist for replacing the `rules.toml` workflow with app-managed rules and a
visual Rules editor.

## Plan

### Data model & storage
- [x] Add `rules` table via a new SQLite migration (ordered, enabled, structured matchers, destination/filename templates)
- [x] Add structured `RuleDraft` / `RuleMatchers` / `Rule` types in `drift-core`, with validation and compilation through the existing rule engine
- [x] Add `name_contains` simple substring matcher alongside existing regex/glob/size matchers
- [x] Add store repository: list, insert, update, delete, reorder/toggle rules

### Service & engine
- [x] Add service commands: list rules, create rule, update rule, delete rule, move rule, enable/disable rule
- [x] Load compiled rules from the database; remove runtime `rules.toml` watching/hot reload
- [x] Re-evaluate pending Inbox suggestions immediately after any rule change
- [x] Route "Always" learned rules through the same database rule path (inserted first, numeric name suffixes)
- [x] One-time import of legacy `rules.toml` rules into an empty database; leave the old file untouched; report import errors without blocking

### Desktop UI
- [x] Rules tab: New rule button, simple rule cards, enabled toggle, move up/down, Edit, Delete with confirmation
- [x] Rule editor: Name, File type (Any / Kind / Extensions), Name contains, Destination folder picker + year subfolder option
- [x] Collapsible Advanced section: regex/glob, size min/max, filename template, template destination editing
- [x] Inline plain-language validation and live preview/matched-Inbox count
- [x] Remove Rules tab `Edit / Reveal / Reload` buttons and `rules.toml` path display
- [x] Empty state with "No rules yet" + Add rule action

### Docs & cleanup
- [x] Update README rules documentation for the UI workflow; keep advanced matcher reference in developer docs
- [x] Update CHANGELOG for 0.2.0
- [x] Remove obsolete TOML file-editing UI/backend paths and update tests

### Verification
- [x] Unit tests: rule parsing/validation, name_contains, CRUD/order storage, legacy import
- [x] Service tests: suggestions update after create/edit/reorder/toggle/delete; learned rule; legacy import
- [x] UI verification with headless screenshots (Rules list, empty/new editor, filled editor, advanced/preview)
- [x] `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`
- [x] CI on all platforms and release prep

## Progress log

- Created plan document and implemented SQLite rules storage, core rule/draft validation and legacy import, service commands and engine recompilation/migration.
- Replaced the desktop Rules view with rule cards, inline delete confirmation, and a full visual rule editor with advanced options, inline validation, and live preview/matched Inbox count.
- Updated backend/UI paths, removed `rules.toml` watcher/hot reload and starter-file creation, added core/store/service tests, captured Rules UI screenshots, and updated README/CHANGELOG/developer docs.
- Workspace version set to 0.2.0. Local format, clippy (`-D warnings`), and full workspace tests pass.
- Released v0.2.0: tag pushed, all three OS test/bundle jobs passed, and GitHub Release assets were published (Windows installer, macOS DMG, Linux deb/AppImage/tar.gz).
