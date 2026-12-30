//! What this laptop remembers between passes, in `<vault>/.shards/sync/`: one base per record
//! (the text both sides last agreed on), the cursor, and a small status file. Local changes are
//! the difference between files and bases, so there is no queue to lose.

use std::collections::BTreeMap;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::client::SyncRequest;
use super::record::Key;
use super::Record;
use crate::error::{Result, ShardsError};
use crate::storage::atomic::atomic_write;
use crate::storage::lock::{self, LockGuard};

/// How many lost claims the status file keeps.
const MAX_LOST_CLAIMS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    /// The hub revision this text was agreed at.
    pub rev: u64,
    pub text: String,
    /// The task's file name here, so that a file which can no longer be read as the task is not
    /// taken for a deleted one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// How far this laptop has read the hub's records, and which hub that was.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub hub: String,
    pub rev: u64,
    /// The hub's storage, as it named itself. Another one means the bases describe nothing.
    #[serde(default)]
    pub epoch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostClaim {
    pub id: String,
    pub holder: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// A record key, or the path of a file that could not be read as a task.
    pub what: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub last_success: Option<String>,
    pub last_error: Option<String>,
    pub unsynced: usize,
    pub lost_claims: Vec<LostClaim>,
    pub skipped: Vec<Skipped>,
    pub refused: Vec<Skipped>,
    pub held_deletes: Vec<String>,
}

impl Status {
    pub fn add_lost_claims(&mut self, new: &[LostClaim]) {
        self.lost_claims.extend_from_slice(new);
        let extra = self.lost_claims.len().saturating_sub(MAX_LOST_CLAIMS);
        self.lost_claims.drain(..extra);
    }
}

/// Last pass and the changes still pending in the current vault.
pub fn snapshot(cfg: &crate::config::Config) -> Result<Status> {
    let mut snapshot = status(cfg.vault());
    if cfg.sync.hub.is_some() {
        snapshot.unsynced = super::pass::unsynced(cfg)?;
    }
    Ok(snapshot)
}

fn dir(vault: &Path) -> PathBuf {
    vault.join(".shards").join("sync")
}

/// Refuse to follow a symlink: the vault may be shared, and these paths are written blind.
pub(super) fn no_symlink(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(ShardsError::validation(format!(
            "{} is a symlink; refusing to use it",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    no_symlink(path)?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| ShardsError::validation(format!("corrupt {}: {e}", path.display())))
}

fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    no_symlink(path)?;
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| ShardsError::validation(format!("cannot encode sync state: {e}")))?;
    atomic_write(path, &text)
}

pub(super) fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Only tasks and kept versions have bases: the laptop never sends a `todoist/` record.
fn base_path(vault: &Path, key: &Key) -> Option<PathBuf> {
    let (kind, name) = match key {
        Key::Task(id) => ("task", id),
        Key::Conflict(name) => ("conflict", name),
        _ => return None,
    };
    Some(
        dir(vault)
            .join("base")
            .join(kind)
            .join(format!("{name}.json")),
    )
}

pub fn load_base(vault: &Path, key: &str) -> Result<Option<Base>> {
    match Key::parse(key).and_then(|key| base_path(vault, &key)) {
        Some(path) => load(&path),
        None => Ok(None),
    }
}

pub fn save_base(vault: &Path, key: &str, base: &Base) -> Result<()> {
    match Key::parse(key).and_then(|key| base_path(vault, &key)) {
        Some(path) => save(&path, base),
        None => Ok(()),
    }
}

pub fn remove_base(vault: &Path, key: &str) -> Result<()> {
    match Key::parse(key).and_then(|key| base_path(vault, &key)) {
        Some(path) => remove_if_present(&path),
        None => Ok(()),
    }
}

/// Every base, by record key.
pub fn bases(vault: &Path) -> Result<BTreeMap<String, Base>> {
    let mut out = BTreeMap::new();
    for (kind, prefix) in [("task", ""), ("conflict", "conflict/")] {
        let entries = match std::fs::read_dir(dir(vault).join("base").join(kind)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let name = entry?.file_name().to_string_lossy().into_owned();
            // Temp files of an interrupted write start with a dot and fail the key check.
            let Some(name) = name.strip_suffix(".json") else {
                continue;
            };
            let key = format!("{prefix}{name}");
            if let Some(base) = load_base(vault, &key)? {
                out.insert(key, base);
            }
        }
    }
    Ok(out)
}

pub fn cursor(vault: &Path) -> Result<Cursor> {
    Ok(load(&dir(vault).join("cursor.json"))?.unwrap_or_default())
}

pub fn save_cursor(vault: &Path, cursor: &Cursor) -> Result<()> {
    save(&dir(vault).join("cursor.json"), cursor)
}

/// The request that may have reached the hub without its reply reaching us.
pub(super) fn request(vault: &Path) -> Result<Option<SyncRequest>> {
    load(&dir(vault).join("request.json"))
}

pub(super) fn save_request(vault: &Path, request: &SyncRequest) -> Result<()> {
    save(&dir(vault).join("request.json"), request)
}

pub(super) fn remove_request(vault: &Path) -> Result<()> {
    remove_if_present(&dir(vault).join("request.json"))
}

/// A missing or damaged status is the default one: it only reports, nothing depends on it.
pub fn status(vault: &Path) -> Status {
    load(&dir(vault).join("status.json"))
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn save_status(vault: &Path, status: &Status) -> Result<()> {
    save(&dir(vault).join("status.json"), status)
}

/// Forget every base, the cursor and the saved request, so the next pass uploads the whole vault.
/// For a new or emptied hub only.
pub fn reset(vault: &Path) -> Result<()> {
    remove_if_present(&dir(vault).join("cursor.json"))?;
    remove_request(vault)?;
    match std::fs::remove_dir_all(dir(vault).join("base")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Memory replica state is private and independent of the task stream's epoch and cursor.
pub(super) struct MemoryState(PathBuf);

impl MemoryState {
    pub fn open(vault: &Path) -> Result<Self> {
        let task_state = dir(vault);
        let root = task_state.join("memories");
        for path in [vault.join(".shards"), task_state, root.clone()] {
            no_symlink(&path)?;
        }
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&root)?;
        no_symlink(&root.join("base"))?;
        Ok(Self(root))
    }

    fn base_path(&self, key: &str) -> Option<PathBuf> {
        let (prefix, name) = match Key::parse(key)? {
            Key::Memory(id) => ("", id),
            Key::MemoryConflict(name) => ("copy-", name),
            _ => return None,
        };
        Some(self.0.join("base").join(format!("{prefix}{name}.json")))
    }

    pub fn bases(&self) -> Result<BTreeMap<String, Base>> {
        let mut out = BTreeMap::new();
        let entries = match std::fs::read_dir(self.0.join("base")) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let name = entry?.file_name();
            let Some(name) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
                continue;
            };
            let key = match name.strip_prefix("copy-") {
                Some(name) => format!("memory-conflict/{name}"),
                None => name.to_string(),
            };
            if let Some(path) = self.base_path(&key) {
                if let Some(base) = load(&path)? {
                    out.insert(key, base);
                }
            }
        }
        Ok(out)
    }

    pub fn save_base(&self, key: &str, base: &Base) -> Result<()> {
        if let Some(path) = self.base_path(key) {
            save(&path, base)?;
        }
        Ok(())
    }

    pub fn remove_base(&self, key: &str) -> Result<()> {
        if let Some(path) = self.base_path(key) {
            remove_if_present(&path)?;
        }
        Ok(())
    }

    pub fn cursor(&self) -> Result<Cursor> {
        Ok(load(&self.0.join("cursor.json"))?.unwrap_or_default())
    }

    pub fn save_cursor(&self, cursor: &Cursor) -> Result<()> {
        save(&self.0.join("cursor.json"), cursor)
    }

    pub fn request(&self) -> Result<Option<SyncRequest>> {
        load(&self.0.join("request.json"))
    }

    pub fn save_request(&self, request: &SyncRequest) -> Result<()> {
        save(&self.0.join("request.json"), request)
    }

    pub fn remove_request(&self) -> Result<()> {
        remove_if_present(&self.0.join("request.json"))
    }

    pub fn applying(&self) -> Result<Option<Record>> {
        load(&self.0.join("applying.json"))
    }

    pub fn save_applying(&self, record: &Record) -> Result<()> {
        save(&self.0.join("applying.json"), record)
    }

    pub fn remove_applying(&self) -> Result<()> {
        remove_if_present(&self.0.join("applying.json"))
    }

    pub fn reset(&self) -> Result<()> {
        self.remove_request()?;
        self.remove_applying()?;
        remove_if_present(&self.0.join("cursor.json"))?;
        match std::fs::remove_dir_all(self.0.join("base")) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Explicit relinking may discard both streams' state. Task-only resets leave this untouched.
pub fn reset_memories(vault: &Path) -> Result<()> {
    let task_state = dir(vault);
    let root = task_state.join("memories");
    for path in [vault.join(".shards"), task_state, root.clone()] {
        no_symlink(&path)?;
    }
    MemoryState(root).reset()
}

/// One pass at a time. `None` means another process is in one.
pub fn pass_lock(vault: &Path) -> Result<Option<LockGuard>> {
    match lock::acquire(&dir(vault).join("pass.lock")) {
        Ok(guard) => Ok(Some(guard)),
        Err(ShardsError::Lock(_)) => Ok(None),
        Err(other) => Err(other),
    }
}
