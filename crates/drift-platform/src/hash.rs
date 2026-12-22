use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Streams a file through BLAKE3 and returns the lowercase hex digest. Used lazily for
/// duplicate detection, so large files are never loaded into memory at once.
pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn hashes_file_contents_with_blake3() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("payload.bin");
        let bytes: Vec<u8> = (0..200_000u32).map(|value| (value % 251) as u8).collect();
        fs::write(&path, &bytes).unwrap();

        let digest = hash_file(&path).unwrap();

        assert_eq!(digest, blake3::hash(&bytes).to_hex().to_string());
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn empty_and_different_files_hash_differently() {
        let dir = tempdir().unwrap();
        let empty = dir.path().join("empty");
        let other = dir.path().join("other");
        fs::write(&empty, b"").unwrap();
        fs::write(&other, b"hello").unwrap();

        assert_eq!(
            hash_file(&empty).unwrap(),
            blake3::hash(b"").to_hex().to_string()
        );
        assert_eq!(
            hash_file(&other).unwrap(),
            blake3::hash(b"hello").to_hex().to_string()
        );
        assert_ne!(hash_file(&empty).unwrap(), hash_file(&other).unwrap());
    }

    #[test]
    fn missing_file_reports_not_found() {
        let dir = tempdir().unwrap();
        let error = hash_file(&dir.path().join("missing.bin")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
