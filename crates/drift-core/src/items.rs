use serde::{Deserialize, Serialize};

use crate::files::FileKind;

/// A folder the user asked Drift to watch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedFolder {
    pub id: i64,
    /// Last path component, used as the short label in the desktop UI.
    pub name: String,
    /// Canonical absolute path on disk.
    pub path: String,
    pub added_at_ms: i64,
    /// True when the directory is not reachable right now. The store never touches the
    /// filesystem, so values coming straight from it always have this as `false`; the
    /// service fills it in when listing folders.
    pub missing: bool,
}

/// The rule match computed for a pending file, ready for display and approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionView {
    pub rule_name: String,
    pub priority: i32,
    /// Absolute destination directory (already rendered and normalized for this platform).
    pub destination_dir: String,
    /// Destination with the home directory shortened to `~`, for display.
    pub destination_display: String,
    /// Final file name at the destination, including any ` (1)` collision suffix.
    pub suggested_name: String,
    /// True when `suggested_name` differs from the file's current name.
    pub renamed: bool,
}

/// A file waiting in the inbox, enriched with its folder and current rule suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    pub id: i64,
    pub name: String,
    pub folder_id: i64,
    pub folder_name: String,
    pub path: String,
    pub kind: FileKind,
    pub ext: String,
    pub size_bytes: u64,
    /// When Drift first noticed the finished file.
    pub detected_at_ms: i64,
    /// Last modification time reported by the filesystem.
    pub modified_at_ms: i64,
    /// Current best rule match, or `None` when no rule applies yet.
    #[serde(default)]
    pub suggestion: Option<SuggestionView>,
    /// A byte-identical file already tracked or filed, once lazily verified.
    #[serde(default)]
    pub duplicate: Option<DuplicateView>,
}

/// Where a duplicate match lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DuplicateLocation {
    /// A file already in a watched folder (pending or baseline).
    Watched,
    /// A previously filed copy at a rule destination.
    Filed,
}

/// A byte-identical file found for an inbox item via lazy BLAKE3 hashing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateView {
    pub of_name: String,
    pub of_path: String,
    pub location: DuplicateLocation,
}

/// Result of trashing a pending file; `operation_id` reverses it from the recycle bin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashedFile {
    pub operation_id: i64,
    pub original_name: String,
}

/// One row of the History tab. Moves and trashes share the journal; payload fields are
/// flattened into display-ready values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    /// `"move"` or `"trash"`.
    pub kind: String,
    /// `"done"`, `"undone"`, `"failed"`, or `"pending"`.
    pub status: String,
    pub file_name: String,
    pub from_path: String,
    /// Final destination for moves; absent for trashes.
    pub to_path: Option<String>,
    /// Destination shortened with `~` for moves.
    pub destination_display: Option<String>,
    /// Rule that produced the destination; absent for manual moves and trashes.
    pub rule_name: Option<String>,
    pub created_at_ms: i64,
    pub completed_at_ms: Option<i64>,
    pub undone_at_ms: Option<i64>,
    /// True for completed operations that undo currently supports.
    pub can_undo: bool,
}

/// Result of approving a file: where it went and the journal entry that can undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiledFile {
    pub operation_id: i64,
    /// Name of the file before filing.
    pub original_name: String,
    /// Name at the destination (differs when a filename template or collision suffix applied).
    pub target_name: String,
    /// Absolute destination directory.
    pub destination_dir: String,
    /// Destination directory with the home directory shortened to `~`.
    pub destination_display: String,
    /// Full path of the filed file.
    pub target_path: String,
    pub rule_name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_items_serialize_with_camel_case_keys() {
        let item = InboxItem {
            id: 7,
            name: "invoice.pdf".to_owned(),
            folder_id: 1,
            folder_name: "Downloads".to_owned(),
            path: "/home/me/Downloads/invoice.pdf".to_owned(),
            kind: FileKind::Document,
            ext: "pdf".to_owned(),
            size_bytes: 2048,
            detected_at_ms: 100,
            modified_at_ms: 50,
            suggestion: Some(SuggestionView {
                rule_name: "Invoices".to_owned(),
                priority: 100,
                destination_dir: "/home/me/Documents/Finance/2026".to_owned(),
                destination_display: "~/Documents/Finance/2026".to_owned(),
                suggested_name: "invoice.pdf".to_owned(),
                renamed: false,
            }),
            duplicate: Some(DuplicateView {
                of_name: "invoice.pdf".to_owned(),
                of_path: "/home/me/Downloads/invoice.pdf".to_owned(),
                location: DuplicateLocation::Watched,
            }),
        };
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["folderName"], "Downloads");
        assert_eq!(json["folderId"], 1);
        assert_eq!(json["sizeBytes"], 2048);
        assert_eq!(json["detectedAtMs"], 100);
        assert_eq!(json["kind"], "document");
        assert_eq!(json["suggestion"]["ruleName"], "Invoices");
        assert_eq!(
            json["suggestion"]["destinationDisplay"],
            "~/Documents/Finance/2026"
        );
        assert_eq!(json["suggestion"]["suggestedName"], "invoice.pdf");
        assert_eq!(json["suggestion"]["renamed"], false);
        assert_eq!(json["duplicate"]["ofName"], "invoice.pdf");
        assert_eq!(json["duplicate"]["location"], "watched");
    }

    #[test]
    fn filed_files_serialize_with_camel_case_keys() {
        let filed = FiledFile {
            operation_id: 3,
            original_name: "invoice.pdf".to_owned(),
            target_name: "invoice.pdf".to_owned(),
            destination_dir: "/home/me/Documents/Finance/2026".to_owned(),
            destination_display: "~/Documents/Finance/2026".to_owned(),
            target_path: "/home/me/Documents/Finance/2026/invoice.pdf".to_owned(),
            rule_name: "Invoices".to_owned(),
        };
        let json = serde_json::to_value(&filed).unwrap();
        assert_eq!(json["operationId"], 3);
        assert_eq!(json["originalName"], "invoice.pdf");
        assert_eq!(json["targetName"], "invoice.pdf");
        assert_eq!(json["destinationDisplay"], "~/Documents/Finance/2026");
        assert_eq!(
            json["targetPath"],
            "/home/me/Documents/Finance/2026/invoice.pdf"
        );
        assert_eq!(json["ruleName"], "Invoices");
    }

    #[test]
    fn history_and_trash_dtos_serialize_with_camel_case_keys() {
        let entry = HistoryEntry {
            id: 4,
            kind: "move".to_owned(),
            status: "done".to_owned(),
            file_name: "invoice.pdf".to_owned(),
            from_path: "/home/me/Downloads/invoice.pdf".to_owned(),
            to_path: Some("/home/me/Documents/Finance/2026/invoice.pdf".to_owned()),
            destination_display: Some("~/Documents/Finance/2026/invoice.pdf".to_owned()),
            rule_name: Some("Invoices".to_owned()),
            created_at_ms: 10,
            completed_at_ms: Some(20),
            undone_at_ms: None,
            can_undo: true,
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(json["fileName"], "invoice.pdf");
        assert_eq!(json["fromPath"], "/home/me/Downloads/invoice.pdf");
        assert_eq!(
            json["toPath"],
            "/home/me/Documents/Finance/2026/invoice.pdf"
        );
        assert_eq!(
            json["destinationDisplay"],
            "~/Documents/Finance/2026/invoice.pdf"
        );
        assert_eq!(json["ruleName"], "Invoices");
        assert_eq!(json["completedAtMs"], 20);
        assert_eq!(json["canUndo"], true);

        let trashed = TrashedFile {
            operation_id: 9,
            original_name: "notes.txt".to_owned(),
        };
        let json = serde_json::to_value(&trashed).unwrap();
        assert_eq!(json["operationId"], 9);
        assert_eq!(json["originalName"], "notes.txt");
    }
}
