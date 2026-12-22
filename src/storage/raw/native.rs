//! The symlink-refusing, no-clobber write behind an undo.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{fsync, linkat, mkdirat, openat, unlinkat, AtFlags, Mode, OFlags, CWD};
use rustix::io::Errno;

use crate::error::{Result, ShardsError};
use crate::storage::atomic::fresh_file_mode;
use crate::storage::walk::MAX_FILE_BYTES;

/// Write `contents` to `path` atomically, refusing when `path` already exists.
///
/// `path` must be canonical (as [`crate::storage::safe_resolve`] returns it): the directories
/// are walked from the root one `openat(O_NOFOLLOW)` at a time and every write happens relative
/// to the final directory's descriptor, so swapping a directory on the way for a symlink after
/// the caller's sandbox check refuses the write instead of following it out of the vault.
/// Missing parents are created the same way. The temp file → fsync → no-clobber rename runs
/// inside that one directory. The text is capped at the walk's readable limit, the same bound
/// `write_doc` applies.
pub fn write_new(path: &Path, contents: &str) -> Result<()> {
    if contents.len() as u64 > MAX_FILE_BYTES {
        return Err(ShardsError::Validation(format!(
            "content is {} bytes, over the {MAX_FILE_BYTES}-byte readable limit: {}",
            contents.len(),
            path.display()
        )));
    }
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(already_exists(path));
    }
    let name = path
        .file_name()
        .ok_or_else(|| ShardsError::Validation(format!("not a file path: {}", path.display())))?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let dir = open_dir_nofollow(parent).map_err(|e| walk_error(path, e))?;
    let (temp_name, file) = create_temp(&dir, name)?;
    let published = fill_and_publish(&dir, &temp_name, name, file, contents);
    // Gone after a rename; the leftover link after a `linkat` or a failure.
    let _ = unlinkat(&dir, temp_name.as_os_str(), AtFlags::empty());
    match published {
        Ok(()) => {}
        Err(e) if e == Errno::EXIST => return Err(already_exists(path)),
        Err(e) => return Err(ShardsError::Io(e.into())),
    }
    let _ = fsync(&dir);
    Ok(())
}

/// Open `dir` as a directory without following a symlink anywhere on the way, creating each
/// missing component. A relative path starts at the working directory; `..` is refused.
fn open_dir_nofollow(dir: &Path) -> rustix::io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut current: Option<OwnedFd> = None;
    for component in dir.components() {
        let step: &OsStr = match component {
            Component::RootDir => {
                current = Some(openat(CWD, "/", flags, Mode::empty())?);
                continue;
            }
            Component::CurDir => continue,
            Component::Normal(name) => name,
            Component::ParentDir | Component::Prefix(_) => return Err(Errno::LOOP),
        };
        let next = {
            let at = current.as_ref().map_or(CWD, |fd| fd.as_fd());
            match openat(at, step, flags, Mode::empty()) {
                Err(e) if e == Errno::NOENT => {
                    match mkdirat(at, step, Mode::from_bits_truncate(0o777)) {
                        Ok(()) => {}
                        Err(e) if e == Errno::EXIST => {}
                        Err(e) => return Err(e),
                    }
                    openat(at, step, flags, Mode::empty())?
                }
                other => other?,
            }
        };
        current = Some(next);
    }
    match current {
        Some(fd) => Ok(fd),
        None => openat(CWD, ".", flags, Mode::empty()),
    }
}

/// A fresh hidden sibling `.<name>.<pid>.<n>.tmp`, created exclusively inside `dir`.
fn create_temp(dir: &OwnedFd, name: &OsStr) -> Result<(OsString, std::fs::File)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut last = Errno::EXIST;
    for _ in 0..16 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut temp = OsString::from(".");
        temp.push(name);
        temp.push(format!(".{}.{n}.tmp", std::process::id()));
        match openat(
            dir,
            temp.as_os_str(),
            flags,
            Mode::from_bits_truncate(0o600),
        ) {
            Ok(fd) => return Ok((temp, std::fs::File::from(fd))),
            Err(e) if e == Errno::EXIST => last = e,
            Err(e) => return Err(ShardsError::Io(e.into())),
        }
    }
    Err(ShardsError::Io(last.into()))
}

/// Write, fix the mode, fsync, then move the temp file onto `name` without replacing anything.
fn fill_and_publish(
    dir: &OwnedFd,
    temp: &OsStr,
    name: &OsStr,
    mut file: std::fs::File,
    contents: &str,
) -> rustix::io::Result<()> {
    let io = |e: std::io::Error| Errno::from_io_error(&e).unwrap_or(Errno::IO);
    file.write_all(contents.as_bytes()).map_err(io)?;
    file.flush().map_err(io)?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(fresh_file_mode()));
    }
    file.sync_all().map_err(io)?;
    drop(file);
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "android"
    ))]
    match rustix::fs::renameat_with(dir, temp, dir, name, rustix::fs::RenameFlags::NOREPLACE) {
        // A filesystem without an exclusive rename falls back to link-then-unlink.
        Err(e) if e == Errno::INVAL || e == Errno::NOSYS || e == Errno::NOTSUP => {}
        other => return other,
    }
    linkat(dir, temp, dir, name, AtFlags::empty())
}

/// A directory on the way that is a symlink (or not a directory) is a sandbox escape attempt.
fn walk_error(path: &Path, e: Errno) -> ShardsError {
    if e == Errno::LOOP || e == Errno::NOTDIR {
        ShardsError::Validation(format!(
            "path escapes sandbox: {} (a directory on the way is a symlink or not a directory)",
            path.display()
        ))
    } else {
        ShardsError::Io(e.into())
    }
}

fn already_exists(path: &Path) -> ShardsError {
    ShardsError::Validation(format!(
        "refusing to overwrite an existing file: {}",
        path.display()
    ))
}
