use serde::{Deserialize, Serialize};

/// Snapshot of what the palette needs to render, sent on startup and whenever it changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    /// True when the user paused watching.
    pub paused: bool,
    /// Shortcut currently bound to toggle the palette (Tauri accelerator syntax).
    pub hotkey: String,
    /// The same shortcut formatted for people, e.g. `Ctrl+Shift+Space`.
    pub hotkey_label: String,
    /// False when the OS refused the hotkey (already taken, or no global hotkeys on Wayland).
    pub hotkey_registered: bool,
    /// Number of folders currently watched.
    pub watched_folder_count: usize,
    /// Number of files waiting for a decision in the palette.
    pub inbox_count: usize,
    /// True when the OS is configured to start Drift at login.
    pub autostart_enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_with_camel_case_keys_for_the_frontend() {
        let status = AppStatus {
            paused: true,
            hotkey: "Ctrl+Alt+D".to_owned(),
            hotkey_label: "Ctrl+Alt+D".to_owned(),
            hotkey_registered: true,
            watched_folder_count: 2,
            inbox_count: 3,
            autostart_enabled: true,
        };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["hotkeyLabel"], "Ctrl+Alt+D");
        assert_eq!(json["hotkeyRegistered"], true);
        assert_eq!(json["watchedFolderCount"], 2);
        assert_eq!(json["inboxCount"], 3);
        assert_eq!(json["autostartEnabled"], true);
    }
}
