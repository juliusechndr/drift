use std::path::Path;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TrashOpError {
    #[error("could not move to the Trash: {0}")]
    Move(String),
    #[error("this platform cannot restore items from the Trash")]
    RestoreUnsupported,
    #[error("the item was not found in the Trash")]
    NotFound,
    #[error("could not restore from the Trash: {0}")]
    Restore(String),
}

/// Moves a file to the operating system's recycle bin / trash.
pub fn move_to_trash(path: &Path) -> Result<(), TrashOpError> {
    trash::delete(path).map_err(|err| TrashOpError::Move(err.to_string()))
}

#[cfg(any(
    windows,
    all(
        unix,
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_os = "android")
    )
))]
fn same_parent(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    cfg!(windows)
        && a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Restores the most recently trashed item with this name from this original parent
/// directory. Supported on Windows and freedesktop Linux; other platforms report
/// [`TrashOpError::RestoreUnsupported`].
#[cfg(any(
    windows,
    all(
        unix,
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_os = "android")
    )
))]
pub fn restore_from_trash(name: &str, original_parent: &Path) -> Result<(), TrashOpError> {
    let items = trash::os_limited::list().map_err(|err| TrashOpError::Restore(err.to_string()))?;
    let mut candidates: Vec<trash::TrashItem> = items
        .into_iter()
        .filter(|item| {
            item.name.to_string_lossy() == name
                && same_parent(&item.original_parent, original_parent)
        })
        .collect();
    if candidates.is_empty() {
        return Err(TrashOpError::NotFound);
    }
    // If the same name was trashed several times, undo should bring back the newest one.
    candidates.sort_by_key(|item| std::cmp::Reverse(item.time_deleted));
    let item = candidates.remove(0);
    trash::os_limited::restore_all([item]).map_err(|err| TrashOpError::Restore(err.to_string()))
}

#[cfg(not(any(
    windows,
    all(
        unix,
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_os = "android")
    )
)))]
pub fn restore_from_trash(_name: &str, _original_parent: &Path) -> Result<(), TrashOpError> {
    Err(TrashOpError::RestoreUnsupported)
}
