use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How a file reached its destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveMethod {
    /// Same volume: the OS renamed the file in place.
    Renamed,
    /// Different volumes: the bytes were copied, verified, and the source removed.
    Copied,
}

/// Returns `dir/file_name`, or the first free `dir/stem (1).ext`, `dir/stem (2).ext`, …
/// so a destination that already exists is never chosen.
pub fn plan_unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let first = dir.join(file_name);
    if !first.exists() {
        return first;
    }

    let name_path = Path::new(file_name);
    let stem = name_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name);
    let ext = name_path.extension().and_then(|ext| ext.to_str());

    for number in 1..=9999u32 {
        let candidate_name = match ext {
            Some(ext) => format!("{stem} ({number}).{ext}"),
            None => format!("{stem} ({number})"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }

    // A directory with ten thousand same-named files: fall back to a timestamp.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    match ext {
        Some(ext) => dir.join(format!("{stem} ({nanos}).{ext}")),
        None => dir.join(format!("{stem} ({nanos})")),
    }
}

/// Moves `source` to `destination` without replacing an existing destination file.
///
/// Same-volume moves are a plain rename. If the OS reports that the paths are on
/// different volumes, the file is copied into an exclusive temp file beside the
/// destination, flushed, size-checked, renamed into place, and only then is the source
/// removed. Errors leave the source in place and clean up any temp file.
pub fn move_no_replace(source: &Path, destination: &Path) -> io::Result<MoveMethod> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the destination already exists",
        ));
    }

    match fs::rename(source, destination) {
        Ok(()) => Ok(MoveMethod::Renamed),
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            copy_then_remove(source, destination)?;
            Ok(MoveMethod::Copied)
        }
        Err(err) => Err(err),
    }
}

fn copy_then_remove(source: &Path, destination: &Path) -> io::Result<()> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let source_size = fs::metadata(source)?.len();

    // Reserve an exclusive temp file next to the destination so the final rename stays
    // on one volume and cannot clash with a concurrent file.
    let mut reserved = None;
    for attempt in 0..100u32 {
        let candidate = parent.join(format!(
            ".{file_name}.drift-part-{}-{attempt}",
            std::process::id()
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(writer) => {
                reserved = Some((candidate, writer));
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    let Some((temp_path, writer)) = reserved else {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve a temporary file beside the destination",
        ));
    };

    match finish_copy(source, destination, &temp_path, writer, source_size) {
        Ok(()) => match fs::remove_file(source) {
            Ok(()) => Ok(()),
            Err(err) => {
                // The copy succeeded but the source could not be removed; remove the copy
                // so a retry starts from a clean slate.
                let _ = fs::remove_file(destination);
                Err(err)
            }
        },
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            Err(err)
        }
    }
}

fn finish_copy(
    source: &Path,
    destination: &Path,
    temp_path: &Path,
    mut writer: fs::File,
    source_size: u64,
) -> io::Result<()> {
    let mut reader = fs::File::open(source)?;
    io::copy(&mut reader, &mut writer)?;
    writer.sync_all()?;
    drop(writer);

    let copied_size = fs::metadata(temp_path)?.len();
    if copied_size != source_size {
        return Err(io::Error::other(format!(
            "copy size mismatch: expected {source_size} bytes, got {copied_size}"
        )));
    }
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the destination already exists",
        ));
    }
    fs::rename(temp_path, destination)
}

/// Directories from the shallowest to the deepest that do not exist yet on the way to
/// `dir`. Used to create a destination and to remember what an undo may remove again.
pub fn missing_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    let mut cursor = dir;
    while !cursor.exists() {
        missing.push(cursor.to_path_buf());
        match cursor.parent() {
            Some(parent) if parent != cursor => cursor = parent,
            _ => break,
        }
    }
    missing.reverse();
    missing
}

/// Removes directories recorded by [`missing_dirs`], deepest first. Directories that
/// already contain something (or were removed by someone else) are left alone.
pub fn remove_empty_dirs(dirs: &[PathBuf]) {
    for dir in dirs.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
}

/// Writes `bytes` to `path` through a flushed temp file beside it and a rename, creating
/// parent directories when needed. On Windows the existing file is removed just before
/// the rename because `rename` cannot replace it there.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_sibling(path);
    let result = (|| -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{name}.drift-tmp-{}", std::process::id()))
}

fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        match fs::rename(from, to) {
            Ok(()) => Ok(()),
            Err(_) if to.exists() => {
                fs::remove_file(to)?;
                fs::rename(from, to)
            }
            Err(err) => Err(err),
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn unique_plan_keeps_free_names_and_numbers_collisions() {
        let dir = tempdir().unwrap();
        assert_eq!(
            plan_unique_path(dir.path(), "report.pdf"),
            dir.path().join("report.pdf")
        );

        fs::write(dir.path().join("report.pdf"), b"one").unwrap();
        assert_eq!(
            plan_unique_path(dir.path(), "report.pdf"),
            dir.path().join("report (1).pdf")
        );

        fs::write(dir.path().join("report (1).pdf"), b"two").unwrap();
        assert_eq!(
            plan_unique_path(dir.path(), "report.pdf"),
            dir.path().join("report (2).pdf")
        );

        // Extensionless names and multi-dot names keep their shape.
        fs::write(dir.path().join("notes"), b"x").unwrap();
        assert_eq!(
            plan_unique_path(dir.path(), "notes"),
            dir.path().join("notes (1)")
        );
        fs::write(dir.path().join("archive.tar.gz"), b"x").unwrap();
        assert_eq!(
            plan_unique_path(dir.path(), "archive.tar.gz"),
            dir.path().join("archive.tar (1).gz")
        );
    }

    #[test]
    fn move_renames_within_a_volume_and_never_replaces() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("source.txt");
        fs::write(&source, b"payload").unwrap();
        let destination = dir.path().join("nested").join("target.txt");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();

        assert_eq!(
            move_no_replace(&source, &destination).unwrap(),
            MoveMethod::Renamed
        );
        assert!(!source.exists());
        assert_eq!(fs::read(&destination).unwrap(), b"payload");

        // Existing destination: refused, both files untouched.
        let second = dir.path().join("second.txt");
        fs::write(&second, b"new content").unwrap();
        let error = move_no_replace(&second, &destination).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&second).unwrap(), b"new content");
        assert_eq!(fs::read(&destination).unwrap(), b"payload");

        // Missing source surfaces as NotFound.
        let error = move_no_replace(&dir.path().join("missing.txt"), &dir.path().join("x.txt"))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn copy_fallback_copies_content_and_cleans_up_on_conflict() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let bytes: Vec<u8> = (0..4096u32).map(|value| (value % 251) as u8).collect();
        fs::write(&source, &bytes).unwrap();
        let destination = dir.path().join("copy.bin");

        let parent = dir.path();
        let temp = parent.join("copy.tmp");
        let writer = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .unwrap();
        finish_copy(&source, &destination, &temp, writer, bytes.len() as u64).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), bytes);
        assert!(!temp.exists());
        assert!(
            source.exists(),
            "finish_copy leaves source removal to its caller"
        );

        // Conflicting destination: fails without leaving the temp file behind.
        let temp2 = parent.join("copy2.tmp");
        let writer2 = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp2)
            .unwrap();
        let error =
            finish_copy(&source, &destination, &temp2, writer2, bytes.len() as u64).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(temp2.exists());
        let _ = fs::remove_file(&temp2);
        assert_eq!(fs::read(&destination).unwrap(), bytes);
    }

    #[test]
    fn missing_dirs_lists_only_absent_ancestors_shallowest_first() {
        let dir = tempdir().unwrap();
        assert!(missing_dirs(dir.path()).is_empty());

        let target = dir.path().join("a").join("b").join("c");
        let missing = missing_dirs(&target);
        assert_eq!(
            missing,
            vec![
                dir.path().join("a"),
                dir.path().join("a").join("b"),
                target.clone()
            ]
        );

        fs::create_dir_all(&target).unwrap();
        assert!(missing_dirs(&target).is_empty());

        fs::write(target.join("keep.txt"), b"x").unwrap();
        remove_empty_dirs(&missing);
        assert!(target.is_dir(), "non-empty dirs are left in place");
        assert!(target.join("keep.txt").exists());
        remove_empty_dirs(&[target.join("empty-leaf")]);
        assert!(!target.join("empty-leaf").exists());
    }

    #[test]
    fn write_atomic_creates_and_replaces_files_without_leftovers() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("rules.toml");
        write_atomic(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");

        write_atomic(&path, b"second version").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second version");

        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("drift-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "unexpected temp files: {leftovers:?}");
    }
}
