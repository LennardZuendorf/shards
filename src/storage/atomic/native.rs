//! The on-disk write: sibling temp, mode, fsync, rename, parent fsync.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::error::{Result, ShardsError};

/// Write `contents` to `path` atomically, preserving the destination's mode when it exists.
///
/// A fresh file gets `0o666 & !umask`. Any failure before the rename removes the temp file and
/// leaves the destination untouched.
pub fn atomic_write(path: &Path, contents: &str) -> Result<()> {
    replace(path, contents.as_bytes(), None, || Ok(true)).map(|_| ())
}

/// [`atomic_write`] for any bytes, through a temp file named `<temp_prefix>*.tmp`, so that the
/// caller can tell what a killed write left behind.
pub fn atomic_replace(path: &Path, contents: &[u8], temp_prefix: &str) -> Result<()> {
    replace(path, contents, Some(temp_prefix), || Ok(true)).map(|_| ())
}

/// [`atomic_write`], but only while the file still holds `seen` (`None`: while there is no file).
///
/// The check runs after the slow part, right before the rename, so a delete or an editor's save
/// that lands while the new bytes reach the disk is not undone. `false` means nothing was written.
pub fn replace_unchanged(path: &Path, contents: &str, seen: Option<&str>) -> Result<bool> {
    replace(path, contents.as_bytes(), None, || {
        match std::fs::read(path) {
            Ok(now) => Ok(seen.is_some_and(|seen| seen.as_bytes() == now)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(seen.is_none()),
            Err(e) => Err(e.into()),
        }
    })
}

fn replace(
    path: &Path,
    contents: &[u8],
    temp_prefix: Option<&str>,
    ready: impl FnOnce() -> Result<bool>,
) -> Result<bool> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("shards");
    let prefix = temp_prefix.map_or_else(|| format!(".{name}."), str::to_string);
    let mut temp = tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(".tmp")
        .tempfile_in(parent)?;
    temp.write_all(contents)?;
    temp.flush()?;
    match_destination_mode(temp.as_file(), path);
    temp.as_file().sync_all()?;
    if !ready()? {
        return Ok(false);
    }
    temp.persist(path).map_err(|e| ShardsError::Io(e.error))?;
    fsync_dir(parent);
    Ok(true)
}

/// Write `contents` to `path` only if nothing is there, in one step: the file appears complete
/// or not at all, and `false` means something already had the name.
pub fn create_new(path: &Path, contents: &str) -> Result<bool> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(contents.as_bytes())?;
    temp.flush()?;
    match_destination_mode(temp.as_file(), path);
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(path) {
        Ok(_) => {
            fsync_dir(parent);
            Ok(true)
        }
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(ShardsError::Io(e.error)),
    }
}

/// The mode a brand-new file gets: `0o666 & !umask`.
///
/// The process umask is read exactly once and cached. Reading it is a process-global
/// read-modify-write (`umask(0)` then restoring the old value); two threads interleaving it
/// left the whole process at umask `0`, so every file written afterwards was world-writable.
// `mode_t` is u16 on macOS and u32 on Linux, so the widening is a no-op on one platform.
#[allow(clippy::useless_conversion)]
pub fn fresh_file_mode() -> u32 {
    static MODE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let current = rustix::process::umask(rustix::fs::Mode::empty());
        rustix::process::umask(current);
        0o666 & !u32::from(current.bits())
    })
}

fn match_destination_mode(file: &std::fs::File, path: &Path) {
    let mode = match std::fs::metadata(path) {
        Ok(meta) => meta.permissions().mode() & 0o7777,
        Err(_) => fresh_file_mode(),
    };
    let _ = file.set_permissions(std::fs::Permissions::from_mode(mode));
}

fn fsync_dir(dir: &Path) {
    if let Ok(handle) = std::fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}
