//! The vault side of a pull: index the mirrored tasks, create one, or update one in place.
//!
//! Every write goes through the same primitives as the task verbs — the entity lock, the one
//! canonical frontmatter order, `tasks::persist` and the atomic writer — so an imported task is
//! an ordinary task with three extra keys, not a second kind of file.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;

use crate::config::Config;
use crate::domain::recur::{self, Due};
use crate::domain::{taskline, tasks};
use crate::error::{Result, ShardsError};
use crate::fm::{Doc, Meta, Value};
use crate::model::common::ts_value;
use crate::model::task::{is_terminal, Task, TASK_FIELDS};
use crate::storage::safe_resolve;
use crate::timefmt::now_utc;
use crate::todoist::model::{Desired, Snapshot};

/// One task file as the pull read it.
pub struct VaultTask {
    pub id: String,
    pub path: PathBuf,
    pub task: Task,
    pub doc: Doc,
}

/// The state the vault currently represents, in the same shape as [`Desired::snapshot`].
pub fn local_snapshot(vault: &VaultTask) -> Snapshot {
    let task = &vault.task;
    let mut tags = task.tags.clone();
    tags.sort();
    Snapshot {
        title: task.title.clone(),
        body: taskline::without_line(&vault.doc.body, &task.id),
        tags,
        priority: task.priority.clone().unwrap_or_default(),
        due: task.due.map(|due| due.to_string()).unwrap_or_default(),
        deadline: task
            .deadline
            .map(|date| date.to_string())
            .unwrap_or_default(),
        section: task.section.clone().unwrap_or_default(),
        project: task.todoist_project.clone().unwrap_or_default(),
        parent: task.parent.clone().unwrap_or_default(),
        // A terminal status the vault has and Todoist does not must keep its own value: folding
        // `cancelled` into `done` made a local cancellation hash equal to a pushed `done`, so the
        // next pull rewrote it back without reporting a divergence.
        state: match task.status.as_str() {
            "done" => "done",
            "cancelled" => "cancelled",
            _ => "open",
        }
        .to_string(),
    }
}

/// The local snapshot of one task as the file stands right now, read under its entity lock.
/// `None` when the file is gone or unreadable. A sync calls this immediately before it sends a
/// push: a copy that moved since the scan must not be sent.
pub fn current_snapshot(cfg: &Config, id: &str) -> Result<Option<Snapshot>> {
    let _guard = tasks::lock_entity(cfg, id)?;
    let Ok(path) = tasks::resolve(cfg, id) else {
        return Ok(None);
    };
    Ok(snapshot_at(cfg, &path))
}

/// The local snapshot of the task file at `path`, with no lock and no id lookup: a reader's view.
/// `None` when the file is unreadable, hidden from the principal, or not a task.
pub fn snapshot_at(cfg: &Config, path: &Path) -> Option<Snapshot> {
    let doc = tasks::read_task_doc(cfg, path)?;
    let task = task_of(&doc.meta)?;
    Some(local_snapshot(&VaultTask {
        id: task.id.clone(),
        path: path.to_path_buf(),
        task,
        doc,
    }))
}

/// Whether the vault task still holds exactly the state the last pull wrote.
pub fn is_local_baseline(vault: &VaultTask) -> bool {
    vault
        .task
        .todoist_digest
        .as_deref()
        .is_some_and(|stored| stored == local_snapshot(vault).digest())
}

/// Every readable task file, in walk order.
pub fn index(cfg: &Config) -> Vec<VaultTask> {
    scan(cfg).0
}

/// Every readable task file, plus the task-folder files that could not be read as a task
/// (a truncated or malformed file, or one the principal may not see).
pub fn scan(cfg: &Config) -> (Vec<VaultTask>, Vec<PathBuf>) {
    let mut out = Vec::new();
    let mut unreadable = Vec::new();
    for path in tasks::task_files(cfg) {
        let parsed = tasks::read_task_doc(cfg, &path).and_then(|doc| {
            let task = task_of(&doc.meta)?;
            Some((doc, task))
        });
        match parsed {
            Some((doc, task)) => out.push(VaultTask {
                id: task.id.clone(),
                path,
                task,
                doc,
            }),
            None => unreadable.push(path),
        }
    }
    (out, unreadable)
}

/// Whether an unreadable task file might be the one linked to `todoist_id`.
///
/// Errs toward yes: only a file that is readable text, has a closed frontmatter block and does
/// not carry the id is ruled out. A truncated, binary or unreadable file may be the linked one,
/// so it blocks any decision that treats the link's file as missing.
pub fn may_hold_link(path: &Path, todoist_id: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return true;
    };
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return true;
    }
    let mut closed = false;
    for line in lines {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        if let Some(value) = line.strip_prefix("todoist_id:") {
            if value.trim().trim_matches(['"', '\'']) == todoist_id {
                return true;
            }
        }
    }
    !closed
}

fn task_of(meta: &Meta) -> Option<Task> {
    use crate::domain::FromMeta;
    Task::from_meta(meta)
}

/// The outcome of applying one desired task to the vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Updated,
    Unchanged,
    /// The vault and the pull both moved: nothing was written.
    Diverged,
}

/// Resolve and read one task, under the caller's entity lock: its path, its document and the
/// [`VaultTask`] view of it.
fn load_current(cfg: &Config, id: &str) -> Result<(PathBuf, Doc, VaultTask)> {
    let path = tasks::resolve(cfg, id)?;
    let doc = tasks::read_task_doc(cfg, &path)
        .ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;
    let Some(task) = task_of(&doc.meta) else {
        return Err(ShardsError::Malformed { path });
    };
    let current = VaultTask {
        id: task.id.clone(),
        path: path.clone(),
        task,
        doc: doc.clone(),
    };
    Ok((path, doc, current))
}

/// Create one imported task and return its new `t-` id.
pub fn create(cfg: &Config, desired: &Desired) -> Result<String> {
    let snapshot = &desired.snapshot;
    let completed = is_done(desired).then(|| desired.completed_at.unwrap_or_else(now_utc));
    let o = tasks::NewTask {
        priority: Some(snapshot.priority.clone()),
        tags: snapshot.tags.clone(),
        body: snapshot.body.clone(),
        due: non_empty(&snapshot.due),
        deadline: non_empty(&snapshot.deadline),
        section: non_empty(&snapshot.section),
        parent: non_empty(&snapshot.parent),
        ..tasks::NewTask::default()
    };
    // `owner` stays unset: a mirrored task is not owned by the agent that pulled it. The three
    // link keys ride along in the same transaction as the rest of the frontmatter.
    let extra = [
        ("owner".to_string(), Value::Null),
        ("todoist_id".to_string(), Value::str(&desired.todoist_id)),
        ("todoist_project".to_string(), Value::str(&snapshot.project)),
        ("todoist_digest".to_string(), Value::str(desired.digest())),
    ];
    let task = tasks::create_imported(cfg, &snapshot.title, o, &extra, completed)?;
    Ok(task.id)
}

/// An absent v2 value is `None`, never `Some("")`: create rejects a blank relation.
fn non_empty(raw: &str) -> Option<String> {
    (!raw.is_empty()).then(|| raw.to_string())
}

/// Take the Todoist link off a task, under its entity lock; every other field stays.
pub fn unlink(cfg: &Config, id: &str) -> Result<()> {
    let _guard = tasks::lock_entity(cfg, id)?;
    let (path, mut doc, current) = load_current(cfg, id)?;
    for key in ["todoist_id", "todoist_project", "todoist_digest"] {
        doc.meta.shift_remove(key);
    }
    doc.meta.insert("updated".into(), ts_value(&now_utc()));
    let meta = TASK_FIELDS.reorder(&doc.meta);
    tasks::validated(&meta, &current.id)?;
    doc.meta = meta;
    tasks::persist(cfg, &path, &doc, cfg.agent())
}

/// Apply the Todoist-owned fields onto an existing task.
///
/// The digest is checked again under the entity lock, so an edit that landed between the scan
/// and the write is a divergence, never an overwrite.
pub fn apply(cfg: &Config, vault: &VaultTask, desired: &Desired) -> Result<Applied> {
    let _guard = tasks::lock_entity(cfg, &vault.id)?;
    let (path, mut doc, current) = load_current(cfg, &vault.id)?;
    if current.task.todoist_id.as_deref() != Some(desired.todoist_id.as_str())
        || !is_local_baseline(&current)
    {
        return Ok(Applied::Diverged);
    }
    if local_snapshot(&current).digest() == desired.digest() {
        return Ok(Applied::Unchanged);
    }

    write_applied(cfg, &path, &mut doc, &current, desired)?;
    Ok(Applied::Updated)
}

/// Write the merged result of a three-way sync onto its task, under the entity lock.
///
/// Unlike [`apply`], the vault may differ from the last pull: the caller merged it already.
/// `expected` is the local snapshot the merge used; if the file moved since, nothing is written.
/// On a conflict the file as it stands is copied to `.conflicts/` before it is replaced.
pub fn apply_merged(
    cfg: &Config,
    vault: &VaultTask,
    expected: &Snapshot,
    desired: &Desired,
    conflict: bool,
) -> Result<Applied> {
    let _guard = tasks::lock_entity(cfg, &vault.id)?;
    let (path, mut doc, current) = load_current(cfg, &vault.id)?;
    let local = local_snapshot(&current);
    if current.task.todoist_id.as_deref() != Some(desired.todoist_id.as_str())
        || local.digest() != expected.digest()
    {
        return Ok(Applied::Diverged);
    }
    if local == desired.snapshot
        && current.task.todoist_digest.as_deref() == Some(desired.digest().as_str())
    {
        return Ok(Applied::Unchanged);
    }
    if conflict {
        tasks::keep_conflict_copy(cfg, &path, &current.id)?;
    }
    write_applied(cfg, &path, &mut doc, &current, desired)?;
    Ok(Applied::Updated)
}

fn write_applied(
    cfg: &Config,
    path: &Path,
    doc: &mut Doc,
    current: &VaultTask,
    desired: &Desired,
) -> Result<()> {
    let now = now_utc();
    apply_fields(&mut doc.meta, desired);
    doc.meta.insert("updated".into(), ts_value(&now));
    let done = is_done(desired);
    let was_done = is_terminal(&current.task.status);
    let cancelled = desired.snapshot.state == "cancelled";
    if cancelled {
        // A local cancellation is not a Todoist state: keep the status the vault has.
    } else if done {
        doc.meta.insert("status".into(), Value::str("done"));
        doc.meta.insert("claimed_by".into(), Value::Null);
        tasks::clear_claim_session(&mut doc.meta);
        let at = current
            .task
            .completed
            .or(desired.completed_at)
            .unwrap_or(now);
        doc.meta.insert("completed".into(), ts_value(&at));
    } else if was_done {
        doc.meta.insert("status".into(), Value::str("open"));
        doc.meta.insert("claimed_by".into(), Value::Null);
        tasks::clear_claim_session(&mut doc.meta);
        doc.meta.shift_remove("completed");
    }
    doc.body = desired.snapshot.body.clone();
    let meta = TASK_FIELDS.reorder(&doc.meta);
    tasks::validated(&meta, &current.id)?;
    doc.meta = meta;
    tasks::persist(cfg, path, doc, cfg.agent())?;
    move_if_needed(
        cfg,
        path,
        &current.id,
        if cancelled { was_done } else { done },
    )?;
    Ok(())
}

fn is_done(desired: &Desired) -> bool {
    desired.snapshot.state == "done"
}

/// Insert the fields a pull owns. v2-style absent values are removed, never written blank.
fn apply_fields(meta: &mut Meta, desired: &Desired) {
    let snapshot = &desired.snapshot;
    meta.insert("title".into(), Value::str(&snapshot.title));
    meta.insert("tags".into(), Value::strings(snapshot.tags.clone()));
    meta.insert("priority".into(), Value::str(&snapshot.priority));
    set_or_remove(meta, "due", due_value(&snapshot.due));
    set_or_remove(meta, "deadline", deadline_value(&snapshot.deadline));
    set_or_remove(meta, "section", text_value(&snapshot.section));
    set_or_remove(meta, "parent", text_value(&snapshot.parent));
    set_or_remove(meta, "todoist_project", text_value(&snapshot.project));
    meta.insert("todoist_id".into(), Value::str(&desired.todoist_id));
    meta.insert("todoist_digest".into(), Value::str(desired.digest()));
}

fn text_value(raw: &str) -> Option<Value> {
    (!raw.is_empty()).then(|| Value::str(raw))
}

fn due_value(raw: &str) -> Option<Value> {
    Due::parse(raw).ok().map(Due::to_value)
}

fn deadline_value(raw: &str) -> Option<Value> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .ok()
        .map(recur::date_value)
}

fn set_or_remove(meta: &mut Meta, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            meta.insert(key.to_string(), value);
        }
        None => {
            meta.shift_remove(key);
        }
    }
}

fn target_path(cfg: &Config, id: &str, done: bool) -> Result<PathBuf> {
    let folder = tasks::folder(cfg, if done { "done" } else { "open" })?;
    safe_resolve(&cfg.spaces, &folder.join(format!("{id}.md")))
}

/// Move a task between `open/` and `done/` after its status changed.
fn move_if_needed(cfg: &Config, path: &Path, id: &str, done: bool) -> Result<()> {
    let target = target_path(cfg, id, done)?;
    if target == path {
        return Ok(());
    }
    if target.exists() {
        return Err(ShardsError::Validation(format!(
            "todoist: cannot move {id} to {}: the target exists",
            target.display()
        )));
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::rename(path, &target)?;
    Ok(())
}

/// A task id that a Todoist task already owns, if exactly one does.
pub fn find<'a>(index: &'a [VaultTask], todoist_id: &str) -> Vec<&'a VaultTask> {
    index
        .iter()
        .filter(|task| task.task.todoist_id.as_deref() == Some(todoist_id))
        .collect()
}

/// A title for the report, trimmed to something a terminal can print.
pub fn display_title(title: &str) -> String {
    let flat = title.replace(['\n', '\r'], " ");
    let trimmed = flat.trim();
    if trimmed.chars().count() > 60 {
        format!("{}…", trimmed.chars().take(59).collect::<String>())
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::config::test_support::config_for;

    #[test]
    fn apply_waits_for_the_entity_lock_and_sees_what_was_written_under_it() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let mut desired = Desired {
            todoist_id: "101".into(),
            project_name: "Work".into(),
            snapshot: Snapshot {
                title: "Pulled".into(),
                body: String::new(),
                tags: Vec::new(),
                priority: "normal".into(),
                due: String::new(),
                deadline: String::new(),
                section: String::new(),
                project: "Work".into(),
                parent: String::new(),
                state: "open".into(),
            },
            completed_at: None,
            unsupported: Vec::new(),
        };
        let id = create(&cfg, &desired).unwrap();
        let vault = index(&cfg).remove(0);
        desired.snapshot.title = "Renamed in Todoist".into();

        let held = tasks::lock_entity(&cfg, &id).unwrap();
        let applied = std::thread::scope(|scope| {
            let writer = scope.spawn(|| apply(&cfg, &vault, &desired));
            std::thread::sleep(std::time::Duration::from_millis(300));
            let mut text = std::fs::read_to_string(&vault.path).unwrap();
            text.push_str("typed meanwhile\n");
            std::fs::write(&vault.path, text).unwrap();
            drop(held);
            writer.join().unwrap()
        });
        assert_eq!(applied.unwrap(), Applied::Diverged);
        let text = std::fs::read_to_string(&vault.path).unwrap();
        assert!(text.contains("typed meanwhile") && !text.contains("Renamed in Todoist"));
    }
}
