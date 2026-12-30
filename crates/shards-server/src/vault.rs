//! The vault behind a redo journal. The core works in a disposable copy. One SQLite transaction
//! commits what a call changed there, and only then does the change reach the volume.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use rustix::fs::{flock, FlockOperation};
use serde::{Deserialize, Serialize};
use shards::config::{from_table, Config};
use shards::storage::atomic::atomic_replace;
use shards::storage::trash::Policy;
use shards::sync::memory_pass::scan_root;
use shards::sync::{too_many_missing, Outcome};
use shards::ShardsError;
use tokio::sync::watch;

use crate::db::{self, Db, DbError, Entry, Page, KEPT_MS};
use crate::keys::{self, Settings};

/// The device name the hub syncs Todoist as.
pub(crate) const DEVICE: &str = "shards-hub";
const STATUS: &str = ".shards/todoist/status.json";
const TRASH: &str = ".shards/trash";
/// The temp files of writes to the volume, so that startup knows the ones a killed hub left.
const TEMP_PREFIX: &str = ".shards-hub-write-";
/// The folders of the volume that the hub writes. A link there can lead out of the volume.
const MEMORY_ROOT: &str = "memories";
const MEMORY_CONFLICTS: &str = "memories/.conflicts";
const WRITTEN: [&str; 5] = [
    "tasks/open",
    "tasks/done",
    "tasks/.conflicts",
    MEMORY_CONFLICTS,
    ".shards/todoist/deleted",
];
/// How long a start waits for another hub to stop, as when a deploy overlaps two.
const LOCK_WAIT: Duration = Duration::from_secs(30);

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
    /// Another server holds the data folder.
    Locked,
    /// The data folder cannot be written by this user.
    NotWritable {
        uid: u32,
    },
    /// The database was written by a newer server.
    NewerSchema,
    /// So many files are gone that the volume may not be mounted.
    Missing {
        missing: usize,
        total: usize,
    },
    Io(String),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartError::Locked => f.write_str("another server is using the data folder"),
            StartError::NotWritable { uid } => write!(
                f,
                "the data folder is not writable; give it to UID {uid}, which runs the server"
            ),
            StartError::NewerSchema => f.write_str("the database was written by a newer server"),
            StartError::Missing { missing, total } => write!(
                f,
                "{missing} of {total} files are missing from the vault; restore them, or run \
                 `shards-server new-epoch` to accept the volume as it is"
            ),
            StartError::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for StartError {}

fn start(error: impl fmt::Display) -> StartError {
    StartError::Io(error.to_string())
}

/// The same error, saying which path it is about. The kind stays.
fn named(path: &Path) -> impl FnOnce(io::Error) -> io::Error + '_ {
    move |error| io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn unwritable(path: &Path, error: io::Error) -> StartError {
    match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            StartError::NotWritable {
                uid: rustix::process::getuid().as_raw(),
            }
        }
        _ => start(named(path)(error)),
    }
}

/// Take `<data>/hub.lock`. The returned file holds it until it is dropped or the process ends.
fn lock(data: &Path, wait: Duration) -> Result<File, StartError> {
    let path = data.join("hub.lock");
    let file = File::options()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| unwritable(&path, error))?;
    let deadline = Instant::now() + wait;
    loop {
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(file),
            Err(rustix::io::Errno::WOULDBLOCK) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(rustix::io::Errno::WOULDBLOCK) => return Err(StartError::Locked),
            Err(error) => return Err(start(named(&path)(error.into()))),
        }
    }
}

/// Fail early if the server cannot write what it must, as after a restore by another user.
fn check_writable(data: &Path) -> Result<(), StartError> {
    let volume = data.join("vault");
    fs::create_dir_all(&volume).map_err(|error| unwritable(&volume, error))?;
    let mut folders = BTreeSet::from([data.to_path_buf(), volume.clone()]);
    for written in WRITTEN {
        let below = Path::new(written).ancestors();
        let below = below.filter(|part| !part.as_os_str().is_empty());
        folders.extend(below.map(|part| volume.join(part)).filter(|at| at.is_dir()));
    }
    for folder in folders {
        tempfile::tempfile_in(&folder).map_err(|error| unwritable(&folder, error))?;
    }
    let database = data.join("hub.sqlite");
    match File::options().write(true).open(&database) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(unwritable(&database, error)),
        _ => Ok(()),
    }
}

/// An empty parent for this data folder's working copies, in the temp folder. A killed hub
/// leaves its copy there. Call it only with the lock held.
fn work_parent(data: &Path) -> io::Result<PathBuf> {
    let data = fs::canonicalize(data).map_err(named(data))?;
    let id = db::content_hash(data.as_os_str().as_encoded_bytes());
    let id: String = id.chars().take(16).collect();
    let parent = std::env::temp_dir().join(format!("shards-hub-work-{id}"));
    match fs::remove_dir_all(&parent) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(named(&parent)(error)),
        _ => {}
    }
    // Not recursive: it fails if someone else made the folder in the meantime.
    let mut builder = fs::DirBuilder::new();
    builder
        .mode(0o700)
        .create(&parent)
        .map_err(named(&parent))?;
    Ok(parent)
}

/// Remove what a killed write left on the volume. Links are neither followed nor removed.
fn remove_temps(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder).map_err(named(folder))? {
        let entry = entry.map_err(named(folder))?;
        let kind = entry.file_type().map_err(named(&entry.path()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if kind.is_dir() {
            remove_temps(&entry.path())?;
        } else if kind.is_file() && name.starts_with(TEMP_PREFIX) && name.ends_with(".tmp") {
            fs::remove_file(entry.path()).map_err(named(&entry.path()))?;
        }
    }
    Ok(())
}

#[derive(Debug)]
pub enum WriteError {
    /// The core refused the call, or it panicked.
    Core(ShardsError),
    /// The vault is at its size limit.
    Full,
    /// The disk or its quota is full.
    DiskFull,
    /// An earlier write has not reached the volume yet.
    Unavailable,
    /// The database or the file system failed.
    Storage,
}

impl WriteError {
    /// A fixed label for the log. It carries no text from a task and no path.
    pub fn kind(&self) -> &'static str {
        match self {
            WriteError::Core(_) => "core",
            WriteError::Full => "storage limit",
            WriteError::DiskFull => "disk full",
            WriteError::Unavailable => "volume unavailable",
            WriteError::Storage => "storage",
        }
    }

    /// What a caller is told about a call that stored nothing. A refusal by the core has its
    /// own words, which `/mcp` sends instead.
    pub fn stored_nothing(&self, max_bytes: u64) -> String {
        match self {
            WriteError::Full => {
                let limit = max_bytes / (1024 * 1024);
                format!("the hub's storage limit of {limit} MiB is reached")
            }
            WriteError::DiskFull => "the hub's disk is full".to_string(),
            WriteError::Unavailable => {
                "The hub's volume cannot be written. Nothing was stored.".to_string()
            }
            WriteError::Core(_) | WriteError::Storage => {
                "The hub failed while running this call. Nothing was stored.".to_string()
            }
        }
    }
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
            ShardsError::Io(io) if disk_full(io) => WriteError::DiskFull,
            _ => WriteError::Core(error),
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        if disk_full(&error) {
            WriteError::DiskFull
        } else {
            WriteError::Storage
        }
    }
}

impl From<rusqlite::Error> for WriteError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DiskFull) => WriteError::DiskFull,
            _ => WriteError::Storage,
        }
    }
}

/// The hub's Todoist settings, as `settings` stores them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TodoistSettings {
    pub enabled: bool,
    pub projects: Vec<String>,
    pub interval_secs: u64,
    /// The one device that owns the sync, when a laptop switched it on.
    #[serde(default)]
    pub device: Option<String>,
}

pub(crate) const SET_SETTING: &str =
    "INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)";

/// The commit transaction, for what a caller stores together with its files.
pub struct Records<'tx> {
    tx: &'tx Transaction<'tx>,
    working: &'tx Path,
    before: u64,
    memory_before: u64,
    now_ms: i64,
}

impl Records<'_> {
    pub(crate) fn record_mcp_write(
        &self,
        agent: &crate::hub::Grant,
        mutation: &crate::bridge::Mutation,
    ) -> rusqlite::Result<()> {
        self.tx.execute(
            "INSERT INTO forward_verdicts(agent,actor,reference,digest,status)
             VALUES (?1,?2,?3,?4,'completed')",
            (
                &agent.id,
                &agent.name,
                &mutation.reference,
                &mutation.digest,
            ),
        )?;
        Ok(())
    }

    pub(crate) fn record_forward_phase(
        &self,
        mutation: &crate::bridge::Mutation,
        agent: &crate::hub::Grant,
        phase: &str,
    ) -> rusqlite::Result<()> {
        mutation.set_status(self.tx, agent, phase)
    }

    pub(crate) fn record_replacement(
        &self,
        agent: &crate::hub::Grant,
        reference: &str,
        digest: &str,
        id: &str,
    ) -> rusqlite::Result<()> {
        self.tx.execute("INSERT INTO forward_verdicts(agent,actor,reference,digest,status) VALUES (?1,?2,?3,?4,'created')",(&agent.id,&agent.name,reference,digest))?;
        self.tx.execute(
            "INSERT INTO memory_replacements(agent,actor,reference,created) VALUES (?1,?2,?3,?4)",
            (&agent.id, &agent.name, reference, id),
        )?;
        Ok(())
    }
    pub(crate) fn finish_replacement(
        &self,
        agent: &crate::hub::Grant,
        reference: &str,
    ) -> rusqlite::Result<()> {
        self.tx.execute("UPDATE forward_verdicts SET status='completed' WHERE agent=?1 AND actor=?2 AND reference=?3",(&agent.id,&agent.name,reference))?;
        Ok(())
    }
    /// The path and last text of a deleted record, while the text is kept.
    pub fn tombstone(&self, key: &str) -> rusqlite::Result<Option<(String, Vec<u8>)>> {
        db::tombstone(self.tx, key, self.now_ms)
    }

    /// Give `key` a new revision if the hub now holds another text than `sent`. See
    /// [`db::restate`].
    pub fn restate(&self, key: &str, sent: Option<&str>) -> rusqlite::Result<bool> {
        let (stored, before) = if db::is_memory(key) {
            let path: Option<String> = self.tx.query_row(
                "SELECT path FROM records WHERE key = ?1 AND deleted_at IS NULL AND quarantined = 0",
                [key],
                |row| row.get(0),
            ).optional()?;
            (
                path.and_then(|path| fs::read_to_string(self.working.join(path)).ok()),
                self.memory_before,
            )
        } else {
            (
                db::record_paths(key)
                    .into_iter()
                    .find_map(|path| fs::read_to_string(self.working.join(path)).ok()),
                self.before,
            )
        };
        db::restate(self.tx, key, sent, stored.as_deref(), before)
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
    let at = root.join(folder);
    for entry in fs::read_dir(&at).map_err(named(&at))? {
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

fn memory_path(path: &str) -> bool {
    path.starts_with("memories/") && path.ends_with(".md")
}

fn relative_path(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root).ok()?.to_str().map(str::to_owned)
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
    let path = Path::new(path);
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(io::Error::other("expected a relative vault path"));
    }
    let mut at = root.to_path_buf();
    for part in path.components() {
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

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// Put one journal entry on the volume.
fn put(target: &Path, body: &[u8]) -> io::Result<()> {
    atomic_replace(target, body, TEMP_PREFIX).map_err(|error| match error {
        ShardsError::Io(error) => error,
        other => io::Error::other(other.to_string()),
    })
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

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// What a caller stores in the commit transaction, given the value of its core call.
pub type Record<'a, T> = Box<dyn FnOnce(&Records, &T) -> rusqlite::Result<()> + 'a>;

/// Accept the volume as it is, after a restore or a deliberate removal, and start a new epoch
/// so that laptops compare everything again. The server must be stopped.
pub fn new_epoch(data: &Path) -> Result<(), StartError> {
    let faults: Faults = Arc::new(|_| Ok(()));
    // No working copy is filled, so the vault limit does not matter.
    Vault::settle(data, u64::MAX, faults, LOCK_WAIT, true).map(drop)
}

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
    /// Memories whose identity or destination needs operator review.
    memory_quarantine: BTreeSet<String>,
    /// Quarantined originals stay on the volume, outside all agent reads of the working copy.
    memory_withheld: BTreeSet<String>,
    /// The working copy may hold changes that were never committed.
    stale: bool,
    /// A COMMIT failed and the database has not said yet whether it landed.
    unknown: bool,
    /// Last, so that it is released after everything above.
    _lock: File,
}

impl Vault {
    /// Open the data folder: take its lock, finish a write that was committed but not applied,
    /// record what changed on the volume since, and build the working copy.
    pub fn open(data: &Path, max_bytes: u64, faults: Faults) -> Result<Vault, StartError> {
        Vault::open_waiting(data, max_bytes, faults, LOCK_WAIT)
    }

    /// [`Vault::open`] with its own wait for the lock.
    #[doc(hidden)]
    pub fn open_waiting(
        data: &Path,
        max_bytes: u64,
        faults: Faults,
        wait: Duration,
    ) -> Result<Vault, StartError> {
        let mut vault = Vault::settle(data, max_bytes, faults, wait, false)?;
        vault.copy_volume().map_err(start)?;
        Ok(vault)
    }

    /// Everything a start does before the working copy is filled. With `accept`, the volume is
    /// taken as it is, however much is missing, and the epoch changes.
    fn settle(
        data: &Path,
        max_bytes: u64,
        faults: Faults,
        wait: Duration,
        accept: bool,
    ) -> Result<Vault, StartError> {
        fs::create_dir_all(data).map_err(|error| unwritable(data, error))?;
        let lock = lock(data, wait)?;
        let volume = data.join("vault");
        // Before the writability probe, which must not write through a link.
        refuse_links(data, "vault").map_err(|error| unwritable(&volume, error))?;
        for folder in WRITTEN {
            refuse_links(&volume, folder)
                .map_err(|error| unwritable(&volume.join(folder), error))?;
        }
        check_writable(data)?;
        let volume = fs::canonicalize(&volume).map_err(start)?;
        let database = data.join("hub.sqlite");
        let db = Db::open(&database).map_err(|error| match error {
            DbError::Newer(_) => StartError::NewerSchema,
            other => start(format!("{}: {other}", database.display())),
        })?;
        let parent = work_parent(data).map_err(start)?;
        let temp = tempfile::tempdir_in(&parent)
            .map_err(named(&parent))
            .map_err(start)?;
        let working = temp.path().join("vault");
        fs::create_dir(&working)
            .map_err(named(&working))
            .map_err(start)?;
        let working = fs::canonicalize(&working).map_err(start)?;
        let mut vault = Vault {
            volume,
            working,
            _temp: temp,
            db,
            max_bytes,
            faults,
            files: Files::new(),
            head: 0,
            revs: watch::Sender::new(0),
            memory_quarantine: BTreeSet::new(),
            memory_withheld: BTreeSet::new(),
            stale: false,
            unknown: false,
            _lock: lock,
        };
        vault.apply_journal().map_err(start)?;
        remove_temps(&vault.volume).map_err(start)?;
        vault.reconcile(accept)?;
        vault.publish().map_err(start)?;
        Ok(vault)
    }

    /// Give a revision to every record whose file changed or went away while no hub ran.
    fn reconcile(&mut self, accept: bool) -> Result<(), StartError> {
        let files = scan(&self.volume).map_err(start)?;
        let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for path in files.keys().filter(|path| !memory_path(path)) {
            if let Some(key) = db::record_key(path) {
                found.entry(key).or_default().push(path.clone());
            }
        }
        let memories = scan_root(&self.volume.join(MEMORY_ROOT), &[]).map_err(start)?;
        self.memory_quarantine = memories.blocked;
        self.memory_withheld = memories
            .withheld
            .iter()
            .filter_map(|path| relative_path(&self.volume, path))
            .collect();
        let mut memory_keys = BTreeMap::new();
        let mut memory_bodies = BTreeMap::new();
        for (key, file) in memories.files {
            let Some(path) = relative_path(&self.volume, &file.path) else {
                self.memory_quarantine.insert(key);
                continue;
            };
            memory_keys.insert(path.clone(), key.clone());
            memory_bodies.insert(key.clone(), file.text.into_bytes());
            found.insert(key, vec![path]);
        }
        let mut query = self
            .db
            .conn
            .prepare("SELECT key, path, hash, quarantined FROM records WHERE deleted_at IS NULL")
            .map_err(start)?;
        let live = query
            .query_map([], |row| {
                Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?)))
            })
            .map_err(start)?
            .collect::<rusqlite::Result<BTreeMap<String, (String, Option<String>, bool)>>>()
            .map_err(start)?;

        let mut entries = Vec::new();
        for (key, paths) in &found {
            let known = live.get(key);
            // A task in both folders is still one record: stay with the file it names.
            let path = paths
                .iter()
                .find(|path| known.is_some_and(|(at, _, _)| at == *path))
                .or_else(|| paths.last());
            let Some(path) = path else { continue };
            if db::is_memory(key) && !accept && db::deleted(&self.db.conn, key).map_err(start)? {
                self.memory_quarantine.insert(key.clone());
                self.memory_withheld.insert(path.clone());
                continue;
            }
            let body = match memory_bodies.remove(key) {
                Some(body) => body,
                None => {
                    let file = self.volume.join(path);
                    fs::read(&file).map_err(named(&file)).map_err(start)?
                }
            };
            if std::str::from_utf8(&body).is_err() {
                eprintln!("shards-server: {path} is not UTF-8 text, so it does not sync");
            }
            let hash = db::content_hash(&body);
            if known.is_none_or(|(at, known, quarantined)| {
                *quarantined || at != path || known.as_ref() != Some(&hash)
            }) {
                let path = path.clone();
                entries.push(Entry::Write { path, body });
            }
        }
        let mut gone = Vec::new();
        for (key, (path, _, _)) in live.iter().filter(|(key, _)| !found.contains_key(*key)) {
            if db::is_memory(key)
                && (self.memory_quarantined(key)
                    || files.contains_key(path)
                    || refuse_links(&self.volume, path).is_err()
                    || (!accept && (!memories.root_present || !memories.unknown.is_empty())))
            {
                self.memory_quarantine.insert(key.clone());
            } else {
                if db::is_memory(key) {
                    memory_keys.insert(path.clone(), key.clone());
                }
                gone.push((key, path));
            }
        }
        for memory in [false, true] {
            let missing = gone
                .iter()
                .filter(|(key, _)| db::is_memory(key) == memory)
                .count();
            let total = live
                .keys()
                .filter(|key| db::is_memory(key) == memory)
                .count();
            if !accept && too_many_missing(missing, total) {
                return Err(StartError::Missing { missing, total });
            }
        }
        for (_, path) in gone {
            if fs::symlink_metadata(self.volume.join(path)).is_ok_and(|meta| meta.is_symlink()) {
                eprintln!("shards-server: {path} is a link, so it counts as deleted");
            }
            entries.push(Entry::Delete { path: path.clone() });
        }

        let tx = self.db.conn.unchecked_transaction().map_err(start)?;
        // Every delete here is a record with no file left anywhere. The text a file had is gone
        // with it: a delete made here keeps no tombstone text.
        db::revise_by(
            &tx,
            &entries,
            &|path| {
                if memory_path(path) {
                    memory_keys.get(path).cloned()
                } else {
                    db::record_key(path)
                }
            },
            &|_| false,
            &|_| None,
            now_ms(),
        )
        .map_err(start)?;
        for key in &self.memory_quarantine {
            tx.execute(
                "UPDATE records SET quarantined = 1 WHERE key = ?1 AND deleted_at IS NULL",
                [key],
            )
            .map_err(start)?;
        }
        if !self.memory_quarantine.is_empty() {
            eprintln!(
                "shards-server: {} memory records withheld for volume review",
                self.memory_quarantine.len()
            );
        }
        if accept {
            tx.execute(
                "UPDATE settings SET value = lower(hex(randomblob(16))) WHERE name = 'epoch'",
                [],
            )
            .map_err(start)?;
        }
        tx.commit().map_err(start)
    }

    fn copy_volume(&mut self) -> io::Result<()> {
        for path in scan(&self.volume)?.keys() {
            if self.memory_withheld.contains(path) {
                continue;
            }
            let target = self.working.join(path);
            fs::create_dir_all(parent(&target)).map_err(named(parent(&target)))?;
            let from = self.volume.join(path);
            fs::copy(&from, target).map_err(named(&from))?;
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

    pub fn memory_deleted(&self, key: &str) -> Result<bool, WriteError> {
        Ok(db::is_memory(key) && db::deleted(self.conn()?, key)?)
    }

    pub fn memory_quarantined(&self, key: &str) -> bool {
        self.memory_quarantine.contains(key)
    }

    /// The existing locations of valid memory records, which may have been filed into folders.
    pub fn memory_paths(&self) -> Result<BTreeMap<String, String>, WriteError> {
        let mut query = self.conn()?.prepare(
            "SELECT key, path FROM records WHERE memory = 1 AND deleted_at IS NULL AND quarantined = 0",
        )?;
        let paths = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(paths.collect::<rusqlite::Result<_>>()?)
    }

    pub fn todoist_settings(&self) -> Result<Option<TodoistSettings>, WriteError> {
        self.readable()?;
        self.setting("todoist")?
            .map(|json| serde_json::from_str(&json).map_err(|_| WriteError::Storage))
            .transpose()
    }

    /// Refuse Todoist settings that give no config.
    pub fn check_todoist(&self, todoist: &TodoistSettings) -> Result<(), WriteError> {
        let c = self.conn()?;
        let settings = keys::settings(c)?;
        let agents = keys::agents(c)?;
        self.config_for(settings.as_ref(), agents, Some(todoist.clone()))?;
        Ok(())
    }

    /// Store the Todoist settings. Switched on they ask for a run now, switched off they
    /// forget the next one.
    pub fn store_todoist(
        &mut self,
        settings: &TodoistSettings,
        now_ms: i64,
    ) -> Result<(), WriteError> {
        self.readable()?;
        let json = serde_json::to_string(settings).map_err(|_| WriteError::Storage)?;
        let next = settings
            .enabled
            .then(|| self.asked_at(now_ms))
            .transpose()?;
        let store = self.db.conn.unchecked_transaction()?;
        store.execute(SET_SETTING, ["todoist", &json])?;
        match next {
            Some(at) => store.execute(SET_SETTING, ["todoist_next", &at.to_string()])?,
            None => store.execute("DELETE FROM settings WHERE name = 'todoist_next'", [])?,
        };
        store.commit()?;
        Ok(())
    }

    /// Replace the sealed credential and queue a run only if the handoff enabled Todoist.
    pub(crate) fn store_todoist_credential(&mut self, sealed: &[u8]) -> Result<bool, WriteError> {
        let enabled = self
            .todoist_settings()?
            .is_some_and(|settings| settings.enabled);
        let next = enabled.then(|| self.asked_at(now_ms())).transpose()?;
        let tx = self.conn()?.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO todoist_credential (id, sealed) VALUES (1, ?1)",
            [sealed],
        )?;
        if let Some(at) = next {
            tx.execute(SET_SETTING, ["todoist_next", &at.to_string()])?;
        }
        tx.commit()?;
        Ok(enabled)
    }

    /// When the next Todoist run is due, in milliseconds since 1970.
    pub fn todoist_next(&self) -> Result<Option<i64>, WriteError> {
        self.readable()?;
        self.setting("todoist_next")?
            .map(|text| text.parse().map_err(|_| WriteError::Storage))
            .transpose()
    }

    pub fn set_todoist_next(&mut self, at: Option<i64>) -> Result<(), WriteError> {
        let c = self.conn()?;
        match at {
            Some(at) => c.execute(SET_SETTING, ["todoist_next", &at.to_string()])?,
            None => c.execute("DELETE FROM settings WHERE name = 'todoist_next'", [])?,
        };
        Ok(())
    }

    /// Make a run due now. The stored time is always a new one, so that a run that ends
    /// does not clear a request made while it ran.
    pub fn ask_todoist(&mut self, now_ms: i64) -> Result<(), WriteError> {
        let at = self.asked_at(now_ms)?;
        self.set_todoist_next(Some(at))
    }

    fn asked_at(&self, now_ms: i64) -> Result<i64, WriteError> {
        let taken = self.todoist_next()? == Some(now_ms);
        Ok(now_ms.saturating_add(i64::from(taken)))
    }

    /// Forget the time `due`, unless another one replaced it.
    pub fn clear_todoist_next(&mut self, due: i64) -> Result<(), WriteError> {
        if self.todoist_next()? == Some(due) {
            self.set_todoist_next(None)?;
        }
        Ok(())
    }

    /// Whether this device still has a live key.
    pub fn device_connected(&self, device: &str) -> Result<bool, WriteError> {
        Ok(keys::device_connected(self.key_table(), device, now_ms())?)
    }

    /// The keys, which no content commit touches: a valid key is not refused for one whose
    /// outcome is unknown.
    pub(crate) fn key_table(&self) -> &Connection {
        &self.db.conn
    }

    /// The database, for what is stored beside the files.
    pub(crate) fn conn(&self) -> Result<&Connection, WriteError> {
        self.readable()?;
        Ok(&self.db.conn)
    }

    /// The config of the working copy, built from `settings` and the agent keys.
    pub fn config(&self) -> Result<Config, WriteError> {
        let c = self.conn()?;
        let settings = keys::settings(c)?;
        let agents = keys::agents(c)?;
        Ok(self.config_for(settings.as_ref(), agents, self.todoist_settings()?)?)
    }

    /// The config these settings would give, so that they can be checked before they are
    /// saved. Owner, time zone and members count only once the first two are set.
    pub(crate) fn config_for(
        &self,
        settings: Option<&Settings>,
        agents: Vec<String>,
        todoist: Option<TodoistSettings>,
    ) -> shards::Result<Config> {
        let (owner, timezone, members) = match settings {
            Some(s) => (s.owner.clone(), s.timezone.clone(), s.members.clone()),
            None => (String::new(), "UTC".to_string(), Vec::new()),
        };
        let collections = keys::unique(std::iter::once(owner).chain(agents).chain(members));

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
            table(vec![("collections", strings(collections))]),
        );
        if let Some(todoist) = todoist {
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

    /// Start changing the working copy in place. Until [`Vault::keep`] commits the change, the
    /// next call under the lock restores it. Returns the config to change it with.
    pub fn begin(&mut self) -> Result<Config, WriteError> {
        let ready = self.prepare();
        // Also after a failure: what the caller writes then is never committed.
        self.stale = true;
        ready?;
        self.config()
    }

    /// Commit what changed since [`Vault::begin`]. A change that cannot be committed is
    /// restored.
    pub fn keep(&mut self) -> Result<(), WriteError> {
        let _ = fs::remove_dir_all(self.working.join(TRASH));
        if self.pending() {
            let _ = self.apply_journal();
        }
        self.commit_step(None::<fn(&Records) -> rusqlite::Result<()>>)
    }

    /// Restore what changed since [`Vault::begin`].
    pub fn discard(&mut self) {
        // A failure leaves the copy marked, so the next call restores it first.
        let _ = self.restore();
    }

    /// Commit whatever the working copy holds, after retrying a pending journal.
    pub fn commit(&mut self) -> Result<(), WriteError> {
        let dirty = self.stale;
        self.prepare()?;
        if dirty {
            // The restore dropped whatever the caller had edited.
            return Err(WriteError::Storage);
        }
        self.commit_step(None::<fn(&Records) -> rusqlite::Result<()>>)
    }

    /// Whether the last commit's outcome cannot be read back.
    pub fn unknown(&self) -> bool {
        self.unknown
    }

    /// The newest revision.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// The head as the database has it. `head` is the last one the listeners were told, which
    /// lags behind a commit whose outcome could not be read back.
    pub fn stored_head(&self) -> Result<u64, WriteError> {
        Ok(db::head(&self.db.conn)?)
    }

    /// Whether every committed write is on the volume.
    pub fn healthy(&self) -> bool {
        !self.stale && !self.unknown && !self.pending()
    }

    pub fn page(&self, since: u64) -> Result<Page, WriteError> {
        if self.stale {
            return Err(WriteError::Storage);
        }
        let read = |path: &str| fs::read_to_string(self.working.join(path)).ok();
        Ok(db::page(&self.db.conn, since, &read)?)
    }

    pub fn stored_memory_head(&self) -> Result<u64, WriteError> {
        Ok(db::memory_head(self.conn()?)?)
    }

    pub fn memory_page(&self, since: u64) -> Result<Page, WriteError> {
        if self.stale {
            return Err(WriteError::Storage);
        }
        let read = |path: &str| fs::read_to_string(self.working.join(path)).ok();
        Ok(db::memory_page(self.conn()?, since, &read)?)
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

    /// Resolve whole-file journal paths to the identities held before and after the edit.
    fn memory_changes(&self, entries: &[Entry]) -> Result<BTreeMap<String, String>, WriteError> {
        if !entries.iter().any(|entry| match entry {
            Entry::Write { path, .. } | Entry::Delete { path } => memory_path(path),
        }) {
            return Ok(BTreeMap::new());
        }
        let before: BTreeMap<_, _> = self
            .memory_paths()?
            .into_iter()
            .map(|(key, path)| (path, key))
            .collect();
        let memories = scan_root(&self.working.join(MEMORY_ROOT), &[])?;
        let after: BTreeMap<_, _> = memories
            .files
            .into_iter()
            .filter_map(|(key, file)| {
                relative_path(&self.working, &file.path).map(|path| (path, key))
            })
            .collect();
        let mut changed = BTreeMap::new();
        for entry in entries {
            let path = match entry {
                Entry::Write { path, .. } | Entry::Delete { path } => path,
            };
            if !memory_path(path) {
                continue;
            }
            if self.memory_withheld.contains(path) {
                return Err(WriteError::Storage);
            }
            refuse_links(&self.working, path)?;
            let key = match entry {
                Entry::Write { body, .. } => {
                    let key = after.get(path).ok_or(WriteError::Storage)?;
                    if before.get(path).is_some_and(|prior| prior != key) {
                        return Err(WriteError::Storage);
                    }
                    // A colliding allocation cannot reuse a deleted canonical identity. Explicit
                    // restore writes the original retained bytes back to their recorded path.
                    if key.starts_with("m-")
                        && self.memory_deleted(key)?
                        && self
                            .tombstone(key)?
                            .is_none_or(|(original, last)| original != *path || last != *body)
                    {
                        return Err(WriteError::Storage);
                    }
                    Some(key)
                }
                Entry::Delete { .. } => {
                    let key = before.get(path);
                    if key.is_some() && !memories.root_present {
                        return Err(WriteError::Storage);
                    }
                    key
                }
            };
            if let Some(key) = key {
                if self.memory_quarantined(key) || memories.blocked.contains(key) {
                    return Err(WriteError::Storage);
                }
                changed.insert(path.clone(), key.clone());
            }
        }
        Ok(changed)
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
        let memory_keys = match self.memory_changes(&entries) {
            Ok(keys) => keys,
            Err(error) => return Err(self.abandon(error)),
        };
        let mut committing = None;
        if let Err(error) = self.transact(&entries, &memory_keys, record, &mut committing) {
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
        memory_keys: &BTreeMap<String, String>,
        record: Option<impl FnOnce(&Records) -> rusqlite::Result<()>>,
        committing: &mut Option<u64>,
    ) -> Result<(), WriteError> {
        let tx = self.db.conn.unchecked_transaction()?;
        let memory_before = db::memory_head(&tx)?;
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
        db::revise_by(
            &tx,
            entries,
            &|path| {
                if memory_path(path) {
                    memory_keys.get(path).cloned()
                } else {
                    db::record_key(path)
                }
            },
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
                memory_before,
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
                    Some(body) => {
                        if path.starts_with("memories/.conflicts/") {
                            let folder = self.volume.join(MEMORY_CONFLICTS);
                            fs::DirBuilder::new()
                                .recursive(true)
                                .mode(0o700)
                                .create(&folder)
                                .map_err(named(&folder))?;
                            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))
                                .map_err(named(&folder))?;
                        }
                        put(&target, body).map_err(named(&target))?;
                    }
                    None => remove_if_there(&target).map_err(named(&target))?,
                }
                sync_parents(&target, &self.volume).map_err(named(&target))?;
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
