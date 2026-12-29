//! Platform-independent domain types for Drift.
//!
//! This crate stays free of desktop UI, SQLite, and OS-specific APIs so the rules,
//! suggestions, and settings can be unit-tested on every platform.

pub mod files;
pub mod items;
pub mod rules;
pub mod settings;
pub mod status;

pub use files::{FileKind, extension_of, is_ignored_name, tokenize_name};
pub use items::{
    DuplicateLocation, DuplicateView, FiledFile, HistoryEntry, InboxItem, SuggestionView,
    TrashedFile, WatchedFolder,
};
pub use rules::{
    Rule, RuleDraft, RuleInput, RuleMatch, RuleMatchers, RuleSet, RuleSetError, RuleSummary,
    RulesState, TemplateContext, format_size, import_rules_toml, normalize_rule_draft, parse_rules,
    parse_size_text, validate_rule_draft,
};
pub use settings::{DEFAULT_HOTKEY, Settings, SettingsError, ThemeMode, format_hotkey};
pub use status::AppStatus;
