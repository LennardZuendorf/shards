//! `source` and `sync_state`: two derived, read-only fields for a task row.
//!
//! Neither is stored. `source` says where a task comes from and whether a local edit travels
//! back; `sync_state` says whether the file still matches what the last sync agreed on. A task
//! list is annotated in one pass: the conflicts folder is listed once and each linked task costs
//! one task-file read and one base read. A local task costs nothing.
//!
//! | `source`           | meaning                                                         |
//! |--------------------|-----------------------------------------------------------------|
//! | `local`            | no `todoist_id`                                                 |
//! | `todoist`          | linked, project on the push allow-list (two-way)                |
//! | `todoist_readonly` | linked, project not on the allow-list (pull only)               |
//!
//! | `sync_state` | meaning (linked tasks only; `null` for `local`)                        |
//! |--------------|------------------------------------------------------------------------|
//! | `conflict`   | a copy for this id sits in `<tasks>/.conflicts/` (wins over the rest)   |
//! | `synced`     | the file's snapshot equals the base snapshot                            |
//! | `pending`    | two-way, and the file differs from the base: a push is waiting          |
//! | `diverged`   | pull-only, and the file differs from the base: it is never pushed       |
//! | `unknown`    | the base or the file cannot be read, so nothing is claimed              |
//!
//! `conflict` stays until a person removes the copy; the sync never deletes one. Nothing here
//! reads, resolves or returns a token, and no read error text reaches a row.

use std::collections::HashSet;
use std::path::Path;

use serde_json::{Map, Value as Json};

use super::{base, is_pushed, store};
use crate::config::Config;
use crate::domain::tasks;

/// Where a task comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Local,
    Todoist,
    TodoistReadonly,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Local => "local",
            Source::Todoist => "todoist",
            Source::TodoistReadonly => "todoist_readonly",
        }
    }
}

/// How a linked task stands against its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    Synced,
    Pending,
    Diverged,
    Conflict,
    Unknown,
}

impl SyncState {
    pub fn as_str(self) -> &'static str {
        match self {
            SyncState::Synced => "synced",
            SyncState::Pending => "pending",
            SyncState::Diverged => "diverged",
            SyncState::Conflict => "conflict",
            SyncState::Unknown => "unknown",
        }
    }
}

/// What one annotation pass did, for tests and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Rows that carry a `todoist_id`.
    pub linked: usize,
    /// Directory listings of `<tasks>/.conflicts/`: at most one per pass.
    pub conflict_listings: usize,
    /// Base snapshot reads: at most one per linked task.
    pub base_reads: usize,
    /// Task file reads: at most one per linked task.
    pub task_reads: usize,
}

/// Add `source` and `sync_state` to one task object, or to every object of an array. Rows that
/// are not objects are left alone. Safe to run twice: the two keys are overwritten.
pub fn annotate(cfg: &Config, value: &mut Json) -> Stats {
    match value {
        Json::Array(items) => {
            let mut rows: Vec<&mut Map<String, Json>> =
                items.iter_mut().filter_map(Json::as_object_mut).collect();
            annotate_rows(cfg, &mut rows)
        }
        Json::Object(map) => annotate_rows(cfg, &mut [map]),
        _ => Stats::default(),
    }
}

fn annotate_rows(cfg: &Config, rows: &mut [&mut Map<String, Json>]) -> Stats {
    let mut stats = Stats::default();
    // Lists are built lazily: a vault with no linked task never lists the conflicts folder.
    let mut conflicts: Option<HashSet<String>> = None;
    for row in rows.iter_mut() {
        let Some(todoist_id) = link_of(row) else {
            row.insert("source".into(), Json::String(Source::Local.as_str().into()));
            row.insert("sync_state".into(), Json::Null);
            continue;
        };
        stats.linked += 1;
        let conflicts = conflicts.get_or_insert_with(|| {
            stats.conflict_listings += 1;
            conflict_ids(cfg)
        });
        let two_way = two_way(cfg, row);
        let id = row.get("id").and_then(Json::as_str).unwrap_or_default();
        let state = if conflicts.contains(id) {
            SyncState::Conflict
        } else {
            state_of(cfg, row, &todoist_id, two_way, &mut stats)
        };
        let source = if two_way {
            Source::Todoist
        } else {
            Source::TodoistReadonly
        };
        row.insert("source".into(), Json::String(source.as_str().into()));
        row.insert("sync_state".into(), Json::String(state.as_str().into()));
    }
    stats
}

/// The row's `todoist_id` as text. A bare number counts (an unquoted YAML scalar); blank does not.
fn link_of(row: &Map<String, Json>) -> Option<String> {
    match row.get("todoist_id")? {
        Json::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Whether the task's mirrored project is on the push allow-list.
fn two_way(cfg: &Config, row: &Map<String, Json>) -> bool {
    let project = row.get("todoist_project").and_then(Json::as_str);
    match (&cfg.todoist, project) {
        (Some(todoist), Some(project)) => is_pushed(todoist, project),
        _ => false,
    }
}

fn state_of(
    cfg: &Config,
    row: &Map<String, Json>,
    todoist_id: &str,
    two_way: bool,
    stats: &mut Stats,
) -> SyncState {
    stats.base_reads += 1;
    let Ok(Some(base)) = base::load(cfg.vault(), todoist_id) else {
        return SyncState::Unknown;
    };
    let Some(path) = row.get("path").and_then(Json::as_str) else {
        return SyncState::Unknown;
    };
    stats.task_reads += 1;
    let Some(local) = store::snapshot_at(cfg, Path::new(path)) else {
        return SyncState::Unknown;
    };
    match (local == base.snapshot, two_way) {
        (true, _) => SyncState::Synced,
        (false, true) => SyncState::Pending,
        (false, false) => SyncState::Diverged,
    }
}

/// The task ids that have at least one file in `<tasks>/.conflicts/`. A copy is named
/// `<id>.<stamp>.md`; ids hold no dot, so the id is the name up to its first dot. A missing or
/// unreadable folder is an empty set.
fn conflict_ids(cfg: &Config) -> HashSet<String> {
    let Ok(root) = tasks::root(cfg) else {
        return HashSet::new();
    };
    let Ok(entries) = std::fs::read_dir(root.join(".conflicts")) else {
        return HashSet::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (id, rest) = name.split_once('.')?;
            (rest.ends_with("md")).then(|| id.to_string())
        })
        .collect()
}
