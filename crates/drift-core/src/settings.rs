use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Shortcut that toggles the window when the user has not chosen another one.
///
/// Uses the accelerator syntax accepted by `global-hotkey`, preserving existing settings.
pub const DEFAULT_HOTKEY: &str = "CommandOrControl+Shift+Space";

fn default_true() -> bool {
    true
}

/// Explicit interface theme. Absence in `settings.json` means "follow the OS".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

/// User-editable preferences, persisted as `settings.json` in the config directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Global shortcut that toggles the window.
    pub hotkey: String,
    /// Whether the user paused watching. While paused, new files are neither
    /// analyzed nor suggested.
    pub paused: bool,
    /// Explicit Light/Dark choice; `None` follows the OS appearance.
    #[serde(default)]
    pub theme: Option<ThemeMode>,
    /// Use the operating system's accent color instead of the Drift accent.
    #[serde(default = "default_true")]
    pub system_accent: bool,
    /// Show a notification when new files arrive in the inbox.
    #[serde(default = "default_true")]
    pub notifications: bool,
    /// Check GitHub for updates and download them in the background.
    #[serde(default = "default_true")]
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_HOTKEY.to_owned(),
            paused: false,
            theme: None,
            system_accent: true,
            notifications: true,
            auto_update: true,
        }
    }
}

impl Settings {
    /// Trims the shortcut and rejects values that cannot be registered.
    pub fn validate(&mut self) -> Result<(), SettingsError> {
        self.hotkey = self.hotkey.trim().to_owned();
        if self.hotkey.is_empty() {
            return Err(SettingsError::EmptyHotkey);
        }
        if self.hotkey.chars().any(char::is_whitespace) {
            return Err(SettingsError::HotkeyHasWhitespace);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SettingsError {
    #[error("the hotkey cannot be empty")]
    EmptyHotkey,
    #[error("the hotkey cannot contain whitespace")]
    HotkeyHasWhitespace,
}

/// Formats an accelerator for display, for example `CommandOrControl+Shift+Space`
/// becomes `Ctrl+Shift+Space` on Windows/Linux and `⌘⇧Space` on macOS.
pub fn format_hotkey(accelerator: &str, macos: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    for raw in accelerator.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let label = match (token.to_ascii_lowercase().as_str(), macos) {
            ("commandorcontrol" | "cmdorctrl", false) => "Ctrl".to_owned(),
            ("commandorcontrol" | "cmdorctrl", true) => "⌘".to_owned(),
            ("command" | "cmd", true) => "⌘".to_owned(),
            ("command" | "cmd", false) => "Super".to_owned(),
            ("control" | "ctrl", true) => "⌃".to_owned(),
            ("control" | "ctrl", false) => "Ctrl".to_owned(),
            ("shift", true) => "⇧".to_owned(),
            ("shift", false) => "Shift".to_owned(),
            ("alt" | "option", true) => "⌥".to_owned(),
            ("alt" | "option", false) => "Alt".to_owned(),
            ("super" | "meta", true) => "⌘".to_owned(),
            ("super" | "meta", false) => "Super".to_owned(),
            _ => token.to_owned(),
        };
        parts.push(label);
    }

    if macos {
        parts.concat()
    } else {
        parts.join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_the_documented_hotkey_and_unpaused() {
        let settings = Settings::default();
        assert_eq!(settings.hotkey, DEFAULT_HOTKEY);
        assert!(!settings.paused);
        assert_eq!(settings.theme, None, "theme follows the OS until toggled");
        assert!(settings.system_accent, "system accent is on by default");
        assert!(settings.notifications, "notifications are on by default");
        assert!(settings.auto_update, "automatic updates are on by default");
    }

    #[test]
    fn trims_surrounding_whitespace() {
        let mut settings = Settings {
            hotkey: "  Ctrl+Alt+D  ".to_owned(),
            paused: true,
            ..Settings::default()
        };
        settings.validate().unwrap();
        assert_eq!(settings.hotkey, "Ctrl+Alt+D");
    }

    #[test]
    fn rejects_empty_hotkeys() {
        let mut settings = Settings {
            hotkey: "   ".to_owned(),
            paused: false,
            ..Settings::default()
        };
        assert_eq!(settings.validate(), Err(SettingsError::EmptyHotkey));
    }

    #[test]
    fn rejects_inner_whitespace() {
        let mut settings = Settings {
            hotkey: "Ctrl + Space".to_owned(),
            paused: false,
            ..Settings::default()
        };
        assert_eq!(settings.validate(), Err(SettingsError::HotkeyHasWhitespace));
    }

    #[test]
    fn formats_hotkeys_for_windows_and_linux() {
        assert_eq!(
            format_hotkey("CommandOrControl+Shift+Space", false),
            "Ctrl+Shift+Space"
        );
        assert_eq!(format_hotkey("Ctrl+Alt+D", false), "Ctrl+Alt+D");
        assert_eq!(format_hotkey("Super+Space", false), "Super+Space");
    }

    #[test]
    fn formats_hotkeys_for_macos() {
        assert_eq!(
            format_hotkey("CommandOrControl+Shift+Space", true),
            "⌘⇧Space"
        );
        assert_eq!(format_hotkey("Ctrl+Alt+D", true), "⌃⌥D");
        assert_eq!(format_hotkey("Command+Option+K", true), "⌘⌥K");
    }
}
