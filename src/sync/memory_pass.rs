//! Local side of the opted-in, independent whole-Markdown memory replica.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rustix::fs::{open, Mode, OFlags};
use walkdir::WalkDir;

use super::client::{Client, SyncReply, SyncRequest, KIND_HUB, KIND_REFUSED, KIND_RESET};
use super::memory;
use super::pass::{self, Options, Report, MAX_BATCH_BYTES, MAX_CHANGES};
use super::record::{self, Key};
use super::state::{self, Base, Cursor, MemoryState, Skipped};
use super::{Change, Record, Verdict};
use crate::config::Config;
use crate::error::{Result, ShardsError};
use crate::ids::sha256_hex;
use crate::model::common::{meta_str, meta_time};
use crate::spaces::Space;
use crate::storage::atomic::{create_new, replace_unchanged};
use crate::storage::lock::{entity_lock, touch};
use crate::storage::walk::MAX_FILE_BYTES;
use crate::storage::{create_lock, hold, realpath};
use crate::timefmt::{iso_z, now_utc};

pub struct LocalFile {
    pub path: PathBuf,
    pub text: String,
    edited: String,
}

#[derive(Default)]
pub struct Scan {
    pub files: BTreeMap<String, LocalFile>,
    pub blocked: BTreeSet<String>,
    /// An unreadable file which might be a tracked memory with a new filename.
    pub unknown: BTreeSet<PathBuf>,
    pub root_present: bool,
    /// Files excluded from replication and from a hub's working vault.
    pub withheld: BTreeSet<PathBuf>,
    conflicts_present: bool,
    skipped: Vec<Skipped>,
}

fn skipped(what: impl Into<String>, reason: impl Into<String>) -> Skipped {
    Skipped {
        what: what.into(),
        reason: reason.into(),
    }
}

fn memory_id(id: &str) -> bool {
    matches!(Key::parse(id), Some(Key::Memory(_)))
}

/// Conflict copies keep the original ID in both their filename and their exact Markdown.
pub fn validate_copy(name: &str, text: &str) -> Result<()> {
    let (id, _) = name.split_once('.').unwrap_or_default();
    memory::validate(id, text)?;
    let hash: String = sha256_hex(text.as_bytes()).chars().take(12).collect();
    if name != format!("{id}.{hash}.md") {
        return Err(ShardsError::validation(
            "sync: the memory conflict name does not match its contents",
        ));
    }
    Ok(())
}

fn safe_path(path: &Path) -> Result<()> {
    if realpath(path) != path {
        return Err(ShardsError::validation(
            "sync: a memory path crosses a symlink",
        ));
    }
    state::no_symlink(path)
}

fn plain_dir(path: &Path) -> Result<bool> {
    safe_path(path)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(ShardsError::validation("sync: expected a memory directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn current(path: &Path) -> Result<Option<String>> {
    safe_path(path)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE_BYTES => {}
        Ok(_) => return Err(ShardsError::validation("sync: unreadable memory file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = fs::File::from(open(path, flags, Mode::empty()).map_err(io::Error::from)?);
    if !file.metadata()?.is_file() {
        return Err(ShardsError::validation("sync: unreadable memory file"));
    }
    let mut text = String::new();
    file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(ShardsError::validation(
            "sync: memory file exceeds the size limit",
        ));
    }
    Ok(Some(text))
}

impl Scan {
    fn reject(&mut self, path: &Path, keys: &[&str], reason: &str) {
        self.withheld.insert(path.to_path_buf());
        // Paths of general Markdown can include private titles.
        self.skipped
            .push(skipped(keys.first().copied().unwrap_or("memories"), reason));
        if keys.is_empty() {
            self.unknown.insert(path.to_path_buf());
        }
        for key in keys {
            self.blocked.insert((*key).to_string());
            if let Some(file) = self.files.remove(*key) {
                self.withheld.insert(file.path);
            }
        }
    }

    fn keep(&mut self, key: &str, path: &Path, text: String, updated: Option<DateTime<Utc>>) {
        if self.blocked.contains(key) {
            self.withheld.insert(path.to_path_buf());
            return;
        }
        if self.files.contains_key(key) {
            self.reject(path, &[key], "multiple files carry this memory id");
            return;
        }
        let modified = fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .map(DateTime::<Utc>::from);
        self.files.insert(
            key.to_string(),
            LocalFile {
                path: path.to_path_buf(),
                text,
                edited: iso_z(&updated.max(modified).unwrap_or_else(now_utc)),
            },
        );
    }

    fn read_memory(&mut self, path: &Path) {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|id| memory_id(id));
        let Ok(Some(text)) = current(path) else {
            // Even a canonical filename does not prove which ID unreadable contents carry.
            self.unknown.insert(path.to_path_buf());
            self.reject(
                path,
                &stem.into_iter().collect::<Vec<_>>(),
                "cannot read memory file",
            );
            return;
        };
        let doc = record::parse(&text);
        let id = doc
            .as_ref()
            .and_then(|doc| meta_str(&doc.meta, "id"))
            .filter(|id| memory_id(id));
        let Some(id) = id else {
            // A well-formed file of another type may belong to a tool that shares the folder.
            let foreign = doc
                .as_ref()
                .and_then(|doc| meta_str(&doc.meta, "type"))
                .is_some_and(|kind| kind != "memory");
            if stem.is_some() || !foreign {
                self.reject(
                    path,
                    &stem.into_iter().collect::<Vec<_>>(),
                    "memory has no valid id",
                );
            }
            return;
        };
        if memory::validate(id, &text).is_err() || stem.is_some_and(|stem| stem != id) {
            let keys: Vec<_> = std::iter::once(id).chain(stem).collect();
            self.reject(
                path,
                &keys,
                "memory has invalid frontmatter or conflicting ids",
            );
            return;
        }
        let updated = doc.as_ref().and_then(|doc| meta_time(&doc.meta, "updated"));
        self.keep(id, path, text, updated);
    }

    fn read_copy(&mut self, path: &Path) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let key = format!("memory-conflict/{name}");
        if !matches!(Key::parse(&key), Some(Key::MemoryConflict(_))) {
            return;
        }
        match current(path) {
            Ok(Some(text)) if validate_copy(name, &text).is_ok() => {
                self.keep(&key, path, text, None)
            }
            _ => self.reject(path, &[&key], "cannot read a valid memory conflict copy"),
        }
    }
}

/// Keep traversal errors visible: an interrupted scan cannot prove a deletion.
pub(crate) fn scan(cfg: &Config) -> Result<Scan> {
    let root = cfg.root(Space::Memories)?;
    // A user can configure roots which overlap. No other space is part of the memory replica.
    let excluded: Vec<_> = other_roots(cfg, root).map(Path::to_path_buf).collect();
    scan_root(root, &excluded)
}

fn other_roots<'a>(cfg: &'a Config, root: &'a Path) -> impl Iterator<Item = &'a Path> {
    Space::ALL
        .into_iter()
        .filter(|space| *space != Space::Memories)
        .filter_map(|space| cfg.root(space).ok())
        .filter(move |path| path.starts_with(root))
}

/// Enumerate validated identities, including renamed records and the separate conflict directory.
pub fn scan_root(root: &Path, excluded: &[PathBuf]) -> Result<Scan> {
    let mut out = Scan {
        root_present: plain_dir(root)?,
        ..Scan::default()
    };
    if !out.root_present {
        return Ok(out);
    }
    let walk = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || (!entry.file_name().to_string_lossy().starts_with('.')
                    && !excluded.iter().any(|path| path == entry.path()))
        });
    for entry in walk {
        let entry = entry
            .map_err(|_| ShardsError::validation("sync: memory scan could not be completed"))?;
        if entry.file_type().is_symlink() {
            out.unknown.insert(entry.path().to_path_buf());
        }
        if !entry.file_type().is_dir() && entry.path().extension().is_some_and(|ext| ext == "md") {
            out.read_memory(entry.path());
        }
    }
    let conflicts = root.join(".conflicts");
    out.conflicts_present = !excluded.contains(&conflicts) && plain_dir(&conflicts)?;
    if out.conflicts_present {
        for entry in fs::read_dir(conflicts)? {
            out.read_copy(&entry?.path());
        }
    }
    Ok(out)
}

fn relative_name(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root).ok()?.to_str().map(str::to_string)
}

fn occupied(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn destination(root: &Path, key: &str) -> Option<PathBuf> {
    match Key::parse(key)? {
        Key::Memory(id) => Some(root.join(format!("{id}.md"))),
        Key::MemoryConflict(name) => Some(root.join(".conflicts").join(name)),
        _ => None,
    }
}

/// A remembered path still occupied by some other identity is ambiguous, not a deletion.
fn remembered_path(root: &Path, base: &Base) -> Option<PathBuf> {
    let name = Path::new(base.file.as_deref()?);
    name.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then(|| root.join(name))
}

fn changes(
    root: &Path,
    scan: &Scan,
    bases: &BTreeMap<String, Base>,
    options: Options,
) -> Result<(VecDeque<Change>, Vec<String>)> {
    let mut edits = VecDeque::new();
    for (key, file) in &scan.files {
        let base = bases.get(key);
        if base.is_some_and(|base| base.text == file.text) {
            continue;
        }
        edits.push_back(Change {
            key: key.clone(),
            base: base.map(|base| base.text.clone()),
            text: Some(file.text.clone()),
            edited: file.edited.clone(),
            deleted: None,
        });
    }
    let mut missing = Vec::new();
    let mut held = Vec::new();
    let base_count = bases.keys().filter(|key| memory_id(key)).count();
    for (key, base) in bases {
        if scan.files.contains_key(key) || scan.blocked.contains(key) {
            continue;
        }
        let Some(dest) = destination(root, key) else {
            continue;
        };
        let remembered = match remembered_path(root, base) {
            Some(path) => occupied(&path)?,
            None => false,
        };
        if !scan.root_present
            || remembered
            || occupied(&dest)?
            || (memory_id(key) && !scan.unknown.is_empty())
            || (!memory_id(key) && !scan.conflicts_present)
        {
            held.push(key.clone());
        } else {
            missing.push((key, base));
        }
    }
    let missing_count = missing.iter().filter(|(key, _)| memory_id(key)).count();
    let many = super::too_many_missing(missing_count, base_count) && !options.allow_deletes;
    let mut out = VecDeque::new();
    let now = iso_z(&now_utc());
    for (key, base) in missing {
        if many && memory_id(key) {
            held.push(key.clone());
            continue;
        }
        out.push_back(Change {
            key: key.clone(),
            base: Some(base.text.clone()),
            text: None,
            edited: now.clone(),
            deleted: None,
        });
    }
    out.append(&mut edits);
    Ok((out, held))
}

fn next_batch(
    queue: &mut VecDeque<Change>,
    limit: usize,
    blocked: &mut BTreeSet<String>,
    report: &mut Report,
) -> Result<Vec<Change>> {
    let mut batch = Vec::new();
    let mut bytes = 0;
    while let Some(change) = queue.front().filter(|_| batch.len() < limit) {
        let size = serde_json::to_vec(change)
            .map_err(|_| ShardsError::validation("sync: cannot encode memory change"))?
            .len();
        if size > MAX_BATCH_BYTES {
            let key = change.key.clone();
            report
                .skipped
                .push(skipped(&key, "memory change is too large to sync"));
            blocked.insert(key);
            queue.pop_front();
            continue;
        }
        if bytes + size > MAX_BATCH_BYTES {
            break;
        }
        bytes += size;
        batch.extend(queue.pop_front());
    }
    Ok(batch)
}

struct Replica<'a> {
    cfg: &'a Config,
    root: &'a Path,
    state: &'a MemoryState,
    scan: Scan,
    bases: BTreeMap<String, Base>,
    report: Report,
}

impl Replica<'_> {
    fn agreed(&mut self, key: &str, text: String, rev: u64) -> Result<()> {
        let file = self
            .scan
            .files
            .get(key)
            .and_then(|file| relative_name(self.root, &file.path))
            .or_else(|| self.bases.get(key).and_then(|base| base.file.clone()));
        let base = Base { rev, text, file };
        self.state.save_base(key, &base)?;
        self.bases.insert(key.to_string(), base);
        Ok(())
    }

    fn forget(&mut self, key: &str) -> Result<()> {
        self.state.remove_base(key)?;
        self.bases.remove(key);
        Ok(())
    }

    /// Recover a local write that may have landed before its base. The cursor
    /// stays put so the next pull still visits this revision and any newer ones.
    fn recover_apply(&mut self, cursor: &Cursor) -> Result<()> {
        let Some(record) = self.state.applying()? else {
            return Ok(());
        };
        let key = &record.key;
        if record.rev > cursor.rev && !self.scan.blocked.contains(key) {
            match (record.text, self.scan.files.get(key)) {
                (Some(text), Some(file)) if text == file.text => {
                    self.agreed(key, text, record.rev)?;
                }
                (None, None) if self.scan.root_present && self.scan.unknown.is_empty() => {
                    if let Some(base) = self.bases.get(key) {
                        if let Some(path) =
                            remembered_path(self.root, base).or_else(|| destination(self.root, key))
                        {
                            if !occupied(&path)? {
                                self.forget(key)?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.state.remove_applying()
    }

    fn settle(&mut self, sent: &[Change], reply: &SyncReply) -> Result<()> {
        let results: BTreeMap<_, _> = reply
            .results
            .iter()
            .map(|outcome| (outcome.key.as_str(), &outcome.verdict))
            .collect();
        if results.len() != reply.results.len()
            || results.len() != sent.len()
            || sent
                .iter()
                .any(|change| !results.contains_key(change.key.as_str()))
        {
            return Err(ShardsError::kinded(
                KIND_HUB,
                "sync: incomplete memory sync verdict",
            ));
        }
        self.report.sent += sent.len();
        for change in sent {
            let key = change.key.as_str();
            match results.get(key) {
                Some(Verdict::Invalid { .. }) => {
                    // Hub diagnostics may carry private frontmatter.
                    self.report.invalid += 1;
                    self.report
                        .skipped
                        .push(skipped(key, "the hub refused this memory change"));
                    self.scan.blocked.insert(key.to_string());
                    continue;
                }
                Some(Verdict::Merged) => self.report.merged += 1,
                Some(Verdict::Conflict) => self.report.conflicts += 1,
                Some(Verdict::Accepted) => {}
                _ => {
                    return Err(ShardsError::kinded(
                        KIND_HUB,
                        "sync: incompatible memory sync verdict",
                    ))
                }
            }
            if let Some(text) = &change.text {
                // Use what the hub considered. A newer local edit still differs from this base.
                self.agreed(key, text.clone(), reply.rev)?;
            } else if matches!(results.get(key), Some(Verdict::Accepted)) {
                self.forget(key)?;
            }
        }
        Ok(())
    }

    /// Returns false when the cursor must stop before this revision.
    fn apply(&mut self, record: &Record) -> Result<bool> {
        let key = &record.key;
        let kind = Key::parse(key);
        let valid = match (&kind, record.text.as_deref()) {
            (Some(Key::Memory(id)), Some(text)) => memory::validate(id, text),
            (Some(Key::MemoryConflict(name)), Some(text)) => validate_copy(name, text),
            (Some(Key::Memory(_) | Key::MemoryConflict(_)), None) => Ok(()),
            _ => {
                return Err(ShardsError::kinded(
                    KIND_HUB,
                    "sync: unexpected record in the memory stream",
                ))
            }
        };
        if record
            .text
            .as_ref()
            .is_some_and(|text| text.len() as u64 > MAX_FILE_BYTES)
            || valid.is_err()
        {
            self.report.skipped.push(skipped(
                key,
                "the hub sent an invalid or oversized memory record",
            ));
            return Ok(false);
        }
        if self.scan.blocked.contains(key) {
            return Ok(false);
        }

        let seen = self.scan.files.get(key);
        let Some(default) = destination(self.root, key) else {
            return Ok(false);
        };
        let path = seen.map_or(default, |file| file.path.clone());
        if other_roots(self.cfg, self.root).any(|root| path.starts_with(root)) {
            self.report
                .skipped
                .push(skipped(key, "the memory path belongs to another space"));
            return Ok(false);
        }
        if self.scan.root_present && !plain_dir(self.root)? {
            return Ok(false);
        }
        // The local editor shares these locks for canonical memory mutations.
        let _lock = if let Some(Key::Memory(id)) = &kind {
            if record.text.is_none() && seen.is_none() && !occupied(&path)? {
                self.forget(key)?;
                return Ok(true);
            }
            safe_path(&self.root.join(".locks"))?;
            let create = seen
                .is_none()
                .then(|| hold(&create_lock(self.root)))
                .transpose()?;
            let lock = hold(&entity_lock(self.root, id)?)?;
            Some((create, lock))
        } else {
            None
        };
        let now = match current(&path) {
            Ok(now) => now,
            Err(_) => {
                self.report
                    .skipped
                    .push(skipped(key, "cannot safely read the local memory path"));
                return Ok(false);
            }
        };
        let expected = seen.map(|file| file.text.as_str());
        if now.as_deref() != expected && now != record.text {
            self.report
                .skipped
                .push(skipped(key, "memory changed while syncing"));
            return Ok(false);
        }
        let changing = now != record.text;
        if changing {
            self.state.save_applying(record)?;
        }
        if let Some(text) = &record.text {
            if changing {
                let written = if now.is_some() {
                    replace_unchanged(&path, text, expected)?
                } else {
                    if matches!(kind, Some(Key::MemoryConflict(_))) {
                        let conflicts = self.root.join(".conflicts");
                        safe_path(&conflicts)?;
                        fs::DirBuilder::new()
                            .mode(0o700)
                            .recursive(true)
                            .create(&conflicts)?;
                    }
                    create_new(&path, text)?
                };
                if !written {
                    self.state.remove_applying()?;
                    return Ok(false);
                }
                self.report.written += 1;
            }
            self.scan.files.insert(
                key.clone(),
                LocalFile {
                    path,
                    text: text.clone(),
                    edited: iso_z(&now_utc()),
                },
            );
            self.agreed(key, text.clone(), record.rev)?;
        } else {
            if let Some(now) = &now {
                if current(&path)?.as_ref() != Some(now) {
                    self.state.remove_applying()?;
                    return Ok(false);
                }
                self.cfg.trash_file(&path)?;
                self.report.removed += 1;
            }
            self.scan.files.remove(key);
            self.forget(key)?;
        }
        if changing {
            self.state.remove_applying()?;
        }
        Ok(true)
    }
}

fn meet(state: &MemoryState, cursor: &mut Cursor, reply: &SyncReply) -> Result<()> {
    if let Some(epoch) = &cursor.epoch {
        if epoch != &reply.epoch {
            return Err(ShardsError::kinded(KIND_RESET, "sync: memory hub changed"));
        }
    } else {
        cursor.epoch = Some(reply.epoch.clone());
        state.save_cursor(cursor)?;
    }
    Ok(())
}

fn ask(state: &MemoryState, client: &Client, request: &SyncRequest) -> Result<SyncReply> {
    client.sync_memories(request).or_else(|error| {
        if error.kind() == KIND_REFUSED {
            state.remove_request()?;
        }
        Err(error)
    })
}

fn exchange(
    cfg: &Config,
    client: &Client,
    state: &MemoryState,
    options: Options,
    lock_file: &Path,
) -> Result<Report> {
    let hub = cfg.sync.hub.as_deref().ok_or_else(pass::not_linked)?;
    let root = cfg.root(Space::Memories)?;
    let mut cursor = state.cursor()?;
    if cursor.hub != hub {
        state.reset()?;
        cursor = Cursor {
            hub: hub.to_string(),
            ..Cursor::default()
        };
        state.save_cursor(&cursor)?;
    }
    let scan = scan(cfg)?;
    let bases = state.bases()?;
    let saved = state.request()?;
    if !scan.root_present && (!bases.is_empty() || saved.is_some()) {
        return Err(ShardsError::validation(
            "sync: the tracked memories directory is unavailable",
        ));
    }
    let mut replica = Replica {
        cfg,
        root,
        state,
        scan,
        bases,
        report: Report::default(),
    };
    replica.recover_apply(&cursor)?;
    if let Some(saved) = saved {
        touch(lock_file);
        match ask(state, client, &saved) {
            Ok(reply) => {
                meet(state, &mut cursor, &reply)?;
                replica.settle(&saved.changes, &reply)?;
                state.remove_request()?;
            }
            Err(error) if error.kind() == KIND_REFUSED => {}
            Err(error) => return Err(error),
        }
    }
    for (key, file) in &replica.scan.files {
        if let Some(base) = replica.bases.get_mut(key) {
            let name = relative_name(root, &file.path);
            if name != base.file {
                base.file = name;
                state.save_base(key, base)?;
            }
        }
    }
    let (mut queue, held_deletes) = changes(root, &replica.scan, &replica.bases, options)?;
    replica.report.skipped.append(&mut replica.scan.skipped);
    replica.report.held_deletes = held_deletes;
    let mut held: BTreeMap<String, u64> = BTreeMap::new();
    let mut unsent: BTreeSet<_> = queue.iter().map(|change| change.key.clone()).collect();
    let mut since = cursor.rev;
    let mut first = true;
    let mut more = false;
    let mut alone = 0usize;
    let mut listen = false;
    loop {
        let changes = if std::mem::take(&mut listen) {
            Vec::new()
        } else {
            let limit = if alone == 0 {
                MAX_CHANGES
            } else {
                alone -= 1;
                1
            };
            let batch = next_batch(
                &mut queue,
                limit,
                &mut replica.scan.blocked,
                &mut replica.report,
            )?;
            if batch.is_empty() && !first && !more {
                break;
            }
            batch
        };
        first = false;
        touch(lock_file);
        if !changes.is_empty() && !plain_dir(root)? {
            return Err(ShardsError::validation(
                "sync: the memories directory disappeared during sync",
            ));
        }
        let request = SyncRequest {
            since,
            epoch: cursor.epoch.clone(),
            request: (!changes.is_empty()).then(pass::request_id),
            changes,
        };
        if request.request.is_some() {
            state.save_request(&request)?;
        }
        let reply = match ask(state, client, &request) {
            Err(error) if error.kind() == KIND_REFUSED && !request.changes.is_empty() => {
                if request.changes.len() == 1 {
                    let key = &request.changes[0].key;
                    replica
                        .report
                        .refused
                        .push(skipped(key, "the hub could not store this memory change"));
                    replica.scan.blocked.insert(key.clone());
                    unsent.remove(key);
                    listen = queue.is_empty();
                } else {
                    alone = request.changes.len();
                    for change in request.changes.into_iter().rev() {
                        queue.push_front(change);
                    }
                    listen = true;
                }
                continue;
            }
            reply => reply?,
        };
        meet(state, &mut cursor, &reply)?;
        replica.settle(&request.changes, &reply)?;
        state.remove_request()?;
        for change in &request.changes {
            unsent.remove(&change.key);
        }
        for record in &reply.records {
            let held_delete =
                replica.report.held_deletes.contains(&record.key) && record.text.is_some();
            if unsent.contains(&record.key) || held_delete || !replica.apply(record)? {
                held.insert(record.key.clone(), record.rev);
            } else {
                held.remove(&record.key);
            }
        }
        let next = match reply.records.last() {
            Some(last) if reply.more => last.rev,
            _ => reply.rev,
        };
        if reply.more && next <= since {
            return Err(ShardsError::kinded(
                KIND_HUB,
                "sync: memory stream did not advance",
            ));
        }
        since = since.max(next);
        more = reply.more;
        cursor.rev = held
            .values()
            .min()
            .map_or(since, |rev| since.min(rev.saturating_sub(1)));
        state.save_cursor(&cursor)?;
    }
    replica.report.unsynced = unsynced(cfg)?;
    Ok(replica.report)
}

pub(super) fn exchange_locked(
    cfg: &Config,
    client: &Client,
    options: Options,
    lock_file: &Path,
) -> Result<Report> {
    if !cfg.spaces.enabled(Space::Memories) {
        return Ok(Report::default());
    }
    client.check_memory_sync()?;
    let state = MemoryState::open(cfg.vault())?;
    match exchange(cfg, client, &state, options, lock_file) {
        Err(error) if error.kind() == KIND_RESET => {
            state.reset()?;
            exchange(cfg, client, &state, options, lock_file)
        }
        result => result,
    }
}

/// Sync the memory stream on its own. The task pass calls the locked variant.
pub fn run(cfg: &Config, client: &Client, options: Options) -> Result<Report> {
    if !client.memories_enabled() {
        return Ok(Report::default());
    }
    let guard = pass::wait_for_pass(cfg.vault())?;
    exchange_locked(cfg, client, options, guard.path())
}

pub(super) fn unsynced(cfg: &Config) -> Result<usize> {
    if !cfg.spaces.enabled(Space::Memories) {
        return Ok(0);
    }
    let state = MemoryState::open(cfg.vault())?;
    let scan = scan(cfg)?;
    let (changes, held) = changes(
        cfg.root(Space::Memories)?,
        &scan,
        &state.bases()?,
        Options::default(),
    )?;
    Ok(changes.len() + held.len() + scan.blocked.len() + scan.unknown.len())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::config::test_support::config_for;

    fn memory_text(id: &str, body: &str) -> String {
        format!("---\nid: {id}\ntype: memory\ntitle: Optional details\nscope: private\nowner: test-agent\ncreated: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\nextra:\n  a: b\n---\n\n{body}\n")
    }

    fn base_at(text: String, file: &str) -> Base {
        Base {
            rev: 1,
            text,
            file: Some(file.to_string()),
        }
    }

    #[test]
    fn scan_keeps_exact_bytes_and_finds_a_moved_identity() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let text = memory_text("m-1", "    preserved indent\n\nmore  ");
        let moved = nested.join("renamed.md");
        fs::write(&moved, &text).unwrap();
        let scan = scan(&cfg).unwrap();
        let file = scan.files.get("m-1").unwrap();
        assert_eq!(file.path, moved);
        assert_eq!(file.text, text);
        let bases = BTreeMap::from([("m-1".to_string(), base_at(text, "m-1.md"))]);
        let (queued, held) = changes(root, &scan, &bases, Options::default()).unwrap();
        assert!(queued.is_empty());
        assert!(held.is_empty());
    }

    #[test]
    fn duplicates_unreadable_files_and_missing_roots_do_not_send_deletes() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        fs::create_dir_all(root).unwrap();
        let text = memory_text("m-1", "body");
        let bases = BTreeMap::from([("m-1".to_string(), base_at(text.clone(), "m-1.md"))]);
        fs::write(root.join("m-1.md"), &text).unwrap();
        fs::write(root.join("duplicate.md"), &text).unwrap();
        let scanned = scan(&cfg).unwrap();
        assert!(scanned.blocked.contains("m-1"));
        assert!(scanned.files.is_empty());
        assert_eq!(
            scanned.withheld,
            BTreeSet::from([root.join("duplicate.md"), root.join("m-1.md")])
        );
        assert!(changes(root, &scanned, &bases, Options::default())
            .unwrap()
            .0
            .is_empty());

        fs::remove_file(root.join("m-1.md")).unwrap();
        fs::write(root.join("duplicate.md"), [0xff]).unwrap();
        let scanned = scan(&cfg).unwrap();
        let options = Options {
            allow_deletes: true,
        };
        let (queued, held) = changes(root, &scanned, &bases, options).unwrap();
        assert!(queued.is_empty());
        assert_eq!(held, vec!["m-1"]);

        fs::remove_file(root.join("duplicate.md")).unwrap();
        let (queued, held) = changes(root, &scan(&cfg).unwrap(), &bases, options).unwrap();
        assert_eq!(queued.len(), 1);
        assert!(queued[0].text.is_none());
        assert!(held.is_empty());

        fs::remove_dir(root).unwrap();
        let (queued, held) = changes(root, &scan(&cfg).unwrap(), &bases, options).unwrap();
        assert!(queued.is_empty());
        assert_eq!(held, vec!["m-1"]);
    }

    #[test]
    fn a_local_edit_during_pull_holds_the_revision_and_preserves_state() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config_for(temp.path());
        let root = cfg.root(Space::Memories).unwrap();
        let state = MemoryState::open(cfg.vault()).unwrap();
        fs::create_dir_all(root).unwrap();
        let before = memory_text("m-1", "initial");
        let raced = memory_text("m-1", "new local edit");
        let path = root.join("m-1.md");
        fs::write(&path, &before).unwrap();
        let initial_base = base_at(before, "m-1.md");
        state.save_base("m-1", &initial_base).unwrap();
        let mut replica = Replica {
            cfg: &cfg,
            root,
            state: &state,
            scan: scan(&cfg).unwrap(),
            bases: state.bases().unwrap(),
            report: Report::default(),
        };
        fs::write(&path, &raced).unwrap();
        let incoming = Record {
            key: "m-1".to_string(),
            rev: 2,
            text: None,
        };
        assert!(!replica.apply(&incoming).unwrap());
        assert_eq!(fs::read_to_string(path).unwrap(), raced);
        assert_eq!(state.bases().unwrap().get("m-1"), Some(&initial_base));
    }

    #[test]
    fn memory_state_has_its_own_cursor_pending_request_and_bases() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path();
        let cursor = Cursor {
            hub: "hub".to_string(),
            rev: 5,
            epoch: Some("epoch".to_string()),
        };
        let state = MemoryState::open(vault).unwrap();
        state.save_cursor(&cursor).unwrap();
        state
            .save_base("m-1", &base_at(memory_text("m-1", "initial"), "m-1.md"))
            .unwrap();
        let request = SyncRequest {
            since: 5,
            epoch: cursor.epoch.clone(),
            request: Some("memory-request".to_string()),
            changes: Vec::new(),
        };
        state.save_request(&request).unwrap();
        super::state::reset(vault).unwrap();
        assert_eq!(state.cursor().unwrap(), cursor);
        assert_eq!(state.request().unwrap().unwrap().request, request.request);
        assert_eq!(state.bases().unwrap().len(), 1);

        super::state::save_cursor(vault, &cursor).unwrap();
        state.reset().unwrap();
        assert_eq!(super::state::cursor(vault).unwrap(), cursor);
        assert_eq!(state.cursor().unwrap(), Cursor::default());
        assert!(state.request().unwrap().is_none());
        assert!(state.bases().unwrap().is_empty());
    }
}
