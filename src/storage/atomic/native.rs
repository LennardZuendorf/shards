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
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("shards");
    let mut temp = tempfile::Builder::new()
        .prefix(&format!(".{name}."))
        .suffix(".tmp")
        .tempfile_in(parent)?;
    temp.write_all(contents.as_bytes())?;
    temp.flush()?;
    match_destination_mode(temp.as_file(), path);
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| ShardsError::Io(e.error))?;
    fsync_dir(parent);
    Ok(())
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
