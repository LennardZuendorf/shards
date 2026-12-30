//! One sync pass: send what differs from the bases, then write what the hub answers.
//!
//! The order of writes is the crash safety: a file before its base, bases before the cursor. A
//! request with changes is saved before it is sent and asked again until its verdicts are
//! recorded, so a lost reply never makes the hub apply a change twice. A record is written only if
//! the file still holds what this pass read. Otherwise the cursor stays before it and the next pass
//! sends the newer edit.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::client::{Client, SyncReply, SyncRequest, KIND_REFUSED, KIND_RESET};
use super::record::{self, Key};
use super::state::{self, Base, Cursor, LostClaim, Skipped};
use super::{Change, Outcome, Record, Verdict};
use crate::config::Config;
use crate::domain::{tasks, FromMeta};
use crate::error::{Result, ShardsError};
use crate::model::common::{meta_str, meta_time};
use crate::model::task::{is_terminal, Task};
use crate::storage::atomic::replace_unchanged;
use crate::storage::lock::LockGuard;
use crate::storage::walk::{iter_md, MAX_FILE_BYTES};
use crate::storage::{atomic_write, create_lock, hold, lock, safe_resolve};
use crate::timefmt::{iso_seconds_z, iso_z, now_utc};

/// The most changes one request carries.
pub const MAX_CHANGES: usize = 200;
/// The most change bytes one request carries. The hub takes 2 MiB, and the JSON around the changes
/// needs some of it.
pub const MAX_BATCH_BYTES: usize = 2 * 1024 * 1024 - 64 * 1024;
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
    /// Changes the hub would not store, each asked alone. They stay here and are tried again.
    pub refused: Vec<Skipped>,
    /// Changes the hub answered as invalid. They are listed in `skipped` too.
    #[serde(skip)]
    pub invalid: usize,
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
    /// Files that are not readable tasks, to recognise whose they might be.
    unreadable: Vec<Unreadable>,
}

struct Unreadable {
    path: PathBuf,
    /// As much text as could be read; empty when nothing was.
    text: String,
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
    let files = tasks::task_files(cfg);
    for path in &files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let bytes = std::fs::read(path).unwrap_or_default();
        let parsed = std::str::from_utf8(&bytes)
            .map_err(|_| "not readable as UTF-8 text")
            .and_then(|text| {
                read_task(path, text).map(|(id, edited)| (id, edited, text.to_string()))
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
                out.unreadable.push(Unreadable {
                    path: path.clone(),
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                });
            }
        }
    }
    for path in unwalked(cfg, &files)? {
        let reason = "over the size limit, or not a plain file";
        out.skipped
            .push(skipped(path.display().to_string(), reason));
        out.unreadable.push(Unreadable {
            path,
            text: String::new(),
        });
    }
    let blocked = &out.blocked;
    out.tasks.retain(|id, _| !blocked.contains_key(id));

    let dir = tasks::conflicts_dir(cfg)?;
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

/// The file that holds task `id`, found as a pass finds it: by frontmatter id, whatever the file
/// is called. A file named for it that cannot be read is its file too.
pub(super) fn task_file(cfg: &Config, id: &str) -> Result<Option<PathBuf>> {
    let mut scan = scan(cfg)?;
    if let Some(file) = scan.tasks.remove(id) {
        return Ok(Some(file.path));
    }
    let Some(reason) = scan.blocked.get(id) else {
        return Ok(None);
    };
    let named = scan
        .unreadable
        .into_iter()
        .find(|file| file.path.file_stem().and_then(|s| s.to_str()) == Some(id));
    match named {
        Some(file) => Ok(Some(file.path)),
        None => Err(ShardsError::Validation(format!("{id}: {reason}"))),
    }
}

/// Task files the vault walk passes over, which still must not be taken for deleted tasks.
fn unwalked(cfg: &Config, walked: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for sub in tasks::TASK_SUBDIRS {
        let entries = match std::fs::read_dir(tasks::folder(cfg, sub)?) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if !hidden
                && path.extension().is_some_and(|e| e == "md")
                && !entry.file_type()?.is_dir()
                && !walked.contains(&path)
            {
                out.push(path);
            }
        }
    }
    Ok(out)
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// The ids an unreadable file still names.
fn named_ids(file: &Unreadable) -> impl Iterator<Item = &str> {
    let stem = file.path.file_stem().and_then(|s| s.to_str());
    file.text
        .lines()
        .filter_map(|line| line.strip_prefix("id:"))
        .map(|v| v.trim().trim_matches(['"', '\'']))
        .chain(stem)
        .filter(|id| is_task_key(id))
}

/// Whether a file that is not in the scan may still be this task's. `name` is the file name its
/// base remembers.
fn may_exist(cfg: &Config, scan: &Scan, id: &str, name: Option<&str>) -> Result<bool> {
    let root = tasks::root(cfg)?;
    let on_disk = tasks::TASK_SUBDIRS
        .iter()
        .any(|sub| std::fs::symlink_metadata(root.join(sub).join(format!("{id}.md"))).is_ok());
    Ok(on_disk
        || scan.unreadable.iter().any(|file| {
            (name.is_some() && file_name(&file.path).as_deref() == name)
                || named_ids(file).any(|named| named == id)
        }))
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
                let name = bases.get(key).and_then(|base| base.file.as_deref());
                if may_exist(cfg, &scan, &id, name)? {
                    let reason = "its file is there but cannot be read as this task";
                    scan.blocked.insert(id, reason.to_string());
                } else {
                    missing_tasks.push(id);
                }
            }
            // A copy that is there but unreadable is not deleted.
            Some(Key::Conflict(name))
                if !scan.conflicts.contains_key(key)
                    && std::fs::symlink_metadata(tasks::conflicts_dir(cfg)?.join(&name))
                        .is_err() =>
            {
                missing_copies.push(key.clone());
            }
            _ => {}
        }
    }

    // An unmounted or half-synced vault must not delete everything.
    let folder_gone = task_bases > 0 && !tasks::folders_present(cfg);
    let many = super::too_many_missing(missing_tasks.len(), task_bases);
    // A file that names no task could be any of the missing ones.
    let remembered: BTreeSet<&str> = bases.values().filter_map(|b| b.file.as_deref()).collect();
    let unknown: Vec<String> = scan
        .unreadable
        .iter()
        .filter(|file| {
            named_ids(file).next().is_none()
                && file_name(&file.path).is_none_or(|name| !remembered.contains(name.as_str()))
        })
        .map(|file| file.path.display().to_string())
        .collect();
    let missing = !missing_tasks.is_empty() || !missing_copies.is_empty();
    let unsure = missing && !unknown.is_empty();
    if unsure && !options.allow_deletes {
        let reason = "cannot tell which task this is, so no delete is sent until it is fixed or \
                      removed (or with --allow-deletes)";
        scan.skipped
            .extend(unknown.into_iter().map(|path| skipped(path, reason)));
    }
    let mut held = Vec::new();
    let mut send = Vec::new();
    for (keys, hold) in [
        (missing_tasks, folder_gone || many || unsure),
        (missing_copies, folder_gone || unsure),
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
fn task_unsynced(cfg: &Config) -> Result<usize> {
    let local = local(cfg, Options::default())?;
    Ok(local.changes.len() + local.held.len() + local.scan.blocked.len())
}

pub fn unsynced(cfg: &Config) -> Result<usize> {
    let task_count = task_unsynced(cfg)?;
    let memory_count = if cfg.sync.memories {
        super::memory_pass::unsynced(cfg)?
    } else {
        0
    };
    Ok(task_count + memory_count)
}

pub(super) fn wait_for_pass(vault: &Path) -> Result<LockGuard> {
    let waiting_since = Instant::now();
    loop {
        if let Some(guard) = state::pass_lock(vault)? {
            return Ok(guard);
        }
        if waiting_since.elapsed() >= PASS_WAIT {
            return Err(ShardsError::Lock(
                "sync: busy, another pass is running; nothing was changed".to_string(),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Exchange changes and records with the hub until neither side has more.
pub fn run(cfg: &Config, client: &Client, options: Options) -> Result<Report> {
    let hub = cfg.sync.hub.clone().ok_or_else(not_linked)?;
    let vault = cfg.vault();
    tasks::root(cfg)?;
    let guard = wait_for_pass(vault)?;
    let mut report = Report::default();
    let mut result = exchange(cfg, client, options, &hub, guard.path(), &mut report);
    // Another hub, or one that lost data: forget what the old one held and upload, once.
    if result
        .as_ref()
        .is_err_and(|error| error.kind() == KIND_RESET)
    {
        state::reset(vault)?;
        crate::todoist::status::clear_mirrored(vault)?;
        report = Report::default();
        result = exchange(cfg, client, options, &hub, guard.path(), &mut report);
    }
    let task_count = task_unsynced(cfg).ok();
    let mut memory_count = 0;
    if result.is_ok() && client.memories_enabled() {
        match super::memory_pass::exchange_locked(cfg, client, options, guard.path()) {
            Ok(memory) => {
                memory_count = memory.unsynced;
                report.sent += memory.sent;
                report.merged += memory.merged;
                report.conflicts += memory.conflicts;
                report.written += memory.written;
                report.removed += memory.removed;
                report.skipped.extend(memory.skipped);
                report.refused.extend(memory.refused);
                report.invalid += memory.invalid;
                report.held_deletes.extend(memory.held_deletes);
            }
            Err(error) => result = Err(error),
        }
    }

    // The status is advisory: a pass never fails because it could not be written.
    let mut status = state::status(vault);
    match &result {
        Ok(()) => {
            status.last_success = Some(iso_seconds_z(&now_utc()));
            status.last_error = None;
        }
        Err(error) => status.last_error = Some(error.to_string()),
    }
    report.unsynced = task_count.map_or(status.unsynced, |count| count + memory_count);
    status.unsynced = report.unsynced;
    status.skipped = report.skipped.clone();
    status.refused = report.refused.clone();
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

/// A random id for one request. The standard library seeds each hasher state from the system.
pub(super) fn request_id() -> String {
    let random = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    format!("{:016x}{:016x}", random(), random())
}

/// Remember which hub answered before anything is recorded from its reply.
fn met(vault: &Path, cursor: &mut Cursor, epoch: &str) -> Result<()> {
    if cursor.epoch.as_deref() != Some(epoch) {
        cursor.epoch = Some(epoch.to_string());
        state::save_cursor(vault, cursor)?;
    }
    Ok(())
}

/// Send a saved request. A refusal forgets it: the hub stored nothing, and repeating it would fail
/// every later pass, and with it the delete that makes room on a full hub.
fn ask(vault: &Path, client: &Client, request: &SyncRequest) -> Result<SyncReply> {
    client.sync(request).or_else(|error| {
        if error.kind() == KIND_REFUSED {
            state::remove_request(vault)?;
        }
        Err(error)
    })
}

/// Ask again for the reply to a request that may have arrived, and record its verdicts. Its
/// records and the cursor are left to the pass that follows.
fn replay(cfg: &Config, client: &Client, cursor: &mut Cursor, report: &mut Report) -> Result<()> {
    let vault = cfg.vault();
    let Some(saved) = state::request(vault)? else {
        return Ok(());
    };
    let reply = match ask(vault, client, &saved) {
        // Nothing was stored, so the pass finds these changes again and splits them up.
        Err(error) if error.kind() == KIND_REFUSED => return Ok(()),
        reply => reply?,
    };
    met(vault, cursor, &reply.epoch)?;
    let scan = scan(cfg)?;
    let mut pass = Pass::new(cfg, scan, state::bases(vault)?, report);
    // The pass that follows sends a refused change again, and reports it.
    let results = reply
        .results
        .into_iter()
        .filter(|o| !matches!(o.verdict, Verdict::Invalid { .. }))
        .collect();
    pass.settle(saved.changes, results, reply.rev)?;
    state::remove_request(vault)
}

fn exchange(
    cfg: &Config,
    client: &Client,
    options: Options,
    hub: &str,
    lock_file: &Path,
    report: &mut Report,
) -> Result<()> {
    let vault = cfg.vault();
    let mut cursor = state::cursor(vault)?;
    if cursor.hub != hub {
        // Bases describe what one hub holds. Against another they would hide local tasks.
        state::reset(vault)?;
        cursor = Cursor {
            hub: hub.to_string(),
            ..Cursor::default()
        };
        state::save_cursor(vault, &cursor)?;
    }
    replay(cfg, client, &mut cursor, report)?;

    let mut local = local(cfg, options)?;
    // A task renamed by hand since its base was written.
    for (key, file) in &local.scan.tasks {
        if let Some(base) = local.bases.get_mut(key) {
            let name = file_name(&file.path);
            if base.file != name {
                base.file = name;
                state::save_base(vault, key, base)?;
            }
        }
    }
    report.skipped.append(&mut local.scan.skipped);
    report.held_deletes = local.held;
    let mut pass = Pass::new(cfg, local.scan, local.bases, report);
    pass.send_all(local.changes);
    pass.folder_gone = local.folder_gone;

    let mut since = cursor.rev;
    let mut first = true;
    let mut more = false;
    // Records arrive whatever the hub refuses: a refusal is followed by a request with no changes.
    let mut listen = false;
    loop {
        let changes = if std::mem::take(&mut listen) {
            Vec::new()
        } else {
            let batch = pass.next_batch()?;
            if batch.is_empty() && !first && !more {
                return Ok(());
            }
            batch
        };
        first = false;
        lock::touch(lock_file);
        let request = SyncRequest {
            since,
            epoch: cursor.epoch.clone(),
            request: (!changes.is_empty()).then(request_id),
            changes,
        };
        if request.request.is_some() {
            state::save_request(vault, &request)?;
        }
        let reply = match ask(vault, client, &request) {
            Err(error) if error.kind() == KIND_REFUSED && !request.changes.is_empty() => {
                // Not after every change of a split batch, which would double the requests.
                let split = request.changes.len() > 1;
                pass.refused(request.changes, &error);
                listen = split || pass.queue.is_empty();
                continue;
            }
            reply => reply?,
        };
        met(vault, &mut cursor, &reply.epoch)?;
        pass.settle(request.changes, reply.results, reply.rev)?;
        state::remove_request(vault)?;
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
    /// The order the unsent changes go in.
    queue: VecDeque<String>,
    /// How many of the next changes are sent one at a time, after a refusal.
    alone: usize,
    blocked: BTreeMap<String, String>,
    /// Tasks that had no base: the hub has never agreed on what their references mean.
    fresh: BTreeSet<String>,
    /// Records not written, with their revision.
    held: BTreeMap<String, u64>,
    folder_gone: bool,
    report: &'a mut Report,
}

impl<'a> Pass<'a> {
    fn new(
        cfg: &'a Config,
        scan: Scan,
        bases: BTreeMap<String, Base>,
        report: &'a mut Report,
    ) -> Pass<'a> {
        let fresh = scan.tasks.keys().filter(|id| !bases.contains_key(*id));
        let mut pass = Pass {
            cfg,
            snapshot: BTreeMap::new(),
            paths: BTreeMap::new(),
            fresh: fresh.cloned().collect(),
            bases,
            unsent: BTreeMap::new(),
            queue: VecDeque::new(),
            alone: 0,
            blocked: scan.blocked,
            held: BTreeMap::new(),
            folder_gone: false,
            report,
        };
        for (key, file) in scan.tasks.into_iter().chain(scan.conflicts) {
            pass.snapshot.insert(key.clone(), file.text);
            pass.paths.insert(key, file.path);
        }
        pass
    }

    /// Record the hub's verdict on each change it was sent.
    fn settle(&mut self, changes: Vec<Change>, results: Vec<Outcome>, rev: u64) -> Result<()> {
        let mut sent: BTreeMap<String, Change> =
            changes.into_iter().map(|c| (c.key.clone(), c)).collect();
        self.report.sent += sent.len();
        for outcome in results {
            if let Some(change) = sent.remove(&outcome.key) {
                self.outcome(outcome, change, rev)?;
            }
        }
        Ok(())
    }

    /// Deletes go first: they are what makes room on a full hub.
    fn send_all(&mut self, changes: BTreeMap<String, Change>) {
        let (deletes, edits): (Vec<_>, Vec<_>) = changes
            .iter()
            .partition(|(_, change)| change.text.is_none());
        let order = deletes.into_iter().chain(edits);
        self.queue = order.map(|(key, _)| key.clone()).collect();
        self.unsent = changes;
    }

    /// The hub stored nothing of a request. One of many is at fault, or the hub is full: send
    /// each alone, so it holds up no other. One refused alone stays here.
    fn refused(&mut self, changes: Vec<Change>, error: &ShardsError) {
        if let [change] = changes.as_slice() {
            let reason = error.to_string();
            let reason = reason.strip_prefix("sync: ").unwrap_or(&reason);
            self.report.refused.push(skipped(&change.key, reason));
            self.blocked.insert(change.key.clone(), reason.to_string());
            return;
        }
        self.alone += changes.len();
        for change in changes.into_iter().rev() {
            self.queue.push_front(change.key.clone());
            self.unsent.insert(change.key.clone(), change);
        }
    }

    fn next_batch(&mut self) -> Result<Vec<Change>> {
        let mut batch = Vec::new();
        let mut bytes = 0usize;
        let limit = if self.alone > 0 {
            self.alone -= 1;
            1
        } else {
            MAX_CHANGES
        };
        while batch.len() < limit {
            let Some(key) = self.queue.pop_front() else {
                break;
            };
            let Some(change) = self.unsent.remove(&key) else {
                continue;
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
                self.queue.push_front(key.clone());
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
        let file = self.paths.get(key).and_then(|path| file_name(path));
        let base = Base { rev, text, file };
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
                self.report.invalid += 1;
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
    /// the local file over, so the next records give both and no copy. The hub is not trusted
    /// with it: no file that is not this task's is ever replaced or removed.
    fn rekey(&mut self, old: &str, new: &str, sent: Option<String>) -> Result<()> {
        if !is_task_key(old) || !is_task_key(new) || new == old {
            let reason = "the hub renamed it to an unusable id";
            self.report.skipped.push(skipped(old, reason));
            self.blocked.insert(old.to_string(), reason.to_string());
            return Ok(());
        }
        let root = tasks::root(self.cfg)?.to_path_buf();
        let create = hold(&create_lock(&root))?;
        let old_lock = tasks::lock_entity(self.cfg, old)?;
        let new_lock = tasks::lock_entity(self.cfg, new)?;
        let Some(path) = self.paths.get(old).cloned() else {
            return self.forget(old);
        };
        let Some(now) = current(&path)? else {
            return self.forget(old);
        };
        let sent = sent.unwrap_or_else(|| now.clone());
        let mut there: Vec<PathBuf> = tasks::TASK_SUBDIRS
            .iter()
            .map(|sub| root.join(sub).join(format!("{new}.md")))
            .filter(|path| std::fs::symlink_metadata(path).is_ok())
            .collect();
        if let Some(path) = self.paths.get(new).filter(|path| !there.contains(path)) {
            there.push(path.clone());
        }
        if there.is_empty() {
            let moved = replace_id(&now, old, new);
            let ancestor = replace_id(&sent, old, new);
            let done = validate(new, &moved).unwrap_or(false);
            let dest = root.join(folder_name(done)).join(format!("{new}.md"));
            let dest = safe_resolve(&self.cfg.spaces, &dest)?;
            atomic_write(&dest, &moved)?;
            self.paths.insert(new.to_string(), dest);
            self.agreed(new, ancestor.clone(), 0)?;
            // An edit made since the scan stays: it differs from this, so it is sent next.
            let seen = if now == sent { moved } else { ancestor };
            self.snapshot.insert(new.to_string(), seen);
        } else {
            // Only what an interrupted move left behind may be finished.
            let expected = replace_id(&sent, old, new);
            let ours = now == sent
                && there.len() == 1
                && current(&there[0])?.is_some_and(|text| record::same(&text, &expected));
            if !ours {
                let reason = format!(
                    "the hub moved it to {new}, which is another file here; merge them by hand"
                );
                self.report.skipped.push(skipped(old, &reason));
                self.blocked.insert(old.to_string(), reason);
                return Ok(());
            }
        }
        match self.bases.get(old) {
            // The base is the hub's task, which this file had replaced.
            Some(base) if created(&base.text) != created(&sent) => {
                atomic_write(&path, &base.text)?;
                self.snapshot.insert(old.to_string(), base.text.clone());
            }
            _ => {
                self.cfg.trash_file(&path)?;
                self.forget(old)?;
                self.snapshot.remove(old);
                self.paths.remove(old);
            }
        }
        self.report.renamed.push(Renamed {
            from: old.to_string(),
            to: new.to_string(),
        });
        drop((create, old_lock, new_lock));
        if self.fresh.remove(old) {
            self.fresh.insert(new.to_string());
        }
        self.refer(old, new)
    }

    /// A task the hub has never agreed on meant the local task by `old`, so it follows it.
    fn refer(&mut self, old: &str, new: &str) -> Result<()> {
        for key in &self.fresh {
            let Some(path) = self.paths.get(key) else {
                continue;
            };
            let _guard = tasks::lock_entity(self.cfg, key)?;
            let Some(now) = current(path)? else {
                continue;
            };
            let moved = replace_id(&now, old, new);
            if moved == now {
                continue;
            }
            atomic_write(path, &moved)?;
            // Not sent yet: send it right. One already sent differs from its base and follows.
            if let Some(change) = self.unsent.get_mut(key) {
                if change.text.as_ref() == Some(&now) {
                    change.text = Some(moved.clone());
                    self.snapshot.insert(key.clone(), moved);
                }
            }
        }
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
            Some(Key::Memory(_) | Key::MemoryConflict(_)) => {
                self.report
                    .skipped
                    .push(skipped(&record.key, "the hub sent a non-task stream key"));
                Applied::Done
            }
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
        let folder = root.join(folder_name(done));
        let mut dest = safe_resolve(&self.cfg.spaces, &folder.join(name))?;
        let taken = |dest: &Path| {
            path.as_deref().is_some_and(|at| at != dest) && std::fs::symlink_metadata(dest).is_ok()
        };
        if taken(&dest) {
            dest = safe_resolve(&self.cfg.spaces, &folder.join(format!("{id}.md")))?;
            if taken(&dest) {
                let reason = "cannot move it: another file has its name";
                return Ok(Applied::Held(Some(reason.to_string())));
            }
        }
        // Write where the file is, then move it: at no instant are there two files.
        let at = path.unwrap_or_else(|| dest.clone());
        if !holds {
            if !replace_unchanged(&at, text, now.as_deref())? {
                return Ok(raced());
            }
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
        let path = tasks::conflicts_dir(self.cfg)?.join(name);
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
