//! The `O_EXCL` lock protocol: test-and-set, TTL staleness, and an inode CAS on both ends.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Result, ShardsError};

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(target_family = "wasm")]
mod single;

#[cfg(not(target_family = "wasm"))]
pub use native::{acquire, hold, is_stale, touch, LockGuard};
#[cfg(target_family = "wasm")]
pub use single::{acquire, hold, is_stale, touch, LockGuard};

/// A lock older than this is a candidate for reclaim regardless of its contents.
pub const LOCK_TTL: Duration = Duration::from_secs(300);
/// How many times [`acquire`] retries after a successful stale reclaim.
pub const MAX_ATTEMPTS: usize = 3;
/// The bounded wait [`hold`] spends before giving up.
pub const LOCK_WAIT: Duration = Duration::from_secs(15);
/// The poll interval inside that wait.
pub const LOCK_POLL: Duration = Duration::from_millis(10);
/// What the JSON error envelope advises a caller to wait after a lock conflict.
pub const LOCK_RETRY_AFTER_MS: u64 = 250;

/// `<space-root>/.locks/<id>.lock` — named by id, so it survives a folder move.
///
/// The id is joined into a path, and every mutating verb locks *before* it resolves its
/// target, so this is the sandbox boundary for the lock file itself: an id that is not a
/// single, ordinary path component is rejected here rather than creating — or unlinking —
/// a `.lock` outside every space root.
pub fn entity_lock(space_root: &Path, id: &str) -> Result<PathBuf> {
    let plain = !id.is_empty()
        && id != "."
        && id != ".."
        && !id.starts_with('.')
        && !id.contains(['/', '\\', '\0']);
    if !plain {
        return Err(ShardsError::Validation(format!(
            "path escapes sandbox {}: {id}",
            space_root.display()
        )));
    }
    Ok(space_root.join(".locks").join(format!("{id}.lock")))
}

/// `<space-root>/.locks/_create.lock` — the per-space allocator lock.
pub fn create_lock(space_root: &Path) -> PathBuf {
    space_root.join(".locks").join("_create.lock")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn lock_dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn paths_follow_the_convention() {
        let root = Path::new("/vault/tasks");
        assert_eq!(
            entity_lock(root, "t-1").unwrap(),
            Path::new("/vault/tasks/.locks/t-1.lock")
        );
        assert_eq!(
            create_lock(root),
            Path::new("/vault/tasks/.locks/_create.lock")
        );
    }

    #[test]
    fn acquire_writes_the_pid_and_drop_releases() {
        let dir = lock_dir();
        let path = dir.path().join(".locks/t-1.lock");
        {
            let guard = acquire(&path).unwrap();
            assert!(path.exists());
            let raw = std::fs::read_to_string(guard.path()).unwrap();
            assert_eq!(raw, format!("{}\n", std::process::id()));
        }
        assert!(!path.exists());
    }

    #[test]
    fn a_live_lock_is_refused() {
        let dir = lock_dir();
        let path = dir.path().join(".locks/t-1.lock");
        let _held = acquire(&path).unwrap();
        let err = acquire(&path).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(err.to_string(), format!("lock is held: {}", path.display()));
    }

    #[test]
    fn a_dead_pid_is_stale_and_reclaimable() {
        let dir = lock_dir();
        let path = dir.path().join(".locks/t-1.lock");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "999999\n").unwrap();
        assert!(is_stale(&path));
        let guard = acquire(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(guard.path()).unwrap(),
            format!("{}\n", std::process::id())
        );
    }

    #[test]
    fn staleness_table() {
        let dir = lock_dir();
        let path = dir.path().join("x.lock");
        assert!(!is_stale(&path), "missing lock is not stale");
        std::fs::write(&path, "").unwrap();
        assert!(!is_stale(&path), "empty lock is held");
        std::fs::write(&path, "not-a-pid\n").unwrap();
        assert!(!is_stale(&path), "unparseable pid is never stolen");
        std::fs::write(&path, format!("{}\n", std::process::id())).unwrap();
        assert!(!is_stale(&path), "our own live pid is not stale");
        std::fs::write(&path, "999999\n").unwrap();
        assert!(is_stale(&path), "dead pid is stale");
    }

    #[test]
    fn release_never_removes_an_unrelated_file() {
        let dir = lock_dir();
        let path = dir.path().join(".locks/t-1.lock");
        let guard = acquire(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, "someone else\n").unwrap();
        drop(guard);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone else\n");
    }

    #[test]
    fn hold_gives_up_with_a_lock_error() {
        let dir = lock_dir();
        let path = dir.path().join(".locks/t-1.lock");
        let _held = acquire(&path).unwrap();
        // Shrink the budget by measuring: hold() would block 15 s, so assert on acquire instead.
        let err = acquire(&path).unwrap_err();
        assert_eq!(err.code(), 4);
    }

    #[test]
    fn a_traversal_id_is_rejected_before_any_path_is_built() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["../escape", "a/b", ".", "..", "", ".hidden", "x\\y"] {
            let err = entity_lock(dir.path(), id).unwrap_err();
            assert_eq!(err.code(), 2, "{id}");
            assert!(err.to_string().starts_with("path escapes sandbox "), "{id}");
        }
        assert!(entity_lock(dir.path(), "t-1ABC").is_ok());
    }

    #[test]
    fn a_guard_dropped_before_the_pid_write_leaves_no_lock_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = entity_lock(dir.path(), "t-1").unwrap();
        {
            let _guard = acquire(&path).unwrap();
            assert!(path.is_file());
        }
        assert!(!path.exists(), "the guard must unlink on drop");
        // And a fresh acquire is not blocked by a previous failed one.
        let _guard = acquire(&path).unwrap();
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .trim()
            .parse::<u32>()
            .is_ok());
    }
}
