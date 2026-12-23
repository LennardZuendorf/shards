//! One sync pass: send what differs from the bases, then write what the hub answers.
//!
//! The order of writes is the crash safety: a file before its base, bases before the cursor. A
//! crash anywhere only repeats work, and the hub answers a repeated request with the same vault.
//! A record is written only if the file still holds what this pass read. Otherwise the cursor
//! stays before it and the next pass sends the newer edit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::client::{Client, SyncRequest, KIND_HUB};
use super::record::{self, Key};
use super::state::{self, Base, Cursor, LostClaim, Skipped};
use super::{Change, Outcome, Record, Verdict};
use crate::config::Config;
use crate::domain::{tasks, FromMeta};
use crate::error::{Result, ShardsError};
use crate::model::common::{meta_str, meta_time};
use crate::model::task::{is_terminal, Task};
use crate::storage::walk::{iter_md, MAX_FILE_BYTES};
use crate::storage::{atomic_write, create_lock, hold, lock, safe_resolve};
use crate::timefmt::{iso_seconds_z, iso_z, now_utc};

/// The most changes one request carries.
pub const MAX_CHANGES: usize = 200;
/// The most change bytes one request carries. The hub takes 2 MiB, and the JSON around the changes
/// needs some of it.
pub const MAX_BATCH_BYTES: usize = 2 * 1024 * 1024 - 64 * 1024;
/// Above this many missing tasks, and a fifth of all tasks, deletes wait for a person.
const HELD_ABOVE: usize = 5;
/// How long to wait for another pass: the daemon runs them on its own, so a command meets one
/// often and should not fail for it.
const PASS_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Send the deletes the mass-delete guard would hold.
    pub allow_deletes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Renamed {
    pub from: String,
    pub to: String,
}

/// What one pass did.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub sent: usize,
    pub merged: usize,
    pub conflicts: usize,
    /// Files written from hub records.
    pub written: usize,
    /// Files removed because the hub deleted them.
    pub removed: usize,
    pub renamed: Vec<Renamed>,
    pub lost_claims: Vec<LostClaim>,
    pub skipped: Vec<Skipped>,
    pub held_deletes: Vec<String>,
    /// Local changes the hub does not have yet.
    pub unsynced: usize,
}

struct LocalFile {
    path: PathBuf,
    text: String,
    edited: String,
}

#[derive(Default)]
struct Scan {
    tasks: BTreeMap<String, LocalFile>,
    conflicts: BTreeMap<String, LocalFile>,
    /// Record keys whose file cannot be trusted: never sent, deleted or overwritten.
    blocked: BTreeMap<String, String>,
    skipped: Vec<Skipped>,
    /// The text of files that are not readable tasks, to recognise whose they might be.
    unreadable: Vec<String>,
}

/// The local side of one pass.
struct Local {
    scan: Scan,
    bases: BTreeMap<String, Base>,
    changes: BTreeMap<String, Change>,
    held: Vec<String>,
    folder_gone: bool,
}

fn skipped(what: impl Into<String>, reason: impl Into<String>) -> Skipped {
    Skipped {
        what: what.into(),
        reason: reason.into(),
    }
}

/// The later of `updated` and the file's modification time: an editor save moves only the latter.
fn edit_time(path: &Path, updated: Option<DateTime<Utc>>) -> String {
    let modified = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(DateTime::<Utc>::from);
    iso_z(&updated.max(modified).unwrap_or_else(now_utc))
}

fn is_task_key(id: &str) -> bool {
    matches!(Key::parse(id), Some(Key::Task(_)))
}

/// Read one task file into `(id, file)`, or say why it cannot be one.
fn read_task(path: &Path, text: &str) -> std::result::Result<(String, String), &'static str> {
    let doc = record::parse(text).ok_or("no readable frontmatter")?;
    let id = meta_str(&doc.meta, "id").ok_or("no id")?;
    if !is_task_key(id) {
        return Err("its id is not a task id");
    }
    let task = Task::from_meta(&doc.meta).ok_or("not a valid task")?;
    Ok((id.to_string(), edit_time(path, task.updated)))
}

fn scan(cfg: &Config) -> Result<Scan> {
    let mut out = Scan::default();
    for path in tasks::task_files(cfg) {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let parsed = std::fs::read_to_string(&path)
            .map_err(|_| "not readable as UTF-8 text")
            .and_then(|text| {
                read_task(&path, &text)
                    .map(|(id, edited)| (id, edited, text.clone()))
                    .inspect_err(|_| out.unreadable.push(text.clone()))
            });
        match parsed {
            Ok((id, edited, text)) => {
                let file = LocalFile {
                    path: path.clone(),
                    text,
                    edited,
                };
                if let Some(other) = out.tasks.insert(id.clone(), file) {
                    let reason = format!("two files carry this id, one is {}", path.display());
                    out.skipped
                        .push(skipped(other.path.display().to_string(), &reason));
                    out.blocked.insert(id, reason);
                }
            }
            Err(reason) => {
                out.skipped
                    .push(skipped(path.display().to_string(), reason));
                if is_task_key(stem) {
                    out.blocked.insert(stem.to_string(), reason.to_string());
                }
            }
        }
    }
    let blocked = &out.blocked;
    out.tasks.retain(|id, _| !blocked.contains_key(id));

    let dir = tasks::root(cfg)?.join(".conflicts");
    for path in iter_md(&dir, false, &[]) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let key = format!("conflict/{name}");
        if Key::parse(&key).is_none() {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            let edited = edit_time(&path, None);
            out.conflicts.insert(key, LocalFile { path, text, edited });
        }
    }
    Ok(out)
}

/// Whether a file that is not in the scan may still be this task's.
fn may_exist(cfg: &Config, scan: &Scan, id: &str) -> Result<bool> {
    let root = tasks::root(cfg)?;
    let on_disk = tasks::TASK_SUBDIRS
        .iter()
        .any(|sub| std::fs::symlink_metadata(root.join(sub).join(format!("{id}.md"))).is_ok());
    let named = |line: &str| {
        line.strip_prefix("id:")
            .is_some_and(|v| v.trim().trim_matches(['"', '\'']) == id)
    };
    Ok(on_disk || scan.unreadable.iter().any(|text| text.lines().any(named)))
}

fn local(cfg: &Config, options: Options) -> Result<Local> {
    let mut scan = scan(cfg)?;
    let bases = state::bases(cfg.vault())?;
    let mut changes = BTreeMap::new();
    for (id, file) in &scan.tasks {
        let base = bases.get(id);
        if base.is_some_and(|base| record::same(&base.text, &file.text)) {
            continue;
        }
        let change = Change {
            key: id.clone(),
            base: base.map(|base| base.text.clone()),
            text: Some(file.text.clone()),
            edited: file.edited.clone(),
            deleted: None,
        };
        changes.insert(id.clone(), change);
    }

    let mut missing_tasks = Vec::new();
    let mut missing_copies = Vec::new();
    let mut task_bases = 0usize;
    for key in bases.keys() {
        match Key::parse(key) {
            Some(Key::Task(id)) => {
                task_bases += 1;
                if scan.tasks.contains_key(&id) || scan.blocked.contains_key(&id) {
                    continue;
                }
                if may_exist(cfg, &scan, &id)? {
                    let reason = "its file is there but cannot be read as this task";
                    scan.blocked.insert(id, reason.to_string());
                } else {
                    missing_tasks.push(id);
                }
            }
            Some(Key::Conflict(_)) if !scan.conflicts.contains_key(key) => {
                missing_copies.push(key.clone());
            }
            _ => {}
        }
    }

    // An unmounted or half-synced vault must not delete everything.
    let folder_gone = task_bases > 0 && !tasks::folders_present(cfg);
    let many = missing_tasks.len() > HELD_ABOVE && missing_tasks.len() * HELD_ABOVE > task_bases;
    let mut held = Vec::new();
    let mut send = Vec::new();
    for (keys, hold) in [
        (missing_tasks, folder_gone || many),
        (missing_copies, folder_gone),
    ] {
        if hold && !options.allow_deletes {
            held.extend(keys);
        } else {
            send.extend(keys);
        }
    }
    let now = iso_z(&now_utc());
    for key in send {
        let change = Change {
            key: key.clone(),
            base: bases.get(&key).map(|base| base.text.clone()),
            text: None,
            edited: now.clone(),
            deleted: None,
        };
        changes.insert(key, change);
    }
    Ok(Local {
        scan,
        bases,
        changes,
        held,
        folder_gone: folder_gone && !options.allow_deletes,
    })
}

/// How many local changes the hub does not have yet.
pub fn unsynced(cfg: &Config) -> Result<usize> {
    let local = local(cfg, Options::default())?;
    Ok(local.changes.len() + local.held.len() + local.scan.blocked.len())
}

/// Exchange changes and records with the hub until neither side has more.
pub fn run(cfg: &Config, client: &Client, options: Options) -> Result<Report> {
    let hub = cfg.sync.hub.clone().ok_or_else(not_linked)?;
    let vault = cfg.vault();
    tasks::root(cfg)?;
    let waiting_since = Instant::now();
    let guard = loop {
        if let Some(guard) = state::pass_lock(vault)? {
            break guard;
        }
        if waiting_since.elapsed() >= PASS_WAIT {
            return Err(ShardsError::Lock(
                "sync: busy, another pass is running; nothing was changed".to_string(),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut report = Report::default();
    let result = exchange(cfg, client, options, hub, guard.path(), &mut report);

    // The status is advisory: a pass never fails because it could not be written.
    let mut status = state::status(vault);
    match &result {
        Ok(()) => {
            status.last_success = Some(iso_seconds_z(&now_utc()));
            status.last_error = None;
        }
        Err(error) => status.last_error = Some(error.to_string()),
    }
    report.unsynced = unsynced(cfg).unwrap_or(status.unsynced);
    status.unsynced = report.unsynced;
    status.skipped = report.skipped.clone();
    status.held_deletes = report.held_deletes.clone();
    status.add_lost_claims(&report.lost_claims);
    let _ = state::save_status(vault, &status);
    result.map(|()| report)
}

pub fn not_linked() -> ShardsError {
    ShardsError::Validation(
        "sync: this vault is not linked to a hub (run `shards sync setup --hub URL`)".to_string(),
    )
}

fn exchange(
    cfg: &Config,
    client: &Client,
    options: Options,
    hub: String,
    lock_file: &Path,
    report: &mut Report,
) -> Result<()> {
    let vault = cfg.vault();
    let mut cursor = state::cursor(vault)?;
    if cursor.hub != hub {
        // Bases describe what one hub holds. Against another they would hide local tasks.
        state::reset(vault)?;
        cursor = Cursor { hub, rev: 0 };
        state::save_cursor(vault, &cursor)?;
    }
    let local = local(cfg, options)?;
    report.skipped = local.scan.skipped.clone();
    report.held_deletes = local.held.clone();
    let mut pass = Pass {
        cfg,
        snapshot: BTreeMap::new(),
        paths: BTreeMap::new(),
        bases: local.bases,
        unsent: local.changes,
        blocked: local.scan.blocked,
        held: BTreeMap::new(),
        folder_gone: local.folder_gone,
        report,
    };
    for (key, file) in local.scan.tasks.into_iter().chain(local.scan.conflicts) {
        pass.snapshot.insert(key.clone(), file.text);
        pass.paths.insert(key, file.path);
    }

    let mut since = cursor.rev;
    let mut first = true;
    let mut more = false;
    loop {
        let batch = pass.next_batch()?;
        if batch.is_empty() && !first && !more {
            return Ok(());
        }
        first = false;
        lock::touch(lock_file);
        let reply = client.sync(&SyncRequest {
            since,
            changes: &batch,
        })?;
        if reply.rev < since {
            return Err(ShardsError::kinded(
                KIND_HUB,
                "sync: the hub is behind this laptop, as if it lost data; run `shards sync setup` again",
            ));
        }
        let mut sent: BTreeMap<String, Change> =
            batch.into_iter().map(|c| (c.key.clone(), c)).collect();
        pass.report.sent += sent.len();
        for outcome in reply.results {
            if let Some(change) = sent.remove(&outcome.key) {
                pass.outcome(outcome, change, reply.rev)?;
            }
        }
        for record in &reply.records {
            pass.apply(record)?;
        }
        let next = match reply.records.last() {
            Some(last) if reply.more => last.rev,
            _ => reply.rev,
        };
        more = reply.more && next > since;
        since = since.max(next);
        let before_held = pass.held.values().min().map(|rev| rev.saturating_sub(1));
        cursor.rev = before_held.map_or(since, |rev| rev.min(since));
        state::save_cursor(vault, &cursor)?;
    }
}

/// What applying one record came to.
enum Applied {
    Done,
    /// Not written, and the cursor must not pass it. The reason is shown when there is one.
    Held(Option<String>),
}

fn raced() -> Applied {
    Applied::Held(Some(
        "changed while syncing; the next pass sends the newer edit".to_string(),
    ))
}

/// The text at `path`, `None` when there is no file.
fn current(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Check a task record from the hub before it becomes a file. Returns whether it files under
/// `done/`.
fn validate(id: &str, text: &str) -> std::result::Result<bool, &'static str> {
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err("the hub's text is too large");
    }
    let doc = record::parse(text).ok_or("the hub's text has no readable frontmatter")?;
    if meta_str(&doc.meta, "id") != Some(id) {
        return Err("the hub's text carries another id");
    }
    let task = Task::from_meta(&doc.meta).ok_or("the hub's text is not a valid task")?;
    Ok(is_terminal(&task.status))
}

fn folder_name(done: bool) -> &'static str {
    if done {
        "done"
    } else {
        "open"
    }
}

/// Replace the whole-word id `old` with `new`.
fn replace_id(text: &str, old: &str, new: &str) -> String {
    let word = |c: char| c.is_ascii_alphanumeric();
    let mut out = String::new();
    let mut parts = text.split(old).peekable();
    while let Some(part) = parts.next() {
        out.push_str(part);
        if let Some(next) = parts.peek() {
            let inside = part.chars().last().is_some_and(word) || next.starts_with(word);
            out.push_str(if inside { old } else { new });
        }
    }
    out
}

fn created(text: &str) -> Option<DateTime<Utc>> {
    record::parse(text).and_then(|doc| meta_time(&doc.meta, "created"))
}

struct Pass<'a> {
    cfg: &'a Config,
    /// What this pass read (or has since written), by key. Absent means no file.
    snapshot: BTreeMap<String, String>,
    paths: BTreeMap<String, PathBuf>,
    bases: BTreeMap<String, Base>,
    unsent: BTreeMap<String, Change>,
    blocked: BTreeMap<String, String>,
    /// Records not written, with their revision.
    held: BTreeMap<String, u64>,
    folder_gone: bool,
    report: &'a mut Report,
}

impl Pass<'_> {
    fn next_batch(&mut self) -> Result<Vec<Change>> {
        let mut batch = Vec::new();
        let mut bytes = 0usize;
        while batch.len() < MAX_CHANGES {
            let Some((key, change)) = self.unsent.pop_first() else {
                break;
            };
            let size = serde_json::to_vec(&change)
                .map_err(|e| ShardsError::validation(format!("sync: cannot encode {key}: {e}")))?
                .len();
            if size > MAX_BATCH_BYTES {
                let reason = "too large to sync";
                self.report.skipped.push(skipped(&key, reason));
                self.blocked.insert(key, reason.to_string());
                continue;
            }
            if bytes + size > MAX_BATCH_BYTES {
                self.unsent.insert(key, change);
                break;
            }
            bytes += size;
            batch.push(change);
        }
        Ok(batch)
    }

    /// Both sides now share `text`.
    fn agreed(&mut self, key: &str, text: String, rev: u64) -> Result<()> {
        let base = Base { rev, text };
        state::save_base(self.cfg.vault(), key, &base)?;
        self.bases.insert(key.to_string(), base);
        Ok(())
    }

    fn forget(&mut self, key: &str) -> Result<()> {
        state::remove_base(self.cfg.vault(), key)?;
        self.bases.remove(key);
        Ok(())
    }

    fn outcome(&mut self, outcome: Outcome, change: Change, rev: u64) -> Result<()> {
        let key = change.key;
        match outcome.verdict {
            Verdict::Invalid { message } => {
                // The hub's record must not replace an edit the hub refused.
                self.report.skipped.push(skipped(&key, &message));
                self.blocked.insert(key, message);
                return Ok(());
            }
            Verdict::Renamed { id } => return self.rekey(&key, &id, change.text),
            Verdict::ClaimLost { holder } => self.report.lost_claims.push(LostClaim {
                id: key.clone(),
                holder,
                at: iso_seconds_z(&now_utc()),
            }),
            Verdict::Accepted => {
                if change.text.is_none() {
                    return self.forget(&key);
                }
            }
            Verdict::Merged => self.report.merged += 1,
            Verdict::Conflict => self.report.conflicts += 1,
        }
        // The hub has taken this text in, so it is the common ancestor of whatever either side
        // does next, even if the record that answers it cannot be written now.
        match change.text {
            Some(text) => self.agreed(&key, text, rev),
            None => Ok(()),
        }
    }

    /// The hub stored the new task `old` as `new`, because `old` names another task there. Move
    /// the local file over, so the next records give both and no copy.
    fn rekey(&mut self, old: &str, new: &str, sent: Option<String>) -> Result<()> {
        if !is_task_key(new) || new == old {
            let reason = "the hub renamed it to an unusable id";
            self.report.skipped.push(skipped(old, reason));
            self.blocked.insert(old.to_string(), reason.to_string());
            return Ok(());
        }
        let root = tasks::root(self.cfg)?.to_path_buf();
        let _create = hold(&create_lock(&root))?;
        let _old = tasks::lock_entity(self.cfg, old)?;
        let _new = tasks::lock_entity(self.cfg, new)?;
        let Some(path) = self.paths.get(old).cloned() else {
            return self.forget(old);
        };
        let Some(now) = current(&path)? else {
            return self.forget(old);
        };
        let sent = sent.unwrap_or_else(|| now.clone());
        let taken = self.paths.contains_key(new)
            || tasks::TASK_SUBDIRS
                .iter()
                .any(|sub| root.join(sub).join(format!("{new}.md")).exists());
        if taken && now != sent {
            let reason = format!("edited while the hub moved it to {new}; merge it by hand");
            self.report.skipped.push(skipped(old, &reason));
            self.blocked.insert(old.to_string(), reason);
            return Ok(());
        }
        if !taken {
            let moved = replace_id(&now, old, new);
            let ancestor = replace_id(&sent, old, new);
            let done = validate(new, &moved).unwrap_or(false);
            let dest = root.join(folder_name(done)).join(format!("{new}.md"));
            let dest = safe_resolve(&self.cfg.spaces, &dest)?;
            atomic_write(&dest, &moved)?;
            self.agreed(new, ancestor.clone(), 0)?;
            // An edit made since the scan stays: it differs from this, so it is sent next.
            let seen = if now == sent { moved } else { ancestor };
            self.snapshot.insert(new.to_string(), seen);
            self.paths.insert(new.to_string(), dest);
        }
        match self.bases.get(old) {
            // The base is the hub's task, which this file had replaced.
            Some(base) if created(&base.text) != created(&sent) => {
                atomic_write(&path, &base.text)?;
                self.snapshot.insert(old.to_string(), base.text.clone());
            }
            _ => {
                state::remove_if_present(&path)?;
                self.forget(old)?;
                self.snapshot.remove(old);
                self.paths.remove(old);
            }
        }
        self.report.renamed.push(Renamed {
            from: old.to_string(),
            to: new.to_string(),
        });
        Ok(())
    }

    fn apply(&mut self, record: &Record) -> Result<()> {
        let text = record.text.as_deref();
        let applied = match Key::parse(&record.key) {
            None => {
                self.report
                    .skipped
                    .push(skipped(&record.key, "the hub sent an unknown key"));
                Applied::Done
            }
            Some(Key::Todoist(stem)) => self.mirror(&stem, text)?,
            Some(_) if self.unsent.contains_key(&record.key) => Applied::Held(None),
            Some(_) if self.blocked.contains_key(&record.key) => Applied::Held(None),
            Some(Key::Conflict(name)) => self.copy(&record.key, &name, record.rev, text)?,
            Some(Key::Task(id)) => self.task(&id, record.rev, text)?,
        };
        match applied {
            Applied::Done => {
                self.held.remove(&record.key);
            }
            Applied::Held(reason) => {
                if let Some(reason) = reason {
                    self.report.skipped.push(skipped(&record.key, reason));
                }
                self.held.insert(record.key.clone(), record.rev);
            }
        }
        Ok(())
    }

    fn task(&mut self, id: &str, rev: u64, text: Option<&str>) -> Result<Applied> {
        if self.folder_gone {
            return Ok(Applied::Held(None));
        }
        let done = match text.map(|text| validate(id, text)).transpose() {
            Ok(done) => done.unwrap_or(false),
            Err(reason) => {
                self.report.skipped.push(skipped(id, reason));
                return Ok(Applied::Done);
            }
        };
        let root = tasks::root(self.cfg)?.to_path_buf();
        let seen = self.snapshot.get(id).cloned();
        // A new file also takes the allocator lock, so `task new` cannot pick this id now.
        let _create = match seen {
            None => Some(hold(&create_lock(&root))?),
            Some(_) => None,
        };
        let _guard = tasks::lock_entity(self.cfg, id)?;

        let mut candidates: Vec<PathBuf> = self.paths.get(id).cloned().into_iter().collect();
        for sub in tasks::TASK_SUBDIRS {
            let path = root.join(sub).join(format!("{id}.md"));
            let path = safe_resolve(&self.cfg.spaces, &path)?;
            if !candidates.contains(&path) {
                candidates.push(path);
            }
        }
        candidates.retain(|path| std::fs::symlink_metadata(path).is_ok());
        if candidates.len() > 1 {
            return Ok(Applied::Held(Some("two files carry this id".to_string())));
        }
        let path = candidates.pop();
        let now = match &path {
            Some(path) => current(path)?,
            None => None,
        };

        let Some(text) = text else {
            if let (Some(path), Some(now)) = (&path, &now) {
                if Some(now) != seen.as_ref() {
                    return Ok(raced());
                }
                self.cfg.trash_file(path)?;
                self.report.removed += 1;
            }
            self.snapshot.remove(id);
            self.paths.remove(id);
            self.forget(id)?;
            return Ok(Applied::Done);
        };

        let holds = now.as_ref().is_some_and(|now| record::same(now, text));
        if !holds && now != seen {
            return Ok(raced());
        }
        let name = path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(|| PathBuf::from(format!("{id}.md")), PathBuf::from);
        let dest = safe_resolve(&self.cfg.spaces, &root.join(folder_name(done)).join(name))?;
        // Write where the file is, then move it: at no instant are there two files.
        let at = path.unwrap_or_else(|| dest.clone());
        if !holds {
            atomic_write(&at, text)?;
            self.report.written += 1;
        }
        if at != dest {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&at, &dest)?;
        }
        let kept = if holds { now } else { None };
        self.snapshot
            .insert(id.to_string(), kept.unwrap_or_else(|| text.to_string()));
        self.paths.insert(id.to_string(), dest);
        self.agreed(id, text.to_string(), rev)?;
        Ok(Applied::Done)
    }

    /// A kept version in `.conflicts/`. A copy this laptop made itself is never overwritten.
    fn copy(&mut self, key: &str, name: &str, rev: u64, text: Option<&str>) -> Result<Applied> {
        if self.folder_gone {
            return Ok(Applied::Held(None));
        }
        let path = tasks::root(self.cfg)?.join(".conflicts").join(name);
        let path = safe_resolve(&self.cfg.spaces, &path)?;
        let now = current(&path)?;
        let base = self.bases.get(key).map(|base| base.text.clone());
        let unchanged = now.is_some() && now == base;
        match text {
            Some(text) if text.len() as u64 > MAX_FILE_BYTES => {
                self.report
                    .skipped
                    .push(skipped(key, "the hub's text is too large"));
            }
            Some(text) if now.as_deref() == Some(text) => {
                self.agreed(key, text.to_string(), rev)?;
            }
            // Deleted here and the delete is held: leave it deleted.
            Some(_) if now.is_none() && base.is_some() => return Ok(Applied::Held(None)),
            Some(text) if now.is_none() || unchanged => {
                atomic_write(&path, text)?;
                self.report.written += 1;
                self.agreed(key, text.to_string(), rev)?;
            }
            Some(_) => self
                .report
                .skipped
                .push(skipped(key, "a different local file has this name")),
            None => {
                if unchanged {
                    self.cfg.trash_file(&path)?;
                    self.report.removed += 1;
                }
                self.forget(key)?;
            }
        }
        Ok(Applied::Done)
    }

    /// Todoist's files are the hub's while linked, so they are copied as sent.
    fn mirror(&mut self, stem: &str, text: Option<&str>) -> Result<Applied> {
        let dir = self.cfg.vault().join(".shards").join("todoist");
        let path = dir.join(format!("{stem}.json"));
        for at in [&dir, &dir.join("deleted"), &path] {
            state::no_symlink(at)?;
        }
        match text {
            Some(text) if current(&path)?.as_deref() != Some(text) => atomic_write(&path, text)?,
            Some(_) => {}
            None => state::remove_if_present(&path)?,
        }
        Ok(Applied::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::replace_id;

    #[test]
    fn only_the_whole_id_is_replaced() {
        assert_eq!(
            replace_id("id: t-AB\n- [ ] x t-AB, not t-ABC", "t-AB", "t-NEW"),
            "id: t-NEW\n- [ ] x t-NEW, not t-ABC"
        );
    }
}
