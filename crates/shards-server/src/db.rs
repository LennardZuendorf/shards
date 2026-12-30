//! The hub's SQLite bookkeeping: which vault files sync, the revision each record has, and the
//! text of deleted ones.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};
use shards::sync::record::Key;
use shards::sync::Record;

/// How long a deleted record's text and a request's verdicts are kept.
pub const KEPT_MS: i64 = 30 * 86_400_000;
const PAGE_RECORDS: usize = 500;
const PAGE_BYTES: usize = 2 * 1024 * 1024;
const VERSION: i64 = 3;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tokens (
  id TEXT PRIMARY KEY, hash TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, agent TEXT NOT NULL, scopes TEXT NOT NULL,
  created INTEGER NOT NULL, expires INTEGER, revoked INTEGER
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS requests (device TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL, results TEXT NOT NULL, PRIMARY KEY (device, id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS memory_replacements (
 agent TEXT NOT NULL, actor TEXT NOT NULL, reference TEXT NOT NULL, created TEXT NOT NULL,
 PRIMARY KEY(agent,actor,reference)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS adoption_progress (
 agent TEXT NOT NULL, actor TEXT NOT NULL, reference TEXT NOT NULL, committed INTEGER NOT NULL,
 PRIMARY KEY(agent,actor,reference)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS forward_verdicts (
 agent TEXT NOT NULL, actor TEXT NOT NULL, reference TEXT NOT NULL, digest TEXT NOT NULL,
 status TEXT NOT NULL, PRIMARY KEY(agent,actor,reference)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS requests_at ON requests (at);
CREATE TABLE IF NOT EXISTS records (key TEXT PRIMARY KEY, rev INTEGER NOT NULL, path TEXT NOT NULL, hash TEXT, last BLOB, deleted_at INTEGER) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS records_kept ON records (deleted_at) WHERE last IS NOT NULL;
CREATE TABLE IF NOT EXISTS journal (seq INTEGER PRIMARY KEY, path TEXT NOT NULL, body BLOB);
CREATE TABLE IF NOT EXISTS todoist_credential (
  id INTEGER PRIMARY KEY CHECK (id = 1), sealed BLOB NOT NULL
);
INSERT OR IGNORE INTO settings (name, value) VALUES ('epoch', lower(hex(randomblob(16))));
";

pub struct Db {
    pub conn: Connection,
}

#[derive(Debug)]
pub enum DbError {
    /// The database was written by a newer version, with this `user_version`.
    Newer(i64),
    Sqlite(rusqlite::Error),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Newer(version) => write!(
                f,
                "the database has schema version {version}; this server knows up to {VERSION}"
            ),
            DbError::Sqlite(error) => write!(f, "database: {error}"),
        }
    }
}

impl std::error::Error for DbError {}

impl From<rusqlite::Error> for DbError {
    fn from(error: rusqlite::Error) -> Self {
        DbError::Sqlite(error)
    }
}

impl Db {
    /// Open or create the database file and bring it to the current schema.
    pub fn open(path: &Path) -> Result<Db, DbError> {
        let mut conn = Connection::open(path)?;
        // Before anything that writes: a newer database stays as it is.
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > VERSION {
            return Err(DbError::Newer(version));
        }
        // A rollback journal keeps one file on disk between transactions. EXTRA also syncs the
        // folder, so a power loss cannot undo an acknowledged commit.
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "synchronous", "EXTRA")?;
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        // Both the unified MCP schema and the Todoist credential branch used version 2.
        // The MCP columns and index were added in a single transaction.
        let has_memory_column: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('records') WHERE name = 'memory')",
            [],
            |row| row.get(0),
        )?;
        if !has_memory_column {
            tx.execute_batch(
                "ALTER TABLE records ADD COLUMN memory INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE records ADD COLUMN quarantined INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE tokens ADD COLUMN profile TEXT;
                 DROP INDEX IF EXISTS records_rev;
                 CREATE INDEX records_stream_rev ON records (memory, rev);",
            )?;
        }
        tx.pragma_update(None, "user_version", VERSION)?;
        tx.commit()?;
        Ok(Db { conn })
    }
}

/// One file change of a commit.
pub enum Entry {
    Write { path: String, body: Vec<u8> },
    Delete { path: String },
}

/// The record a vault file belongs to, or `None` for a file that does not sync.
pub fn record_key(path: &str) -> Option<String> {
    let task = path
        .strip_prefix("tasks/open/")
        .or_else(|| path.strip_prefix("tasks/done/"));
    let key = if let Some(file) = task {
        let id = file.strip_suffix(".md")?;
        // Only a task id: `conflict/x.md.md` here must not pass as another kind of key.
        id.starts_with("t-").then(|| id.to_string())?
    } else if let Some(name) = path.strip_prefix("tasks/.conflicts/") {
        format!("conflict/{name}")
    } else if let Some(name) = path.strip_prefix("memories/.conflicts/") {
        format!("memory-conflict/{name}")
    } else if let Some(rel) = path.strip_prefix("memories/") {
        if rel
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'))
        {
            return None;
        }
        let id = rel.rsplit('/').next()?.strip_suffix(".md")?;
        id.starts_with("m-").then(|| id.to_string())?
    } else {
        let stem = path
            .strip_prefix(".shards/todoist/")?
            .strip_suffix(".json")?;
        format!("todoist/{stem}")
    };
    Key::parse(&key).map(|_| key)
}

/// Where a record's file can be. A task moves between folders and stays one record.
pub fn record_paths(key: &str) -> Vec<String> {
    match Key::parse(key) {
        Some(Key::Conflict(name)) => vec![format!("tasks/.conflicts/{name}")],
        Some(Key::Todoist(stem)) => vec![format!(".shards/todoist/{stem}.json")],
        Some(Key::MemoryConflict(name)) => vec![format!("memories/.conflicts/{name}")],
        Some(Key::Memory(_)) => vec![format!("memories/{key}.md")],
        Some(Key::Task(_)) => vec![
            format!("tasks/open/{key}.md"),
            format!("tasks/done/{key}.md"),
        ],
        None => Vec::new(),
    }
}

pub(crate) fn is_memory(key: &str) -> bool {
    key.starts_with("m-") || key.starts_with("memory-conflict/")
}

/// The content hash that `records.hash` holds for a live record.
pub fn content_hash(body: &[u8]) -> String {
    format!("{:x}", Sha256::digest(body))
}

/// The newest task-stream revision, 0 before the first one.
pub fn head(c: &Connection) -> rusqlite::Result<u64> {
    stream_head(c, false)
}

pub fn memory_head(c: &Connection) -> rusqlite::Result<u64> {
    stream_head(c, true)
}

fn stream_head(c: &Connection, memory: bool) -> rusqlite::Result<u64> {
    let rev: i64 = c.query_row(
        "SELECT COALESCE(MAX(rev), 0) FROM records WHERE memory = ?1",
        [memory],
        |row| row.get(0),
    )?;
    Ok(rev.unsigned_abs())
}

/// Give every record behind these file changes the next revision. Call it inside the commit
/// transaction. `exists` looks at the vault as it is after the change, `old_text` at the text a
/// file had before it. Returns whether anything was revised.
pub fn revise(
    tx: &Transaction<'_>,
    entries: &[Entry],
    exists: &dyn Fn(&str) -> bool,
    old_text: &dyn Fn(&str) -> Option<Vec<u8>>,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    revise_by(tx, entries, &record_key, exists, old_text, now_ms)
}

pub(crate) fn revise_by(
    tx: &Transaction<'_>,
    entries: &[Entry],
    key_at: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&str) -> bool,
    old_text: &dyn Fn(&str) -> Option<Vec<u8>>,
    now_ms: i64,
) -> rusqlite::Result<bool> {
    #[derive(Default)]
    struct Changed<'a> {
        written: Option<(&'a str, &'a [u8])>,
        removed: Option<&'a str>,
    }
    // Writes first, so a batch gets its revisions in the order of the batch: writes, then deletes.
    let writes = entries.iter().filter_map(|entry| match entry {
        Entry::Write { path, body } => Some((path.as_str(), Some(body.as_slice()))),
        Entry::Delete { .. } => None,
    });
    let deletes = entries.iter().filter_map(|entry| match entry {
        Entry::Delete { path } => Some((path.as_str(), None)),
        Entry::Write { .. } => None,
    });
    let mut changed: Vec<(String, Changed)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (path, body) in writes.chain(deletes) {
        let Some(key) = key_at(path) else {
            continue;
        };
        let at = *seen.entry(key.clone()).or_insert_with(|| {
            changed.push((key, Changed::default()));
            changed.len() - 1
        });
        if let Some((_, change)) = changed.get_mut(at) {
            match body {
                Some(body) => change.written = Some((path, body)),
                None => change.removed = Some(path),
            }
        }
    }

    let mut task_rev = head(tx)?;
    let mut memory_rev = memory_head(tx)?;
    let mut live = tx.prepare(
        "INSERT OR REPLACE INTO records (key, rev, path, hash, memory) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut gone = tx.prepare(
        "INSERT OR REPLACE INTO records (key, rev, path, last, deleted_at, memory)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for (key, change) in &changed {
        let memory = is_memory(key);
        let rev = if memory {
            &mut memory_rev
        } else {
            &mut task_rev
        };
        *rev += 1;
        let number = rev.cast_signed();
        if let Some((path, body)) = change.written {
            live.execute(params![key, number, path, content_hash(body), memory])?;
        } else if let Some(path) = record_paths(key)
            .into_iter()
            .find(|path| !memory && exists(path))
        {
            let hash = old_text(&path).map(|body| content_hash(&body));
            live.execute(params![key, number, path, hash, memory])?;
        } else if let Some(path) = change.removed {
            gone.execute(params![key, number, path, old_text(path), now_ms, memory])?;
        }
    }
    tx.execute(
        "UPDATE records SET last = NULL WHERE last IS NOT NULL AND deleted_at <= ?1",
        [now_ms - KEPT_MS],
    )?;
    Ok(!changed.is_empty())
}

/// Give a record a new revision when the hub holds another text than the one a laptop sent and
/// the change did not already revise it, so that the laptop hears what the hub kept. `stored` is
/// the text after the change, `before` the head before it.
pub fn restate(
    tx: &Transaction<'_>,
    key: &str,
    sent: Option<&str>,
    stored: Option<&str>,
    before: u64,
) -> rusqlite::Result<bool> {
    let rev: Option<i64> = tx
        .query_row("SELECT rev FROM records WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    if rev.is_none_or(|rev| rev.unsigned_abs() > before) || sent == stored {
        return Ok(false);
    }
    tx.execute(
        "UPDATE records SET rev = ?1 WHERE key = ?2",
        params![(stream_head(tx, is_memory(key))? + 1).cast_signed(), key],
    )?;
    Ok(true)
}

/// Whether the hub accepted a deletion, even after its restorable bytes expired.
pub fn deleted(c: &Connection, key: &str) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE key = ?1 AND deleted_at IS NOT NULL)",
        [key],
        |row| row.get(0),
    )
}

/// The path and last text of a deleted record, while the text is kept.
pub fn tombstone(
    c: &Connection,
    key: &str,
    now_ms: i64,
) -> rusqlite::Result<Option<(String, Vec<u8>)>> {
    c.query_row(
        "SELECT path, last FROM records WHERE key = ?1 AND last IS NOT NULL AND deleted_at > ?2",
        params![key, now_ms - KEPT_MS],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

/// One reply's worth of records.
#[derive(Debug)]
pub struct Page {
    /// Where the next page starts: the last record's revision, or the head when this is the end.
    pub rev: u64,
    pub records: Vec<Record>,
    pub more: bool,
}

/// The records after `since`, oldest revision first, as many as one reply may carry. `read` gives
/// the text of a live record's file; a live record it cannot give is left out, because a record
/// without text means a delete.
pub fn page(
    c: &Connection,
    since: u64,
    read: &dyn Fn(&str) -> Option<String>,
) -> rusqlite::Result<Page> {
    stream_page(c, false, since, read)
}

pub fn memory_page(
    c: &Connection,
    since: u64,
    read: &dyn Fn(&str) -> Option<String>,
) -> rusqlite::Result<Page> {
    stream_page(c, true, since, read)
}

fn stream_page(
    c: &Connection,
    memory: bool,
    since: u64,
    read: &dyn Fn(&str) -> Option<String>,
) -> rusqlite::Result<Page> {
    // No LIMIT: records that are left out must not shorten a page. Rows are read one at a time.
    let mut query = c.prepare(
        "SELECT key, rev, path, deleted_at IS NOT NULL FROM records
         WHERE memory = ?1 AND rev > ?2 AND quarantined = 0 ORDER BY rev",
    )?;
    let mut rows = query.query(params![memory, i64::try_from(since).unwrap_or(i64::MAX)])?;
    let mut records: Vec<Record> = Vec::new();
    let mut bytes = 0;
    let mut more = false;
    while let Some(row) = rows.next()? {
        let path: String = row.get(2)?;
        let text = if row.get(3)? {
            None
        } else {
            match read(&path) {
                Some(text) => Some(text),
                None => continue,
            }
        };
        let record = Record {
            key: row.get(0)?,
            rev: row.get::<_, i64>(1)?.unsigned_abs(),
            text,
        };
        // A struct of strings and a number always serializes.
        bytes += serde_json::to_vec(&record).map_or(0, |json| json.len());
        // One record always fits, or a large one would stop the sync for good.
        if records.len() == PAGE_RECORDS || (!records.is_empty() && bytes > PAGE_BYTES) {
            more = true;
            break;
        }
        records.push(record);
    }
    let rev = match records.last() {
        Some(last) if more => last.rev,
        _ => stream_head(c, memory)?,
    };
    Ok(Page { rev, records, more })
}
