//! Locks for the hosted hub. Its host runs one core call at a time on a private in-memory
//! filesystem, so no second holder can exist and nothing is written to disk.

use std::path::{Path, PathBuf};

use crate::error::Result;

/// A held lock.
#[derive(Debug)]
pub struct LockGuard {
    path: PathBuf,
}

impl LockGuard {
    /// The lock file this guard stands for.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// No lock file outlives a call, so none is stale.
pub fn is_stale(_lock_path: &Path) -> bool {
    false
}

/// Always succeeds: see the module note.
pub fn acquire(lock_path: &Path) -> Result<LockGuard> {
    Ok(LockGuard {
        path: lock_path.to_path_buf(),
    })
}

/// Nothing to refresh.
pub fn touch(_lock_path: &Path) {}

/// The same as [`acquire`].
pub fn hold(lock_path: &Path) -> Result<LockGuard> {
    acquire(lock_path)
}
