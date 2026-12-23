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
    RuleInput, RuleMatch, RuleSet, RuleSetError, RuleSummary, RulesState, STARTER_RULES_TOML,
    TemplateContext, parse_rules,
};
pub use settings::{DEFAULT_HOTKEY, Settings, SettingsError, ThemeMode, format_hotkey};
pub use status::AppStatus;
