# drift-core

Platform-independent domain types and rules for Drift:

- Settings, status, inbox/folder/file DTOs (`InboxItem`, `SuggestionView`, `FiledFile`,
  `WatchedFolder`, `RulesState`, `Rule`, `RuleDraft`, `RuleMatchers`).
- `FileKind`, extension helpers, name tokenizing, ignored-name rules.
- The rule engine: structured persisted rules compiled in list order, plus strict TOML
  parsing for legacy `rules.toml` import (`import_rules_toml`, `parse_rules`). Matchers
  cover `ext`, `kind`, literal case-insensitive `name_contains`, `name_regex`,
  `name_glob`, and inclusive `size_min`/`size_max`. Templates support `{{home}}`,
  `{{year}}`, `{{month}}`, `{{day}}`, `{{stem}}`, `{{ext}}`, and `{{rule}}`.
- Draft normalization and validation (`normalize_rule_draft`, `validate_rule_draft`),
  platform-aware destination validation, and human-readable rule summaries.

No desktop UI framework, SQLite, or OS APIs belong in this crate.
