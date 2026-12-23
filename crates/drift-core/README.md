# drift-core

Platform-independent domain types and rules for Drift:

- Settings, status, inbox/folder/file DTOs (`InboxItem`, `SuggestionView`, `FiledFile`,
  `WatchedFolder`, `RulesState`, `RuleSummary`).
- `FileKind`, extension helpers, name tokenizing, ignored-name rules.
- The rule engine: TOML parsing with strict unknown-field checks, matcher compilation
  (`ext`, `kind`, `name_regex`, `name_glob`, `size_min`/`size_max`), destination and
  filename templates (`{{home}}`, `{{year}}`, `{{month}}`, `{{day}}`, `{{stem}}`,
  `{{ext}}`, `{{rule}}`), priority ordering with declaration-order ties, platform-aware
  destination validation, and human-readable rule summaries.
- `STARTER_RULES_TOML`, the commented starter file written on first run.

No desktop UI framework, SQLite, or OS APIs belong in this crate.
