//! The vault behind a redo journal. The core works in a disposable copy. One SQLite transaction
//! commits what a call changed there, and only then does the change reach the volume.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension, Transaction};
use serde::Deserialize;
use shards::config::{from_table, Config};
use shards::storage::atomic_write;
use shards::storage::trash::Policy;
use shards::sync::Outcome;
use shards::ShardsError;
use tokio::sync::watch;

use crate::db::{self, Db, DbError, Entry, Page, KEPT_MS};

/// The device name the hub syncs Todoist as.
const DEVICE: &str = "shards-hub";
const STATUS: &str = ".shards/todoist/status.json";
const TRASH: &str = ".shards/trash";

/// A step of a write at which a test can stop it.
#[doc(hidden)]
#[derive(Debug)]
pub enum Point {
    BeforeCommit,
    /// Right after COMMIT: an error here stands for one from COMMIT itself.
    Committed,
    /// Before the database is asked whether a failed COMMIT landed.
    Reread,
    /// Before the working copy is restored.
    Restore,
    AfterCommit,
    /// Before the journal entry with this index reaches the volume.
    Apply(usize),
    BeforeClear,
}

/// Failures injected by tests. The server passes one that never fails.
#[doc(hidden)]
pub type Faults = Arc<dyn Fn(Point) -> io::Result<()> + Send + Sync>;

#[derive(Debug)]
pub enum StartError {
    /// The database was written by a newer server.
    NewerSchema,
    Io(String),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartError::NewerSchema => f.write_str("the database was written by a newer server"),
            StartError::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for StartError {}

fn start(error: impl fmt::Display) -> StartError {
    StartError::Io(error.to_string())
}

#[derive(Debug)]
pub enum WriteError {
    /// The core refused the call, or it panicked.
    Core(ShardsError),
    /// The disk is full, or the vault is at its size limit.
    Full,
    /// An earlier write has not reached the volume yet.
    Unavailable,
    /// The database or the file system failed.
    Storage,
}

fn disk_full(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

impl From<ShardsError> for WriteError {
    fn from(error: ShardsError) -> Self {
        match error.inner() {
            ShardsError::Io(io) if disk_full(io) => WriteError::Full,
            _ => WriteError::Core(error),
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        if disk_full(&error) {
            WriteError::Full
        } else {
            WriteError::Storage
        }
    }
}

impl From<rusqlite::Error> for WriteError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DiskFull) => WriteError::Full,
            _ => WriteError::Storage,
        }
    }
}

/// The hub's Todoist settings, as `settings` stores them.
#[derive(Debug, Deserialize)]
pub struct TodoistSettings {
    pub enabled: bool,
    pub projects: Vec<String>,
    pub interval_secs: u64,
    /// The one device that owns the sync, when a laptop switched it on.
    #[serde(default)]
    pub device: Option<String>,
}

/// The commit transaction, for what a caller stores together with its files.
pub struct Records<'tx> {
    tx: &'tx Transaction<'tx>,
    working: &'tx Path,
    before: u64,
    now_ms: i64,
}

impl Records<'_> {
    /// The path and last text of a deleted record, while the text is kept.
    pub fn tombstone(&self, key: &str) -> rusqlite::Result<Option<(String, Vec<u8>)>> {
        db::tombstone(self.tx, key, self.now_ms)
    }

    /// Give `key` a new revision if the hub now holds another text than `sent`. See
    /// [`db::restate`].
    pub fn restate(&self, key: &str, sent: Option<&str>) -> rusqlite::Result<bool> {
        let stored = db::record_paths(key)
            .into_iter()
            .find_map(|path| fs::read_to_string(self.working.join(path)).ok());
        db::restate(self.tx, key, sent, stored.as_deref(), self.before)
    }

    /// Keep the verdicts of one request, so that a repeated request gets the same reply.
    pub fn store_verdicts(
        &self,
        device: &str,
        id: &str,
        results: &[Outcome],
    ) -> rusqlite::Result<()> {
        let results = serde_json::to_string(results)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        self.tx.execute(
            "INSERT INTO requests (device, id, at, results) VALUES (?1, ?2, ?3, ?4)",
            params![device, id, self.now_ms, results],
        )?;
        self.tx.execute(
            "DELETE FROM requests WHERE at <= ?1",
            [self.now_ms - KEPT_MS],
        )?;
        Ok(())
    }
}

/// What tells that a file of the working copy may have changed.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    inode: u64,
    size: u64,
    ctime: (i64, i64),
}

/// Every file that syncs to the volume, by its path relative to the vault.
type Files = BTreeMap<String, Stamp>;

fn scan(root: &Path) -> io::Result<Files> {
    let mut files = Files::new();
    scan_into(root, "", &mut files)?;
    Ok(files)
}

/// Locks, the core's trash, links and names that are not UTF-8 stay out.
fn scan_into(root: &Path, folder: &str, files: &mut Files) -> io::Result<()> {
    for entry in fs::read_dir(root.join(folder))? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = if folder.is_empty() {
            name.clone()
        } else {
            format!("{folder}/{name}")
        };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if name != ".locks" && path != TRASH {
                scan_into(root, &path, files)?;
            }
        } else if kind.is_file() && !(path.starts_with(".shards/") && name.ends_with(".lock")) {
            let meta = entry.metadata()?;
            let stamp = Stamp {
                inode: meta.ino(),
                size: meta.size(),
                ctime: (meta.ctime(), meta.ctime_nsec()),
            };
            files.insert(path, stamp);
        }
    }
    Ok(())
}

fn total(files: &Files) -> u64 {
    files.values().map(|stamp| stamp.size).sum()
}

fn read_if_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(body) => Ok(Some(body)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Fail if anything below `root` on the way to `path` is a link: it can lead out of the volume.
fn refuse_links(root: &Path, path: &str) -> io::Result<()> {
    let mut at = root.to_path_buf();
    for part in Path::new(path).components() {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let message = format!("{} is a link", at.display());
                return Err(io::Error::other(message));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Fail on a link to a folder, or to nothing, anywhere in the volume. The scan skips a link to
/// a file.
fn refuse_linked_folders(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            refuse_linked_folders(&path)?;
        } else if kind.is_symlink() && !fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
            return Err(io::Error::other(format!(
                "{} is a link; the hub needs a real folder there",
                path.display()
            )));
        }
    }
    Ok(())
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// Put one journal entry on the volume. The core's atomic write takes text only.
fn put(target: &Path, body: &[u8]) -> io::Result<()> {
    if let Ok(text) = std::str::from_utf8(body) {
        return atomic_write(target, text).map_err(|error| match error {
            ShardsError::Io(error) => error,
            other => io::Error::other(other.to_string()),
        });
    }
    fs::create_dir_all(parent(target))?;
    let mode = fs::metadata(target).map_or(0o644, |meta| meta.permissions().mode());
    let mut file = tempfile::NamedTempFile::new_in(parent(target))?;
    file.write_all(body)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    file.as_file().sync_all()?;
    file.persist(target).map_err(|error| error.error)?;
    Ok(())
}

/// Sync every folder above `target` up to the vault root, so that a new, renamed or removed
/// entry survives a power loss.
fn sync_parents(target: &Path, root: &Path) -> io::Result<()> {
    for folder in target.ancestors().skip(1) {
        match File::open(folder) {
            Ok(folder) => folder.sync_all()?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if folder == root {
            break;
        }
    }
    Ok(())
}

fn panicked(payload: &(dyn Any + Send)) -> WriteError {
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("panic");
    let error = io::Error::other(format!("internal error: {message}"));
    WriteError::Core(ShardsError::Io(error))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// What a caller stores in the commit transaction, given the value of its core call.
pub type Record<'a, T> = Box<dyn FnOnce(&Records, &T) -> rusqlite::Result<()> + 'a>;

/// Owned guards let a Todoist run give the vault up around each request.
pub type SharedVault = Arc<tokio::sync::Mutex<Vault>>;

pub struct Vault {
    /// `<data>/vault`, the files that last.
    volume: PathBuf,
    /// The copy the core works on.
    working: PathBuf,
    _temp: tempfile::TempDir,
    db: Db,
    max_bytes: u64,
    faults: Faults,
    /// The working copy as of the last commit.
    files: Files,
    head: u64,
    revs: watch::Sender<u64>,
    /// The working copy may hold changes that were never committed.
    stale: bool,
    /// A COMMIT failed and the database has not said yet whether it landed.
    unknown: bool,
}

impl Vault {
    /// Open the data folder, finish a write that was committed but not applied, and build the
    /// working copy.
    pub fn open(data: &Path, max_bytes: u64, faults: Faults) -> Result<Vault, StartError> {
        let volume = data.join("vault");
        fs::create_dir_all(&volume).map_err(start)?;
        let db = Db::open(&data.join("hub.sqlite")).map_err(|error| match error {
            DbError::Newer(_) => StartError::NewerSchema,
            other => start(other),
        })?;
        let temp = tempfile::tempdir().map_err(start)?;
        let working = temp.path().join("vault");
        fs::create_dir(&working).map_err(start)?;
        let head = db::head(&db.conn).map_err(start)?;
        let mut vault = Vault {
            volume,
            working,
            _temp: temp,
            db,
            max_bytes,
            faults,
            files: Files::new(),
            head,
            revs: watch::Sender::new(head),
            stale: false,
            unknown: false,
        };
        refuse_linked_folders(&vault.volume).map_err(start)?;
        vault.apply_journal().map_err(start)?;
        vault.copy_volume().map_err(start)?;
        Ok(vault)
    }

    fn copy_volume(&mut self) -> io::Result<()> {
        for path in scan(&self.volume)?.keys() {
            let target = self.working.join(path);
            fs::create_dir_all(parent(&target))?;
            fs::copy(self.volume.join(path), target)?;
        }
        self.files = scan(&self.working)?;
        Ok(())
    }

    fn setting(&self, name: &str) -> rusqlite::Result<Option<String>> {
        self.db
            .conn
            .query_row(
                "SELECT value FROM settings WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .optional()
    }

    /// Changes when the hub's history does, so that a laptop starts over.
    pub fn epoch(&self) -> Result<String, WriteError> {
        self.readable()?;
        self.setting("epoch")?.ok_or(WriteError::Storage)
    }

    /// The reply to an earlier request with this ID.
    pub fn verdicts(&self, device: &str, id: &str) -> Result<Option<Vec<Outcome>>, WriteError> {
        self.readable()?;
        let results: Option<String> = self
            .db
            .conn
            .query_row(
                "SELECT results FROM requests WHERE device = ?1 AND id = ?2",
                [device, id],
                |row| row.get(0),
            )
            .optional()?;
        results
            .map(|json| serde_json::from_str(&json).map_err(|_| WriteError::Storage))
            .transpose()
    }

    /// The path and last text of a deleted record, while the text is kept.
    pub fn tombstone(&self, key: &str) -> Result<Option<(String, Vec<u8>)>, WriteError> {
        self.readable()?;
        Ok(db::tombstone(&self.db.conn, key, now_ms())?)
    }

    pub fn todoist_settings(&self) -> Result<Option<TodoistSettings>, WriteError> {
        self.readable()?;
        self.setting("todoist")?
            .map(|json| serde_json::from_str(&json).map_err(|_| WriteError::Storage))
            .transpose()
    }

    /// The config of the working copy, built from `settings` and the agent keys.
    pub fn config(&self) -> Result<Config, WriteError> {
        self.readable()?;
        let set = |name| -> rusqlite::Result<Option<String>> {
            Ok(self.setting(name)?.filter(|value| !value.is_empty()))
        };
        // Owner, time zone and members count only once the first two are set.
        let (owner, timezone, members) = match (set("owner")?, set("timezone")?) {
            (Some(owner), Some(timezone)) => {
                let members: Vec<String> = match self.setting("members")? {
                    Some(json) => serde_json::from_str(&json).map_err(|_| WriteError::Storage)?,
                    None => Vec::new(),
                };
                (owner, timezone, members)
            }
            _ => (String::new(), "UTC".to_string(), Vec::new()),
        };
        let mut query = self
            .db
            .conn
            .prepare("SELECT DISTINCT agent FROM tokens WHERE kind = 'agent' ORDER BY agent")?;
        let agents = query
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        let mut seen = BTreeSet::new();
        let collections = std::iter::once(owner)
            .chain(agents)
            .chain(members)
            .filter(|name| seen.insert(name.clone()));

        let table = |pairs: Vec<(&str, toml::Value)>| -> toml::Value {
            let pairs = pairs.into_iter().map(|(k, v)| (k.to_string(), v));
            toml::Value::Table(pairs.collect())
        };
        let strings = |items: Vec<String>| {
            toml::Value::Array(items.into_iter().map(toml::Value::String).collect())
        };
        let vault_path = self.working.to_string_lossy().into_owned();
        let mut config = toml::Table::new();
        config.insert(
            "core".into(),
            table(vec![
                ("vault_path", vault_path.into()),
                ("timezone", timezone.into()),
            ]),
        );
        config.insert("search".into(), table(vec![("engine", "builtin".into())]));
        // A device and no hub.
        config.insert("sync".into(), table(vec![("device", DEVICE.into())]));
        config.insert(
            "tasks".into(),
            table(vec![("collections", strings(collections.collect()))]),
        );
        if let Some(todoist) = self.todoist_settings()? {
            config.insert(
                "todoist".into(),
                table(vec![("projects", strings(todoist.projects))]),
            );
        }
        let config = from_table(&config, Some(&self.working))?;
        let mut config = config.with_trash_policy(Policy::vault());
        // `from_table` reads SHARDS_AGENT. The server's environment names no caller.
        config.core.agent = None;
        Ok(config)
    }

    /// Run one core call and commit what it changed. `record` runs in the commit transaction, and
    /// with it the call commits even when no file changed.
    pub fn write<T>(
        &mut self,
        change: impl FnOnce(&Config) -> shards::Result<T>,
        record: Option<Record<'_, T>>,
    ) -> Result<T, WriteError> {
        self.prepare()?;
        let config = self.config()?;
        // Until the commit, or the restore, a panic leaves the copy marked for a restore.
        self.stale = true;
        let result = catch_unwind(AssertUnwindSafe(|| change(&config)));
        // The core moves a deleted file to the trash. The hub keeps deleted text in SQLite.
        // A leftover is outside the diff, so a failure here loses nothing.
        let _ = fs::remove_dir_all(self.working.join(TRASH));
        let value = match result {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(self.abandon(error.into())),
            Err(payload) => return Err(self.abandon(panicked(payload.as_ref()))),
        };
        self.commit_step(record.map(|record| |records: &Records| record(records, &value)))?;
        Ok(value)
    }

    /// Commit whatever the working copy holds, after retrying a pending journal.
    pub fn commit(&mut self) -> Result<(), WriteError> {
        let dirty = self.stale && !self.unknown;
        self.prepare()?;
        if dirty {
            // The restore dropped whatever the caller had edited.
            return Err(WriteError::Storage);
        }
        self.commit_step(None::<fn(&Records) -> rusqlite::Result<()>>)
    }

    /// The newest revision.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// Whether every committed write is on the volume.
    pub fn healthy(&self) -> bool {
        !self.unknown && !self.pending()
    }

    pub fn page(&self, since: u64) -> Result<Page, WriteError> {
        if self.stale {
            return Err(WriteError::Storage);
        }
        let read = |path: &str| fs::read_to_string(self.working.join(path)).ok();
        Ok(db::page(&self.db.conn, since, &read)?)
    }

    /// The head after each commit.
    pub fn revs(&self) -> watch::Receiver<u64> {
        self.revs.subscribe()
    }

    fn prepare(&mut self) -> Result<(), WriteError> {
        self.readable()?;
        if self.stale {
            // The journal then the volume hold what was committed, whether or not an unknown
            // commit landed.
            self.restore()?;
        }
        self.unknown = false;
        if self.pending() {
            // Still failing leaves the journal, which refuses changes later on.
            let _ = self.apply_journal();
        }
        self.publish()?;
        Ok(())
    }

    /// Whether the journal holds a committed write that the volume lacks.
    fn pending(&self) -> bool {
        let count = "SELECT COUNT(*) FROM journal";
        let count = self
            .db
            .conn
            .query_row(count, [], |row| row.get::<_, i64>(0));
        count.map_or(true, |count| count > 0)
    }

    /// The number of the last commit that landed.
    fn marker(&self) -> rusqlite::Result<u64> {
        Ok(self
            .setting("commit")?
            .and_then(|value| value.parse().ok())
            .unwrap_or(0))
    }

    /// The marker, asked after a failed COMMIT.
    fn reread(&self) -> Result<u64, WriteError> {
        (self.faults)(Point::Reread)?;
        Ok(self.marker()?)
    }

    /// Refuse to answer while an unknown commit cannot be read back.
    fn readable(&self) -> Result<(), WriteError> {
        if self.unknown {
            self.reread()?;
        }
        Ok(())
    }

    /// Tell the listeners about a new head.
    fn publish(&mut self) -> rusqlite::Result<()> {
        let head = db::head(&self.db.conn)?;
        if head != self.head {
            self.head = head;
            self.revs.send_replace(head);
        }
        Ok(())
    }

    /// The bytes of any vault file on the volume.
    fn on_volume(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        refuse_links(&self.volume, path)?;
        read_if_there(&self.volume.join(path))
    }

    /// The committed bytes of any vault file: the pending journal first, then the volume.
    fn committed(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        let entry: Option<Option<Vec<u8>>> = self
            .db
            .conn
            .query_row("SELECT body FROM journal WHERE path = ?1", [path], |row| {
                row.get(0)
            })
            .optional()
            .map_err(io::Error::other)?;
        match entry {
            Some(body) => Ok(body),
            None => self.on_volume(path),
        }
    }

    /// What differs from the last commit, writes before deletes, and the working copy as it is.
    fn diff(&self) -> io::Result<(Vec<Entry>, Files)> {
        let now = scan(&self.working)?;
        let mut entries = Vec::new();
        for (path, stamp) in &now {
            if self.files.get(path) == Some(stamp) {
                continue;
            }
            let body = fs::read(self.working.join(path))?;
            if self.committed(path)?.as_ref() != Some(&body) {
                let path = path.clone();
                entries.push(Entry::Write { path, body });
            }
        }
        for path in self.files.keys().filter(|path| !now.contains_key(*path)) {
            entries.push(Entry::Delete { path: path.clone() });
        }
        Ok((entries, now))
    }

    /// Put the committed bytes back under every file that changed in the working copy.
    fn restore(&mut self) -> io::Result<()> {
        self.stale = true;
        (self.faults)(Point::Restore)?;
        let now = scan(&self.working)?;
        let changed: BTreeSet<&String> = self
            .files
            .keys()
            .chain(now.keys())
            .filter(|path| self.files.get(*path) != now.get(*path))
            .collect();
        let mut writes = Vec::new();
        // Removals first: they make room on a full disk.
        for path in changed {
            match self.committed(path)? {
                Some(body) => writes.push((self.working.join(path), body)),
                None => remove_if_there(&self.working.join(path))?,
            }
        }
        for (target, body) in writes {
            fs::create_dir_all(parent(&target))?;
            fs::write(target, body)?;
        }
        self.files = scan(&self.working)?;
        self.stale = false;
        Ok(())
    }

    /// Drop the uncommitted changes. If that fails too, the next call tries again first.
    fn abandon(&mut self, error: WriteError) -> WriteError {
        let _ = self.restore();
        error
    }

    fn over_limit(&self, entries: &[Entry], after: &Files) -> bool {
        let bytes = total(after);
        // A Todoist failure must be recorded even in a full vault.
        let status_only = entries
            .iter()
            .all(|entry| matches!(entry, Entry::Write { path, .. } if path == STATUS));
        bytes > self.max_bytes && bytes >= total(&self.files) && !status_only
    }

    fn commit_step(
        &mut self,
        record: Option<impl FnOnce(&Records) -> rusqlite::Result<()>>,
    ) -> Result<(), WriteError> {
        self.stale = true;
        let (entries, after) = match self.diff() {
            Ok(diff) => diff,
            Err(error) => return Err(self.abandon(error.into())),
        };
        if entries.is_empty() && record.is_none() {
            self.files = after;
            self.stale = false;
            return Ok(());
        }
        if !entries.is_empty() {
            if self.pending() {
                return Err(self.abandon(WriteError::Unavailable));
            }
            if self.over_limit(&entries, &after) {
                return Err(self.abandon(WriteError::Full));
            }
        }
        let mut committing = None;
        if let Err(error) = self.transact(&entries, record, &mut committing) {
            let Some(marker) = committing else {
                return Err(self.abandon(error));
            };
            // A COMMIT that reports an error can still be durable: ask the database.
            match self.reread() {
                Ok(landed) if landed == marker => {}
                Ok(_) => return Err(self.abandon(error)),
                Err(unreadable) => {
                    self.unknown = true;
                    return Err(unreadable);
                }
            }
        }
        self.files = after;
        self.stale = false;
        if !entries.is_empty() {
            // The write is committed: from here on it succeeds, on the volume now or later.
            let applied = (self.faults)(Point::AfterCommit).and_then(|()| self.apply_journal());
            if let Err(error) = applied {
                eprintln!("shards-server: cannot write the volume, will retry: {error}");
            }
        }
        if let Err(error) = self.publish() {
            eprintln!("shards-server: cannot read the head, will retry: {error}");
        }
        Ok(())
    }

    /// The commit point: journal, revisions and the caller's records in one transaction.
    /// `committing` gets the number of this commit once COMMIT is about to run.
    fn transact(
        &self,
        entries: &[Entry],
        record: Option<impl FnOnce(&Records) -> rusqlite::Result<()>>,
        committing: &mut Option<u64>,
    ) -> Result<(), WriteError> {
        let tx = self.db.conn.unchecked_transaction()?;
        for entry in entries {
            let (path, body) = match entry {
                Entry::Write { path, body } => (path, Some(body)),
                Entry::Delete { path } => (path, None),
            };
            tx.execute(
                "INSERT INTO journal (path, body) VALUES (?1, ?2)",
                params![path, body],
            )?;
        }
        let now_ms = now_ms();
        let unread = RefCell::new(None);
        db::revise(
            &tx,
            entries,
            &|path| self.working.join(path).is_file(),
            // Changes are refused while a journal is pending, so the volume is what was before.
            &|path| {
                self.on_volume(path).unwrap_or_else(|error| {
                    *unread.borrow_mut() = Some(error);
                    None
                })
            },
            now_ms,
        )?;
        if let Some(error) = unread.into_inner() {
            return Err(error.into());
        }
        if let Some(record) = record {
            record(&Records {
                tx: &tx,
                working: &self.working,
                before: self.head,
                now_ms,
            })?;
        }
        let marker = self.marker()? + 1;
        tx.execute(
            "INSERT INTO settings (name, value) VALUES ('commit', ?1) \
             ON CONFLICT (name) DO UPDATE SET value = ?1",
            [marker.to_string()],
        )?;
        (self.faults)(Point::BeforeCommit)?;
        *committing = Some(marker);
        tx.commit()?;
        (self.faults)(Point::Committed)?;
        Ok(())
    }

    /// Write the journal to the volume and clear it. Entries are whole files, so a repeat after
    /// a partial run is safe.
    fn apply_journal(&mut self) -> io::Result<()> {
        let entries = {
            let mut query = self
                .db
                .conn
                .prepare("SELECT path, body FROM journal ORDER BY seq")
                .map_err(io::Error::other)?;
            let rows = query
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(io::Error::other)?;
            rows.collect::<rusqlite::Result<Vec<(String, Option<Vec<u8>>)>>>()
                .map_err(io::Error::other)?
        };
        if !entries.is_empty() {
            for (index, (path, body)) in entries.iter().enumerate() {
                (self.faults)(Point::Apply(index))?;
                refuse_links(&self.volume, path)?;
                let target = self.volume.join(path);
                match body {
                    Some(body) => put(&target, body)?,
                    None => remove_if_there(&target)?,
                }
                sync_parents(&target, &self.volume)?;
            }
            (self.faults)(Point::BeforeClear)?;
            self.db
                .conn
                .execute("DELETE FROM journal", [])
                .map_err(io::Error::other)?;
        }
        Ok(())
    }
}
