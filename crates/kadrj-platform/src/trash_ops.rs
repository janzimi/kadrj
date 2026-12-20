//! Cross-platform safe deletion to OS Recycle Bin / `FreeDesktop` Trash.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::fs_open::{OpenError, validate_local_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashError {
    InvalidPath(&'static str),
    PathNotFound(PathBuf),
    DeleteFailed(String),
}

impl fmt::Display for TrashError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(reason) => write!(formatter, "invalid path for trash: {reason}"),
            Self::PathNotFound(path) => {
                write!(formatter, "file not found for trash: {}", path.display())
            }
            Self::DeleteFailed(reason) => write!(formatter, "failed to move to trash: {reason}"),
        }
    }
}

impl Error for TrashError {}

pub fn move_to_trash(path: &Path) -> Result<(), TrashError> {
    let resolved = validate_local_path(path).map_err(|err| match err {
        OpenError::PathNotFound(missing) => TrashError::PathNotFound(missing),
        OpenError::InvalidPath(reason) | OpenError::InvalidUrl(reason) => {
            TrashError::InvalidPath(reason)
        }
        OpenError::DisallowedHost(reason) | OpenError::LaunchFailed(reason) => {
            TrashError::DeleteFailed(reason)
        }
    })?;

    trash::delete(&resolved).map_err(|err| TrashError::DeleteFailed(err.to_string()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{TrashError, move_to_trash};

    #[test]
    fn move_to_trash_rejects_empty_and_missing_paths() {
        assert!(matches!(
            move_to_trash(Path::new("")),
            Err(TrashError::InvalidPath(_))
        ));
        assert!(matches!(
            move_to_trash(Path::new("definitely_missing_kadrj_file_987654.png")),
            Err(TrashError::PathNotFound(_))
        ));
    }
}
