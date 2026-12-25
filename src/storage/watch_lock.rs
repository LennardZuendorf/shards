//! Where a vault's `shards watch` lock lives, and who holds it.

use std::path::{Path, PathBuf};

use crate::config::Config;

/// `$XDG_RUNTIME_DIR/shards-<hash12>.watch.lock`, else `~/.shards/run/`.
pub fn watch_lock_path(cfg: &Config) -> PathBuf {
    let digest = crate::ids::sha256_hex(cfg.vault().to_string_lossy().as_bytes());
    let short = digest.get(..12).unwrap_or("shards").to_string();
    let dir = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".shards")
                .join("run")
        });
    dir.join(format!("shards-{short}.watch.lock"))
}

pub(crate) fn read_pid(lock_path: &Path) -> Option<u32> {
    std::fs::read_to_string(lock_path)
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
}

/// The pid of a live watcher for this vault, if there is one.
///
/// A stale lock — a dead pid, or one aged past `storage::lock::LOCK_TTL` — reads as "not
/// running", which is exactly what `acquire` would do with it.
pub fn watcher_pid(cfg: &Config) -> Option<u32> {
    watcher_pid_at(&watch_lock_path(cfg))
}

fn watcher_pid_at(path: &Path) -> Option<u32> {
    if !path.is_file() || crate::storage::is_stale(path) {
        return None;
    }
    read_pid(path)
}

#[cfg(all(test, not(target_family = "wasm")))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn watcher_pid_reads_the_lock_and_ignores_a_dead_one() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("watch.lock");
        assert_eq!(watcher_pid_at(&lock), None, "no lock, no watcher");
        std::fs::write(&lock, format!("{}\n", std::process::id())).unwrap();
        assert_eq!(watcher_pid_at(&lock), Some(std::process::id()));
        std::fs::write(&lock, "4194303\n").unwrap();
        assert_eq!(watcher_pid_at(&lock), None, "a dead pid is not a watcher");
        std::fs::write(&lock, "not-a-pid\n").unwrap();
        assert_eq!(watcher_pid_at(&lock), None);
    }
}
