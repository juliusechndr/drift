//! Desktop notifications for new inbox files.
//!
//! A [`Toast`] can carry a default action (clicking the notification body) and up
//! to five action buttons. Windows uses a registered AppUserModelID and protocol
//! activations so buttons keep working from Action Center and after a relaunch.
//! Other platforms use `notify-rust` and report button clicks through the same
//! [`AppEvent::Action`] channel.

use std::sync::mpsc::Sender;

use drift_core::{FiledFile, InboxItem, TrashedFile};

use crate::events::{AppEvent, NotifyAction, NotifyActionKind};

#[cfg(not(windows))]
mod other;
#[cfg(windows)]
mod windows;

/// Maximum number of buttons the toast model carries (used by macOS/Linux).
pub const MAX_TOAST_BUTTONS: usize = 5;
/// Windows distributes buttons across a narrow toast; five labels wrap in the
/// middle of words. The four core Inbox decisions stay inline, while Open,
/// Reveal and review remain available from the rest of the pipeline.
#[cfg(windows)]
pub const WINDOWS_TOAST_BUTTONS: usize = 4;
/// Up to this many arrivals in one burst get individual actionable toasts.
pub const INDIVIDUAL_TOAST_LIMIT: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastButton {
    pub label: String,
    pub action: NotifyAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub title: String,
    /// Up to two lines on Windows; other platforms join them with newlines.
    pub lines: Vec<String>,
    /// Invoked by clicking the toast body (or the platform's default action).
    pub default_action: Option<NotifyAction>,
    pub buttons: Vec<ToastButton>,
}

impl Toast {
    pub fn new(title: impl Into<String>, line: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            lines: vec![line.into()],
            default_action: None,
            buttons: Vec::new(),
        }
    }

    pub fn line(mut self, line: impl Into<String>) -> Self {
        if self.lines.len() < 2 {
            self.lines.push(line.into());
        }
        self
    }

    pub fn default_action(mut self, action: NotifyAction) -> Self {
        self.default_action = Some(action);
        self
    }

    pub fn button(mut self, label: impl Into<String>, action: NotifyAction) -> Self {
        if self.buttons.len() < MAX_TOAST_BUTTONS {
            self.buttons.push(ToastButton {
                label: label.into(),
                action,
            });
        }
        self
    }
}

/// What the OS currently allows, when Drift can detect it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationStatus {
    pub available: bool,
    pub message: Option<String>,
}

impl NotificationStatus {
    pub fn available() -> Self {
        Self {
            available: true,
            message: None,
        }
    }
}

/// Registers the Windows AppUserModelID, Start Menu shortcut and URI scheme.
/// A no-op elsewhere. Safe to call more than once.
pub fn prepare() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::prepare()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Shows one notification. Never blocks the caller.
pub fn show(toast: Toast, events: Sender<AppEvent>) {
    #[cfg(windows)]
    {
        let _ = events;
        windows::show(&toast);
    }
    #[cfg(not(windows))]
    {
        other::show(toast, events);
    }
}

/// Reports whether the OS will currently display notifications.
pub fn system_status() -> NotificationStatus {
    #[cfg(windows)]
    {
        windows::system_status()
    }
    #[cfg(not(windows))]
    {
        NotificationStatus::available()
    }
}

/// Opens the OS page where notifications can be enabled for Drift.
pub fn open_system_settings() -> Result<(), String> {
    #[cfg(windows)]
    {
        opener::open("ms-settings:notifications")
            .map_err(|error| format!("Could not open Windows notification settings: {error}"))
    }
    #[cfg(target_os = "macos")]
    {
        opener::open("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
            .map_err(|error| format!("Could not open Notification settings: {error}"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("Open your desktop's notification settings to allow Drift to show alerts.".to_owned())
    }
}

/// Builds the toast(s) for one debounced batch of genuinely new inbox files.
pub fn build_arrival_toasts(items: &[InboxItem]) -> Vec<Toast> {
    if items.is_empty() {
        return Vec::new();
    }
    if items.len() > INDIVIDUAL_TOAST_LIMIT {
        let mut toast = Toast::new(
            format!("{} new files arrived", items.len()),
            "Open Drift to review them.",
        )
        .default_action(NotifyAction::review_inbox())
        .button("Review in Drift", NotifyAction::review_inbox());
        let preview = items
            .iter()
            .take(3)
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if items.len() > 3 {
            toast = toast.line(format!("{preview}, and {} more", items.len() - 3));
        } else {
            toast = toast.line(preview);
        }
        return vec![toast];
    }
    items.iter().map(arrival_toast).collect()
}

fn arrival_toast(item: &InboxItem) -> Toast {
    let mut meta = format!(
        "New file in {} · {}",
        item.folder_name,
        format_size(item.size_bytes)
    );
    if let Some(duplicate) = &item.duplicate {
        meta.push_str(&format!(" · Duplicate of {}", duplicate.of_name));
    }

    let detail = match &item.suggestion {
        Some(suggestion) if suggestion.renamed => format!(
            "Suggested: {} as {} · {}",
            suggestion.destination_display, suggestion.suggested_name, suggestion.rule_name
        ),
        Some(suggestion) => format!(
            "Suggested: {} · {}",
            suggestion.destination_display, suggestion.rule_name
        ),
        None => "No matching rule — choose a folder or ignore.".to_owned(),
    };

    let id = item.id;
    let mut toast = Toast::new(item.name.clone(), meta)
        .line(detail)
        .default_action(NotifyAction::new(NotifyActionKind::Review, id));

    if item.suggestion.is_some() {
        toast = toast
            .button("File", NotifyAction::new(NotifyActionKind::File, id))
            .button("Choose", NotifyAction::new(NotifyActionKind::Choose, id))
            .button("Ignore", NotifyAction::new(NotifyActionKind::Ignore, id))
            .button("Trash", NotifyAction::new(NotifyActionKind::Trash, id))
            .button("Open", NotifyAction::new(NotifyActionKind::Open, id));
    } else {
        toast = toast
            .button("Choose", NotifyAction::new(NotifyActionKind::Choose, id))
            .button("Ignore", NotifyAction::new(NotifyActionKind::Ignore, id))
            .button("Trash", NotifyAction::new(NotifyActionKind::Trash, id))
            .button("Open", NotifyAction::new(NotifyActionKind::Open, id))
            .button("Reveal", NotifyAction::new(NotifyActionKind::Reveal, id));
    }
    toast
}

/// Confirmation shown after a notification's File button moved the file.
pub fn filed_toast(filed: &FiledFile, target_name: &str) -> Toast {
    let detail = if target_name != filed.original_name {
        format!(
            "Moved to {} as {target_name} · {}",
            filed.destination_display, filed.rule_name
        )
    } else {
        format!(
            "Moved to {} · {}",
            filed.destination_display, filed.rule_name
        )
    };
    Toast::new(format!("Filed “{}”", filed.original_name), detail)
        .default_action(NotifyAction::review_inbox())
        .button(
            "Undo",
            NotifyAction::new(NotifyActionKind::Undo, filed.operation_id),
        )
}

/// Confirmation shown after a notification's Trash button ran.
pub fn trashed_toast(trashed: &TrashedFile) -> Toast {
    Toast::new(
        format!("Moved “{}” to Trash", trashed.original_name),
        "Choose Undo to restore it.",
    )
    .default_action(NotifyAction::review_inbox())
    .button(
        "Undo",
        NotifyAction::new(NotifyActionKind::Undo, trashed.operation_id),
    )
}

pub fn restored_toast(name: &str) -> Toast {
    Toast::new(
        format!("Restored “{name}”"),
        "The file is back where it was.",
    )
    .default_action(NotifyAction::review_inbox())
}

pub fn error_toast(title: impl Into<String>, detail: impl Into<String>) -> Toast {
    Toast::new(title, detail).default_action(NotifyAction::review_inbox())
}

pub fn test_toast() -> Toast {
    Toast::new(
        "Drift notifications are working",
        "New files will appear like this, with actions you can take right away.",
    )
    .default_action(NotifyAction::review_inbox())
    .button("Review in Drift", NotifyAction::review_inbox())
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let formatted = if value >= 100.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}").trim_end_matches(".0").to_owned()
    };
    format!("{formatted} {}", units[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use drift_core::{DuplicateLocation, DuplicateView, FileKind, SuggestionView};

    fn item(id: i64, name: &str, suggested: bool) -> InboxItem {
        InboxItem {
            id,
            name: name.to_owned(),
            folder_id: 1,
            folder_name: "Downloads".to_owned(),
            path: format!("/home/me/Downloads/{name}"),
            kind: FileKind::Document,
            ext: "pdf".to_owned(),
            size_bytes: 2_400_000,
            detected_at_ms: 100,
            modified_at_ms: 50,
            suggestion: suggested.then(|| SuggestionView {
                rule_name: "Invoices".to_owned(),
                priority: 100,
                destination_dir: "/home/me/Documents/Finance".to_owned(),
                destination_display: "~/Documents/Finance".to_owned(),
                suggested_name: name.to_owned(),
                renamed: false,
            }),
            duplicate: None,
        }
    }

    #[test]
    fn single_toast_offers_inbox_actions_and_defaults_to_review() {
        let toasts = build_arrival_toasts(&[item(7, "invoice.pdf", true)]);
        assert_eq!(toasts.len(), 1);
        let toast = &toasts[0];
        assert_eq!(toast.title, "invoice.pdf");
        assert_eq!(
            toast.default_action,
            Some(NotifyAction::new(NotifyActionKind::Review, 7))
        );
        let labels: Vec<&str> = toast.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["File", "Choose", "Ignore", "Trash", "Open"]);
        assert!(toast.lines[0].contains("Downloads"));
        assert!(toast.lines[1].contains("~/Documents/Finance"));
        assert!(toast.lines[1].contains("Invoices"));
    }

    #[test]
    fn no_rule_toast_swaps_file_for_reveal() {
        let toasts = build_arrival_toasts(&[item(8, "mystery.bin", false)]);
        let labels: Vec<&str> = toasts[0].buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Choose", "Ignore", "Trash", "Open", "Reveal"]);
        assert!(toasts[0].lines[1].contains("No matching rule"));
    }

    #[test]
    fn duplicate_information_is_in_the_toast() {
        let mut duplicate = item(9, "invoice copy.pdf", true);
        duplicate.duplicate = Some(DuplicateView {
            of_name: "invoice.pdf".to_owned(),
            of_path: "/home/me/Downloads/invoice.pdf".to_owned(),
            location: DuplicateLocation::Watched,
        });
        let toasts = build_arrival_toasts(&[duplicate]);
        assert!(toasts[0].lines[0].contains("Duplicate of invoice.pdf"));
    }

    #[test]
    fn bursts_up_to_three_are_individual_and_larger_batches_are_condensed() {
        let three = vec![
            item(1, "a.pdf", true),
            item(2, "b.pdf", true),
            item(3, "c.pdf", false),
        ];
        assert_eq!(build_arrival_toasts(&three).len(), 3);

        let mut four = three;
        four.push(item(4, "d.pdf", true));
        let toasts = build_arrival_toasts(&four);
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].title, "4 new files arrived");
        assert_eq!(toasts[0].default_action, Some(NotifyAction::review_inbox()));
        assert_eq!(toasts[0].buttons.len(), 1);
        assert_eq!(toasts[0].lines[1], "a.pdf, b.pdf, c.pdf, and 1 more");
    }

    #[test]
    fn filed_and_trashed_confirmations_offer_undo() {
        let filed = FiledFile {
            operation_id: 5,
            original_name: "invoice.pdf".to_owned(),
            target_name: "invoice (1).pdf".to_owned(),
            destination_dir: "/home/me/Documents/Finance".to_owned(),
            destination_display: "~/Documents/Finance".to_owned(),
            target_path: "/home/me/Documents/Finance/invoice (1).pdf".to_owned(),
            rule_name: "Invoices".to_owned(),
        };
        let toast = filed_toast(&filed, &filed.target_name);
        assert_eq!(toast.title, "Filed “invoice.pdf”");
        assert!(toast.lines[0].contains("as invoice (1).pdf"));
        assert_eq!(
            toast.buttons[0].action,
            NotifyAction::new(NotifyActionKind::Undo, 5)
        );

        let trashed = TrashedFile {
            operation_id: 11,
            original_name: "notes.txt".to_owned(),
        };
        let toast = trashed_toast(&trashed);
        assert!(toast.title.contains("Trash"));
        assert_eq!(
            toast.buttons[0].action,
            NotifyAction::new(NotifyActionKind::Undo, 11)
        );
    }

    #[test]
    fn buttons_never_exceed_the_windows_limit() {
        let mut toast = Toast::new("t", "l");
        for index in 0..8 {
            toast = toast.button(format!("b{index}"), NotifyAction::review_inbox());
        }
        assert_eq!(toast.buttons.len(), MAX_TOAST_BUTTONS);
    }
}
