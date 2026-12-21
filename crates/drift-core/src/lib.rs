//! Platform-independent domain types for Drift.
//!
//! This crate must stay free of Tauri, SQLite, and OS-specific APIs so the rules,
//! suggestions, and settings can be unit-tested on every platform.

pub mod files;
pub mod items;
pub mod settings;
pub mod status;

pub use files::{FileKind, extension_of, is_ignored_name, tokenize_name};
pub use items::{InboxItem, WatchedFolder};
pub use settings::{DEFAULT_HOTKEY, Settings, SettingsError, format_hotkey};
pub use status::AppStatus;
