//! The per-task base snapshot: what the last successful sync agreed on, stored outside the
//! task files at `<vault>/.shards/todoist/<todoist_id>.json`. A three-way merge needs it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::model::Snapshot;
use crate::error::{Result, ShardsError};
use crate::storage::atomic::atomic_write;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    pub snapshot: Snapshot,
    /// Todoist's recurrence rule string, kept verbatim for a linked recurring task.
    pub recur: Option<String>,
    /// Todoist's `updated_at` when the base was written.
    pub remote_updated: Option<String>,
}

fn check_id(todoist_id: &str) -> Result<()> {
    // `status.json` shares the directory; its stem is not a task id.
    let safe = todoist_id != super::status::STATUS_STEM
        && !todoist_id.is_empty()
        && todoist_id != "."
        && todoist_id != ".."
        && !todoist_id.contains("..")
        && todoist_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !safe {
        return Err(ShardsError::validation(format!(
            "todoist id `{todoist_id}` is not a safe file name"
        )));
    }
    Ok(())
}

fn path_for(vault: &Path, todoist_id: &str) -> Result<PathBuf> {
    check_id(todoist_id)?;
    Ok(vault
        .join(".shards")
        .join("todoist")
        .join(format!("{todoist_id}.json")))
}

/// Read a base. A missing file is `None`; an unreadable or corrupt one is an error.
pub fn load(vault: &Path, todoist_id: &str) -> Result<Option<Base>> {
    let path = path_for(vault, todoist_id)?;
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ShardsError::validation(format!(
                "{} is a symlink; refusing to read it",
                path.display()
            )))
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let text = std::fs::read_to_string(&path)?;
    let base = serde_json::from_str(&text).map_err(|e| {
        ShardsError::validation(format!("corrupt base snapshot {}: {e}", path.display()))
    })?;
    Ok(Some(base))
}

/// Write a base atomically (exclusive sibling temp file, fsync, rename). Refuses a symlink.
pub fn save(vault: &Path, todoist_id: &str, base: &Base) -> Result<()> {
    let path = path_for(vault, todoist_id)?;
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(ShardsError::validation(format!(
                "{} is a symlink; refusing to write through it",
                path.display()
            )));
        }
    }
    let text = serde_json::to_string_pretty(base)
        .map_err(|e| ShardsError::validation(format!("cannot encode base snapshot: {e}")))?;
    atomic_write(&path, &text)
}

/// Every todoist id that has a base, sorted. A missing directory is an empty list.
pub fn ids(vault: &Path) -> Result<Vec<String>> {
    let dir = vault.join(".shards").join("todoist");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".json") {
            if path_for(vault, id).is_ok() {
                out.push(id.to_string());
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Delete a base. A missing file is fine.
pub fn remove(vault: &Path, todoist_id: &str) -> Result<()> {
    let path = path_for(vault, todoist_id)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn tombstone_path(vault: &Path, todoist_id: &str) -> Result<PathBuf> {
    check_id(todoist_id)?;
    Ok(vault
        .join(".shards")
        .join("todoist")
        .join("deleted")
        .join(format!("{todoist_id}.json")))
}

/// A local delete of a linked task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tombstone {
    /// Todoist's `updated_at` for the task when it was deleted here. A pull that sees the task
    /// active with this same value has nothing new to say; a different one is a Todoist change.
    pub remote_updated: Option<String>,
    /// The task came back here as a local task, so the item is never imported again.
    pub returned: bool,
}

/// Record that a linked task was deleted on either side, so a pull that still sees it in Todoist
/// (in the completed window, or active in a pull-only project) does not bring it back. Atomic;
/// refuses a symlink.
pub fn tombstone(vault: &Path, todoist_id: &str, remote_updated: Option<&str>) -> Result<()> {
    write_mark(vault, todoist_id, remote_updated, false)
}

/// Make the mark of a task that came back permanent: a later Todoist change to the old item must
/// not import a second copy of it.
pub fn mark_returned(vault: &Path, todoist_id: &str) -> Result<()> {
    write_mark(vault, todoist_id, None, true)
}

fn write_mark(
    vault: &Path,
    todoist_id: &str,
    remote_updated: Option<&str>,
    returned: bool,
) -> Result<()> {
    let path = tombstone_path(vault, todoist_id)?;
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(ShardsError::validation(format!(
                "{} is a symlink; refusing to write through it",
                path.display()
            )));
        }
    }
    let text = serde_json::json!({
        "todoist_id": todoist_id,
        "deleted_at": crate::timefmt::iso_seconds_z(&crate::timefmt::now_utc()),
        "remote_updated": remote_updated,
        "returned": returned,
    })
    .to_string();
    atomic_write(&path, &text)
}

/// The tombstone for this id, if any. A file that is present but unreadable still counts as a
/// tombstone (without a remote stamp), so a damaged marker never lets a deleted task come back.
pub fn tombstone_of(vault: &Path, todoist_id: &str) -> Result<Option<Tombstone>> {
    let path = tombstone_path(vault, todoist_id)?;
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let field = |name: &str| value.as_ref().and_then(|v| v.get(name));
    Ok(Some(Tombstone {
        remote_updated: field("remote_updated")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        returned: field("returned").and_then(|v| v.as_bool()) == Some(true),
    }))
}

/// Delete a tombstone. A missing file is fine.
pub fn clear_tombstone(vault: &Path, todoist_id: &str) -> Result<()> {
    let path = tombstone_path(vault, todoist_id)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn sample() -> Base {
        Base {
            snapshot: Snapshot {
                title: "Buy milk".into(),
                body: "2 l".into(),
                tags: vec!["home".into()],
                priority: "p2".into(),
                due: "2026-11-30".into(),
                deadline: String::new(),
                section: String::new(),
                project: "Inbox".into(),
                parent: String::new(),
                state: "open".into(),
            },
            recur: Some("every day".into()),
            remote_updated: Some("2026-11-29T10:00:00Z".into()),
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path(), "123").unwrap(), None);
        save(dir.path(), "123", &sample()).unwrap();
        assert_eq!(load(dir.path(), "123").unwrap(), Some(sample()));
        remove(dir.path(), "123").unwrap();
        assert_eq!(load(dir.path(), "123").unwrap(), None);
        remove(dir.path(), "123").unwrap();
    }

    #[test]
    fn load_of_a_corrupt_file_is_an_error_not_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_for(dir.path(), "9").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(dir.path(), "9").is_err());
    }

    #[test]
    fn save_is_atomic_no_partial_file_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_for(dir.path(), "7").unwrap();
        std::fs::create_dir_all(&path).unwrap();
        assert!(save(dir.path(), "7", &sample()).is_err());
        assert!(path.is_dir());
        let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, ["7.json"]);
    }

    #[test]
    fn save_refuses_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_for(dir.path(), "5").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let target = dir.path().join("elsewhere");
        std::fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(save(dir.path(), "5", &sample()).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn an_unsafe_todoist_id_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "..", "a/b", "../x", "a\\b", "x..y"] {
            assert!(
                matches!(
                    save(dir.path(), bad, &sample()),
                    Err(ShardsError::Validation(_))
                ),
                "{bad:?}"
            );
            assert!(load(dir.path(), bad).is_err());
            assert!(remove(dir.path(), bad).is_err());
        }
    }

    #[test]
    fn the_status_file_is_never_a_base_and_its_name_is_not_an_id() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), "123", &sample()).unwrap();
        let status = dir.path().join(".shards/todoist/status.json");
        std::fs::write(&status, "{}").unwrap();
        assert_eq!(ids(dir.path()).unwrap(), ["123"]);
        for result in [
            save(dir.path(), "status", &sample()),
            load(dir.path(), "status").map(|_| ()),
            remove(dir.path(), "status"),
        ] {
            assert!(matches!(result, Err(ShardsError::Validation(_))));
        }
        assert_eq!(std::fs::read_to_string(&status).unwrap(), "{}");
    }

    #[test]
    fn a_tombstone_round_trips_and_does_not_look_like_a_base() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(tombstone_of(dir.path(), "8").unwrap(), None);
        tombstone(dir.path(), "8", Some("2026-11-29T09:00:00Z")).unwrap();
        assert_eq!(
            tombstone_of(dir.path(), "8").unwrap(),
            Some(Tombstone {
                remote_updated: Some("2026-11-29T09:00:00Z".into()),
                returned: false
            })
        );
        assert!(ids(dir.path()).unwrap().is_empty());
        assert!(tombstone(dir.path(), "../x", None).is_err());
        clear_tombstone(dir.path(), "8").unwrap();
        assert_eq!(tombstone_of(dir.path(), "8").unwrap(), None);
        clear_tombstone(dir.path(), "8").unwrap();
    }
}
