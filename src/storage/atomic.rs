//! Atomic, mode-preserving file writes: sibling temp → fsync → rename → parent fsync.

#[cfg(target_family = "wasm")]
use std::path::Path;

#[cfg(target_family = "wasm")]
use crate::error::Result;

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::{atomic_replace, atomic_write, create_new, fresh_file_mode, replace_unchanged};

/// Replace `path` through a rename. The hub commits the whole in-memory tree to its database
/// after the call, so there is no mode to keep and nothing to sync here.
#[cfg(target_family = "wasm")]
pub fn atomic_write(path: &Path, contents: &str) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("shards");
    let temp = parent.join(format!(".{name}.tmp"));
    std::fs::write(&temp, contents)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn writes_and_creates_parents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/nested/file.md");
        atomic_write(&path, "hello").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    }

    #[test]
    fn preserves_an_existing_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.md");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o664)).unwrap();
        atomic_write(&path, "new").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o664);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn a_file_that_changed_or_went_away_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.md");
        assert!(!replace_unchanged(&path, "new", Some("old")).unwrap());
        assert!(!path.exists(), "a deleted file stays deleted");

        std::fs::write(&path, "edited").unwrap();
        assert!(!replace_unchanged(&path, "new", Some("old")).unwrap());
        assert!(!replace_unchanged(&path, "new", None).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        assert!(replace_unchanged(&path, "new", Some("edited")).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn leaves_no_temp_files_behind() {
        let dir = tempfile::tempdir().unwrap();
        atomic_write(&dir.path().join("f.md"), "x").unwrap();
        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, ["f.md"]);
    }

    #[test]
    fn a_hardlinked_destination_is_severed_not_mutated() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, "secret").unwrap();
        let inside = dir.path().join("inside.md");
        std::fs::hard_link(&outside, &inside).unwrap();
        atomic_write(&inside, "overwritten").unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "secret");
        assert_eq!(std::fs::read_to_string(&inside).unwrap(), "overwritten");
    }

    #[test]
    fn concurrent_fresh_file_mode_does_not_corrupt_the_process_umask() {
        // The old read-modify-write (`umask(0)` then restore) raced across threads and left
        // the process at umask 0, so every later file was created world-writable. Reading the
        // umask once and caching it must leave the process umask untouched under concurrency.
        let before = rustix::process::umask(rustix::fs::Mode::empty());
        rustix::process::umask(before);

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    for _ in 0..100_000 {
                        let _ = fresh_file_mode();
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }

        let after = rustix::process::umask(rustix::fs::Mode::empty());
        rustix::process::umask(after);
        assert_eq!(
            after.bits(),
            before.bits(),
            "concurrent fresh_file_mode corrupted the process umask"
        );
    }
}
