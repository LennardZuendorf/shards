//! Locks between processes: `O_EXCL` files with staleness and an inode CAS.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use rustix::fs::FlockOperation;

use super::{LOCK_POLL, LOCK_TTL, LOCK_WAIT, MAX_ATTEMPTS};
use crate::error::{Result, ShardsError};

/// A held lock. The `O_EXCL` descriptor stays open so the inode cannot be recycled.
#[derive(Debug)]
pub struct LockGuard {
    path: PathBuf,
    file: Option<File>,
}

impl LockGuard {
    /// The lock file this guard holds.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let Some(file) = self.file.take() else { return };
        let _ = rustix::fs::flock(&file, FlockOperation::LockExclusive);
        if let (Ok(on_disk), Ok(ours)) = (std::fs::metadata(&self.path), file.metadata()) {
            if (on_disk.dev(), on_disk.ino()) == (ours.dev(), ours.ino()) {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let Some(pid) = rustix::process::Pid::from_raw(pid) else {
        return false;
    };
    match rustix::process::test_kill_process(pid) {
        Ok(()) => true,
        // EPERM means the process exists but belongs to someone else.
        Err(e) => e == rustix::io::Errno::PERM,
    }
}

/// True when a lock file may be stolen: aged past the TTL, or owned by a dead pid.
pub fn is_stale(lock_path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(lock_path) else {
        return false;
    };
    if let Ok(modified) = meta.modified() {
        if let Ok(age) = SystemTime::now().duration_since(modified) {
            if age > LOCK_TTL {
                return true;
            }
        }
    }
    let Ok(raw) = std::fs::read_to_string(lock_path) else {
        return false;
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return false;
    }
    match raw.parse::<i32>() {
        Ok(pid) => !pid_alive(pid),
        Err(_) => false,
    }
}

/// Clear a stale lock under a `flock` + inode CAS. Returns "the caller should retry".
fn reclaim_if_stale(lock_path: &Path) -> bool {
    if !is_stale(lock_path) {
        return false;
    }
    let file = match File::open(lock_path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    let _ = rustix::fs::flock(&file, FlockOperation::LockExclusive);
    let still_same = match (std::fs::metadata(lock_path), file.metadata()) {
        (Ok(on_disk), Ok(ours)) => on_disk.ino() == ours.ino(),
        (Err(_), _) => return true,
        _ => false,
    };
    if still_same && is_stale(lock_path) {
        let _ = std::fs::remove_file(lock_path);
    }
    true
}

/// Non-blocking test-and-set. A live lock fails immediately with exit code 4.
pub fn acquire(lock_path: &Path) -> Result<LockGuard> {
    if let Some(parent) = lock_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    for _ in 0..MAX_ATTEMPTS {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(lock_path)
        {
            Ok(file) => {
                // The guard exists before the pid is written: an error between the `O_EXCL`
                // create and a durable body must drop the guard, which unlinks the file under
                // the inode CAS. Otherwise an empty lock reads as held and blocks the entity
                // for the full TTL with no owning process.
                let mut guard = LockGuard {
                    path: lock_path.to_path_buf(),
                    file: Some(file),
                };
                let pid = std::process::id();
                if let Some(file) = guard.file.as_mut() {
                    file.write_all(format!("{pid}\n").as_bytes())?;
                    file.flush()?;
                }
                return Ok(guard);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if reclaim_if_stale(lock_path) {
                    continue;
                }
                return Err(ShardsError::Lock(format!(
                    "lock is held: {}",
                    lock_path.display()
                )));
            }
            Err(e) => return Err(ShardsError::Io(e)),
        }
    }
    Err(ShardsError::Lock(format!(
        "could not acquire lock: {}",
        lock_path.display()
    )))
}

/// Move a lock file's mtime to now, so a live holder that runs longer than [`LOCK_TTL`] is never
/// reclaimed. A missing lock is ignored.
pub fn touch(lock_path: &Path) {
    if let Ok(file) = OpenOptions::new().append(true).open(lock_path) {
        let _ = file.set_times(std::fs::FileTimes::new().set_modified(SystemTime::now()));
    }
}

/// Bounded wait-and-retry around [`acquire`]: 15 s budget, 10 ms poll.
pub fn hold(lock_path: &Path) -> Result<LockGuard> {
    let start = Instant::now();
    loop {
        match acquire(lock_path) {
            Ok(guard) => return Ok(guard),
            Err(ShardsError::Lock(msg)) => {
                if start.elapsed() >= LOCK_WAIT {
                    return Err(ShardsError::Lock(msg));
                }
                std::thread::sleep(LOCK_POLL);
            }
            Err(other) => return Err(other),
        }
    }
}
