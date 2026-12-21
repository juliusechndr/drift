use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use drift_core::{FileKind, extension_of, tokenize_name};
use thiserror::Error;

/// Metadata extracted from a finished file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedFile {
    pub name: String,
    /// Lowercased extension without the dot, or empty when there is none.
    pub ext: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_ms: i64,
    pub tokens: Vec<String>,
}

/// Cheap identity of a file, enough for the stability gate to tell whether it is still
/// being written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSnapshot {
    pub size_bytes: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Error)]
pub enum ProbeError {
    #[error("could not inspect `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{path}` is not a regular file")]
    NotAFile { path: PathBuf },
}

impl ProbeError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
    }
}

/// Milliseconds since the Unix epoch; 0 for clocks set before 1970.
pub fn system_time_to_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

/// Current wall-clock time in milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    system_time_to_ms(SystemTime::now())
}

/// Reads the metadata the stability gate needs. Returns `Ok(None)` when the path exists
/// but is not a regular file (a directory or a device); `Err(NotFound)` when it is gone.
pub fn snapshot_regular_file(path: &Path) -> io::Result<Option<FileSnapshot>> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Ok(None);
    }
    let modified_ms = meta.modified().map(system_time_to_ms).unwrap_or(0);
    Ok(Some(FileSnapshot {
        size_bytes: meta.len(),
        modified_ms,
    }))
}

/// Inspects a finished file: name, extension, kind, size, modification time, and name
/// tokens. The kind comes from the extension when it is known, and from magic bytes for
/// extensionless or unusual files (e.g. a PNG saved without a suffix).
pub fn probe_file(path: &Path) -> Result<ProbedFile, ProbeError> {
    let meta = fs::metadata(path).map_err(|source| ProbeError::Io {
        path: path.to_owned(),
        source,
    })?;
    if !meta.is_file() {
        return Err(ProbeError::NotAFile {
            path: path.to_owned(),
        });
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ProbeError::NotAFile {
            path: path.to_owned(),
        })?
        .to_owned();

    let ext = extension_of(&name);
    let kind = FileKind::from_extension(&ext).unwrap_or_else(|| magic_kind(path));
    let modified_ms = meta.modified().map(system_time_to_ms).unwrap_or(0);
    let tokens = tokenize_name(&name);

    Ok(ProbedFile {
        name,
        ext,
        kind,
        size_bytes: meta.len(),
        modified_ms,
        tokens,
    })
}

/// Falls back to magic bytes when the extension is missing or unknown. A read failure is
/// not fatal: the file is still listed, just as `Other`.
fn magic_kind(path: &Path) -> FileKind {
    match infer::get_from_path(path) {
        Ok(Some(kind)) => kind_from_matcher(kind.matcher_type(), kind.mime_type()),
        Ok(None) => FileKind::Other,
        Err(err) => {
            tracing::debug!(
                path = %path.display(),
                error = %err,
                "magic-byte detection failed; using Other"
            );
            FileKind::Other
        }
    }
}

fn kind_from_matcher(matcher: infer::MatcherType, mime: &str) -> FileKind {
    use infer::MatcherType;
    match matcher {
        MatcherType::Image => FileKind::Image,
        MatcherType::Audio => FileKind::Audio,
        MatcherType::Video => FileKind::Video,
        MatcherType::Archive => FileKind::Archive,
        MatcherType::Doc | MatcherType::Book | MatcherType::Text => FileKind::Document,
        MatcherType::App => match mime {
            "application/wasm" | "application/x-sh" | "application/x-javascript" => FileKind::Code,
            "application/x-executable"
            | "application/vnd.microsoft.portable-executable"
            | "application/x-mach-binary"
            | "application/x-msdownload" => FileKind::Installer,
            _ => FileKind::Other,
        },
        MatcherType::Font | MatcherType::Custom => FileKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    #[test]
    fn classifies_by_extension_and_extracts_metadata() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("Q3 Invoice (Final) - invoice.PDF");
        fs::write(&path, b"hello").unwrap();

        let probed = probe_file(&path).unwrap();

        assert_eq!(probed.name, "Q3 Invoice (Final) - invoice.PDF");
        assert_eq!(probed.ext, "pdf");
        assert_eq!(probed.kind, FileKind::Document);
        assert_eq!(probed.size_bytes, 5);
        assert_eq!(probed.tokens, ["q3", "invoice", "final"]);
        assert!(probed.modified_ms > 0);
    }

    #[test]
    fn falls_back_to_magic_bytes_when_the_extension_is_unknown() {
        let dir = tempdir().unwrap();
        let extensionless = dir.path().join("screenshot");
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(&[0u8; 16]);
        fs::write(&extensionless, &bytes).unwrap();

        let probed = probe_file(&extensionless).unwrap();

        assert_eq!(probed.ext, "");
        assert_eq!(probed.kind, FileKind::Image);
        assert_eq!(probed.size_bytes, bytes.len() as u64);
        assert_eq!(probed.tokens, ["screenshot"]);
    }

    #[test]
    fn extension_wins_over_container_magic_for_office_documents() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("budget.docx");
        // ZIP local-file header; magic alone would call this an archive.
        fs::write(&path, b"PK\x03\x04rest").unwrap();

        let probed = probe_file(&path).unwrap();

        assert_eq!(probed.kind, FileKind::Document);
    }

    #[test]
    fn snapshot_requires_a_regular_file_and_reports_missing_paths() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("data.bin");
        fs::write(&file, b"abc").unwrap();

        let first = snapshot_regular_file(&file).unwrap().unwrap();
        assert_eq!(first.size_bytes, 3);

        let mut handle = fs::OpenOptions::new().append(true).open(&file).unwrap();
        handle.write_all(b"defg").unwrap();
        drop(handle);
        let second = snapshot_regular_file(&file).unwrap().unwrap();
        assert_eq!(second.size_bytes, 7);

        assert!(snapshot_regular_file(dir.path()).unwrap().is_none());
        let missing = snapshot_regular_file(&dir.path().join("nope")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }
}
