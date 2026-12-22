//! Raw-byte primitives for hosts that undo a delete: take a file's exact text, and write text
//! back to a path that must not exist yet.
//!
//! Neither goes through the frontmatter emitter: an undo must restore the very bytes that
//! were removed, not a re-serialised copy.

use std::path::Path;

use crate::error::{Result, ShardsError};
use crate::storage::trash::Placed;

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::write_new;

/// Read `path` as UTF-8 text, then move it to the Trash, returning both. Nothing is removed
/// when the read fails, and nothing is unlinked: see [`crate::storage::trash`].
///
/// The caller holds the entity's lock, so the bytes returned are exactly the bytes removed.
/// Non-UTF-8 content is refused (never lossily converted), because the text is what an undo
/// writes back.
pub fn take_utf8(vault: &Path, path: &Path) -> Result<(String, Placed)> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8(bytes).map_err(|_| {
        ShardsError::Validation(format!(
            "file is not UTF-8 text; delete it with the CLI instead: {}",
            path.display()
        ))
    })?;
    let placed = crate::storage::trash::remove(vault, path)?;
    Ok((text, placed))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::storage::atomic::fresh_file_mode;

    #[test]
    fn take_returns_the_bytes_and_moves_the_file_to_the_vault_trash() {
        let dir = tempfile::tempdir().unwrap();
        // A canonical root: on macOS `tempdir()` sits under the `/var` → `/private/var` symlink.
        let vault = std::fs::canonicalize(dir.path()).unwrap();
        let path = vault.join("t-1.md");
        std::fs::write(&path, "---\nid: t-1\n---\n\nbody\n").unwrap();
        let (text, placed) = take_utf8(&vault, &path).unwrap();
        assert_eq!(text, "---\nid: t-1\n---\n\nbody\n");
        assert!(!path.exists());
        assert_eq!(
            placed.location(),
            vault.join(".shards/trash/t-1.md"),
            "a take is a move, never an unlink"
        );
    }

    #[test]
    fn take_refuses_non_utf8_and_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::fs::canonicalize(dir.path()).unwrap();
        let path = vault.join("bin.md");
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(take_utf8(&vault, &path).unwrap_err().code(), 2);
        assert!(path.exists());
    }

    /// A canonical temp root: on macOS `tempdir()` sits under the `/var` symlink, and
    /// `write_new` refuses any symlink on the way.
    fn canonical_tempdir() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        (dir, root)
    }

    #[test]
    fn write_new_creates_parents_and_refuses_to_clobber() {
        let (_guard, root) = canonical_tempdir();
        let dir = root.as_path();
        let path = dir.join("a/b/n-1.md");
        write_new(&path, "x").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x");
        let err = write_new(&path, "y").unwrap_err();
        assert_eq!(err.code(), 2);
        assert!(err.to_string().starts_with("refusing to overwrite"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x");
        let names: Vec<String> = std::fs::read_dir(dir.join("a/b"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["n-1.md"]);
    }

    #[test]
    fn write_new_sets_the_fresh_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let (_guard, root) = canonical_tempdir();
        let path = root.join("n-2.md");
        write_new(&path, "x").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, fresh_file_mode());
    }

    #[test]
    fn write_new_refuses_a_symlinked_directory_on_the_way() {
        let (_guard, root) = canonical_tempdir();
        let vault = root.join("vault");
        let outside = root.join("outside");
        std::fs::create_dir_all(vault.join("notes")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        // The swap a racing process would make after the caller's sandbox check.
        std::os::unix::fs::symlink(&outside, vault.join("notes/linkdir")).unwrap();
        let err = write_new(&vault.join("notes/linkdir/x.md"), "x").unwrap_err();
        assert_eq!(err.code(), 2, "{err}");
        assert!(err.to_string().starts_with("path escapes sandbox"), "{err}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        // A symlink deeper in a path whose tail does not exist yet is refused too.
        let err = write_new(&vault.join("notes/linkdir/new/y.md"), "y").unwrap_err();
        assert!(err.to_string().starts_with("path escapes sandbox"), "{err}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        // No temp file is left behind in the real directory either.
        let names: Vec<String> = std::fs::read_dir(vault.join("notes"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["linkdir"]);
    }

    #[test]
    fn write_new_refuses_a_dangling_symlink_at_the_target() {
        let (_guard, root) = canonical_tempdir();
        std::os::unix::fs::symlink(root.join("nowhere.md"), root.join("t.md")).unwrap();
        let err = write_new(&root.join("t.md"), "x").unwrap_err();
        assert!(
            err.to_string().starts_with("refusing to overwrite"),
            "{err}"
        );
        assert!(!root.join("nowhere.md").exists());
    }
}
