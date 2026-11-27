//! Removing Veilr's files for "Delete all data" (SES-009).
//!
//! The database itself is emptied in place by [`crate::sessions::wipe_all_rows`]: the
//! writer holds it open, and an empty, vacuumed file holds nothing of the user's.
//! This module removes the other files: logs and, when asked, downloaded models.

use std::path::{Path, PathBuf};

/// What [`remove_dir_contents`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RemoveReport {
    /// Files and folders removed.
    pub removed: usize,
    /// Paths that couldn't be removed (for example a log file still open).
    pub failed: Vec<PathBuf>,
}

impl RemoveReport {
    /// Adds another report's counts to this one.
    pub fn merge(&mut self, other: RemoveReport) {
        self.removed += other.removed;
        self.failed.extend(other.failed);
    }
}

/// Removes everything inside `dir` (files and sub-folders), keeping `dir` itself. A
/// missing `dir` is not an error. Carries on past failures and reports them.
pub fn remove_dir_contents(dir: &Path) -> RemoveReport {
    let mut report = RemoveReport::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return report,
        Err(e) => {
            tracing::warn!(error = %e, "couldn't list a folder to delete its contents");
            report.failed.push(dir.to_path_buf());
            return report;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let result = if is_dir {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match result {
            Ok(()) => report.removed += 1,
            Err(e) => {
                tracing::warn!(error = %e, "couldn't delete a file during delete all data");
                report.failed.push(path);
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn removes_files_and_folders_but_keeps_the_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.log"), "x").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("b.bin"), "y").unwrap();
        let r = remove_dir_contents(dir.path());
        assert_eq!(r.removed, 2);
        assert!(r.failed.is_empty());
        assert!(dir.path().exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        assert_eq!(
            remove_dir_contents(&dir.path().join("missing")),
            RemoveReport::default()
        );
    }
}
