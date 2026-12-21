use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Coarse category used for palette icons and, from M2 onward, rule matchers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Image,
    Document,
    Archive,
    Installer,
    Audio,
    Video,
    Code,
    Other,
}

impl FileKind {
    /// Stable lowercase name, also used as the database representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Document => "document",
            Self::Archive => "archive",
            Self::Installer => "installer",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Code => "code",
            Self::Other => "other",
        }
    }

    /// Parses [`Self::as_str`] output; unknown values map to `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "image" => Some(Self::Image),
            "document" => Some(Self::Document),
            "archive" => Some(Self::Archive),
            "installer" => Some(Self::Installer),
            "audio" => Some(Self::Audio),
            "video" => Some(Self::Video),
            "code" => Some(Self::Code),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    /// Guesses the kind from a file extension (with or without a leading dot, any case).
    ///
    /// Returns `None` for unknown extensions so callers can fall back to inspecting the
    /// file's magic bytes. Extension-first keeps `.docx` a document instead of an archive
    /// (both are ZIP containers).
    pub fn from_extension(ext: &str) -> Option<Self> {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        let kind = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "heic"
            | "heif" | "avif" | "ico" | "psd" => Self::Image,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
            | "rtf" | "txt" | "md" | "markdown" | "csv" | "tsv" | "epub" | "mobi" | "pages"
            | "numbers" | "key" | "tex" | "log" => Self::Document,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" | "cab" => {
                Self::Archive
            }
            "exe" | "msi" | "msix" | "msixbundle" | "appx" | "dmg" | "pkg" | "deb" | "rpm"
            | "apk" | "appimage" => Self::Installer,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "opus" | "wma" | "aiff" | "mid"
            | "midi" => Self::Audio,
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg"
            | "3gp" => Self::Video,
            "rs" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "json" | "jsonc"
            | "toml" | "yaml" | "yml" | "xml" | "html" | "htm" | "css" | "scss" | "c" | "h"
            | "cpp" | "hpp" | "cc" | "cs" | "java" | "kt" | "go" | "rb" | "php" | "sh" | "bash"
            | "zsh" | "ps1" | "bat" | "cmd" | "sql" | "swift" | "lua" | "dart" | "vue"
            | "svelte" | "ipynb" => Self::Code,
            _ => return None,
        };
        Some(kind)
    }
}

/// Lowercased suffixes of in-progress downloads and archives; these are ignored until
/// the client renames the file to its real name.
const PARTIAL_SUFFIXES: &[&str] = &[
    ".crdownload",
    ".part",
    ".partial",
    ".download",
    ".opdownload",
    ".filepart",
    ".tmp",
    ".temp",
    ".!ut",
    ".!qb",
    ".bc!",
    ".aria2",
];

/// Exact (lowercased) names of OS housekeeping files that should never enter the inbox.
const IGNORED_NAMES: &[&str] = &["desktop.ini", "thumbs.db", "ehthumbs.db"];

const MAX_TOKENS: usize = 32;

/// Returns the lowercased extension of a file name without the dot, or an empty string
/// when there is none. Hidden files such as `.gitignore` have no extension.
pub fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// Splits the file stem into lowercase alphanumeric tokens, deduplicated in first-seen
/// order. `Q3 Invoice (Final).pdf` becomes `["q3", "invoice", "final"]`. These feed
/// search and, from M2, learned rules.
pub fn tokenize_name(name: &str) -> Vec<String> {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(name);

    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in stem.chars() {
        if ch.is_alphanumeric() {
            current.extend(ch.to_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    let mut seen = HashSet::new();
    tokens.retain(|token| seen.insert(token.clone()));
    tokens.truncate(MAX_TOKENS);
    tokens
}

/// True for names Drift should never treat as arrivals: hidden dotfiles, Office lock
/// files (`~$...`), OS housekeeping files, and in-progress download/archive temp files
/// such as `.crdownload`, `.part`, or `.tmp`. Browsers rename these to the real name when
/// the download finishes, which is what triggers analysis.
pub fn is_ignored_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.is_empty()
        || lower.starts_with('.')
        || lower.starts_with("~$")
        || IGNORED_NAMES.contains(&lower.as_str())
        || PARTIAL_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_is_lowercased_and_missing_is_empty() {
        assert_eq!(extension_of("Report.PDF"), "pdf");
        assert_eq!(extension_of("archive.tar.gz"), "gz");
        assert_eq!(extension_of("README"), "");
        assert_eq!(extension_of(".gitignore"), "");
    }

    #[test]
    fn kind_round_trips_through_its_string_form() {
        for kind in [
            FileKind::Image,
            FileKind::Document,
            FileKind::Archive,
            FileKind::Installer,
            FileKind::Audio,
            FileKind::Video,
            FileKind::Code,
            FileKind::Other,
        ] {
            assert_eq!(FileKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(FileKind::parse("nonsense"), None);
    }

    #[test]
    fn classifies_common_extensions() {
        assert_eq!(FileKind::from_extension("PNG"), Some(FileKind::Image));
        assert_eq!(FileKind::from_extension(".docx"), Some(FileKind::Document));
        assert_eq!(FileKind::from_extension("gz"), Some(FileKind::Archive));
        assert_eq!(FileKind::from_extension("msi"), Some(FileKind::Installer));
        assert_eq!(FileKind::from_extension("mp3"), Some(FileKind::Audio));
        assert_eq!(FileKind::from_extension("mkv"), Some(FileKind::Video));
        assert_eq!(FileKind::from_extension("rs"), Some(FileKind::Code));
        assert_eq!(FileKind::from_extension("xyz"), None);
    }

    #[test]
    fn tokenizes_file_stems_into_lowercase_unique_tokens() {
        assert_eq!(
            tokenize_name("Q3 Invoice (Final) - invoice.pdf"),
            ["q3", "invoice", "final"]
        );
        assert_eq!(
            tokenize_name("IMG_2026-12-21.png"),
            ["img", "2026", "12", "21"]
        );
        assert_eq!(tokenize_name("noext"), ["noext"]);
        assert_eq!(tokenize_name("..."), Vec::<String>::new());
    }

    #[test]
    fn ignores_partial_downloads_and_os_noise() {
        for name in [
            "setup.exe.crdownload",
            "movie.mp4.part",
            "big.zip.PART",
            "archive.tar.gz.!qb",
            ".DS_Store",
            ".gitignore",
            "~$budget.docx",
            "Thumbs.db",
            "desktop.ini",
            "notes.tmp",
            "",
        ] {
            assert!(is_ignored_name(name), "{name} should be ignored");
        }
    }

    #[test]
    fn keeps_ordinary_file_names() {
        for name in [
            "setup.exe",
            "Budget 2026.xlsx",
            "important.tmp.pdf",
            "photo.png",
            "README",
            "desktop.ini.pdf",
        ] {
            assert!(!is_ignored_name(name), "{name} should not be ignored");
        }
    }
}
