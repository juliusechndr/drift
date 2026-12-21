use serde::{Deserialize, Serialize};

use crate::files::FileKind;

/// A folder the user asked Drift to watch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedFolder {
    pub id: i64,
    /// Last path component, used as the short label in the palette.
    pub name: String,
    /// Canonical absolute path on disk.
    pub path: String,
    pub added_at_ms: i64,
    /// True when the directory is not reachable right now. The store never touches the
    /// filesystem, so values coming straight from it always have this as `false`; the
    /// service fills it in when listing folders.
    pub missing: bool,
}

/// A file waiting in the inbox, enriched with the folder it arrived in.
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
        };
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["folderName"], "Downloads");
        assert_eq!(json["folderId"], 1);
        assert_eq!(json["sizeBytes"], 2048);
        assert_eq!(json["detectedAtMs"], 100);
        assert_eq!(json["kind"], "document");
    }
}
