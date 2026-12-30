//! The shared sync status file and the overlap lock.
//!
//! `<vault>/.shards/todoist/status.json` is written atomically by every non-dry `sync` and read
//! by the CLI, `shards watch` and the desktop app. It holds counters, times and one error line,
//! never the token and never task content. `<vault>/.shards/todoist/sync.lock` keeps two syncs
//! (watch, CLI, UI) from writing the vault at once: an `O_EXCL` lock holding the pid, reclaimed
//! when its pid is dead or its mtime is older than [`LOCK_TTL`]. The status is advisory: a sync
//! never fails because the status file could not be written.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::{Result, ShardsError};
use crate::storage::atomic::atomic_write;
use crate::storage::lock::{self, LockGuard};
use crate::timefmt::{iso_seconds_z, iso_z, now_utc};

pub use crate::storage::lock::LOCK_TTL;

/// The status file name. Reserved: it is never a Todoist task id.
pub const STATUS_FILE: &str = "status.json";
/// The status file's stem, which `base` refuses as a task id (`ids` lists `*.json`).
pub const STATUS_STEM: &str = "status";
const LOCK_FILE: &str = "sync.lock";
/// The longest `last_error` kept, in characters.
const MAX_ERROR_CHARS: usize = 500;
const STALE_RUNNING: &str = "the last sync did not finish (no live sync holds the lock)";

/// Where a sync stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Idle,
    Running,
    Error,
    NoToken,
    Off,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Running => "running",
            State::Error => "error",
            State::NoToken => "no_token",
            State::Off => "off",
        }
    }
}

/// Which process ran the sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Watch,
    Cli,
    Host,
    /// The one sync a `connect` runs after the token is stored.
    Connect,
    /// The hosted hub, for a linked vault.
    Hub,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Watch => "watch",
            Source::Cli => "cli",
            Source::Host => "host",
            Source::Connect => "connect",
            Source::Hub => "hub",
        }
    }
}

/// What the last finished sync did, as counts only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    /// Tasks created or updated from Todoist.
    pub pulled: u32,
    pub pushed: u32,
    pub conflicts: u32,
    pub failed: u32,
}

/// The contents of `status.json`. Times are RFC 3339 `…Z` strings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub state: State,
    pub last_started: Option<String>,
    pub last_ok: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    /// Written by a caller that schedules syncs (`watch`); a one-shot sync leaves it alone.
    pub next_due: Option<String>,
    pub last_report: Option<Counts>,
    #[serde(deserialize_with = "known_source")]
    pub source: Option<Source>,
}

/// The hub writes this file too and can be newer than its reader, so a source this build does
/// not know reads as none instead of making the whole status unreadable.
fn known_source<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Source>, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    Ok(Source::deserialize(value).ok())
}

/// `<vault>/.shards/todoist/status.json`.
pub fn path(vault: &Path) -> PathBuf {
    vault.join(".shards").join("todoist").join(STATUS_FILE)
}

/// `<vault>/.shards/todoist/sync.lock`.
pub fn lock_path(vault: &Path) -> PathBuf {
    vault.join(".shards").join("todoist").join(LOCK_FILE)
}

fn now_string() -> String {
    iso_seconds_z(&now_utc())
}

/// The stored status, or `None` when no sync ever wrote one. A symlink, a read failure and a
/// corrupt file are errors.
fn load(vault: &Path) -> Result<Option<Status>> {
    let file = path(vault);
    match std::fs::symlink_metadata(&file) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ShardsError::validation(format!(
                "{} is a symlink; refusing to read it",
                file.display()
            )))
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let text = std::fs::read_to_string(&file)?;
    let status = serde_json::from_str(&text)
        .map_err(|e| ShardsError::validation(format!("corrupt {}: {e}", file.display())))?;
    Ok(Some(status))
}

/// The status as a reader should see it. No file reads as a default idle status. A `running`
/// status whose start is older than [`LOCK_TTL`], or with no live sync lock, is a crashed or
/// hung sync and reads as `error`; the file itself is not rewritten.
pub fn read(vault: &Path) -> Result<Status> {
    read_at(vault, now_utc())
}

/// Discard run evidence from a server whose storage no longer matches this vault.
pub(crate) fn clear_mirrored(vault: &Path) -> Result<()> {
    if read(vault).is_ok_and(|status| status.source == Some(Source::Hub)) {
        write(vault, &Status::default())?;
    }
    Ok(())
}

/// [`read`] with the clock injected.
pub fn read_at(vault: &Path, now: DateTime<Utc>) -> Result<Status> {
    let mut status = load(vault)?.unwrap_or_default();
    if status.state == State::Running && running_is_stale(vault, &status, now) {
        status.state = State::Error;
        status.last_error = Some(STALE_RUNNING.to_string());
    }
    Ok(status)
}

fn running_is_stale(vault: &Path, status: &Status, now: DateTime<Utc>) -> bool {
    // The hub takes no lock file, and its status reaches laptops, so only its age can tell.
    if status.source != Some(Source::Hub) && !lock_is_live(vault) {
        return true;
    }
    let started = status
        .last_started
        .as_deref()
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok());
    match started {
        Some(at) => {
            let age = now.signed_duration_since(at.with_timezone(&Utc));
            age.to_std().is_ok_and(|age| age > LOCK_TTL)
        }
        None => true,
    }
}

/// Whether a live sync holds the lock: the file exists and is neither aged out nor a dead pid.
fn lock_is_live(vault: &Path) -> bool {
    let file = lock_path(vault);
    file.is_file() && !lock::is_stale(&file)
}

/// Write the status atomically (exclusive sibling temp file, rename). Refuses a symlink.
pub fn write(vault: &Path, status: &Status) -> Result<()> {
    let file = path(vault);
    if let Ok(meta) = std::fs::symlink_metadata(&file) {
        if meta.file_type().is_symlink() {
            return Err(ShardsError::validation(format!(
                "{} is a symlink; refusing to write through it",
                file.display()
            )));
        }
    }
    let text = serde_json::to_string_pretty(status)
        .map_err(|e| ShardsError::validation(format!("cannot encode the sync status: {e}")))?;
    atomic_write(&file, &text)
}

/// Read, change and write the stored status. An unreadable or corrupt file starts again from
/// the default.
fn update(vault: &Path, change: impl FnOnce(&mut Status)) -> Result<()> {
    let mut status = load(vault).ok().flatten().unwrap_or_default();
    change(&mut status);
    write(vault, &status)
}

/// A sync started.
pub fn record_running(vault: &Path, source: Source) -> Result<()> {
    update(vault, |s| {
        s.state = State::Running;
        s.last_started = Some(now_string());
        s.source = Some(source);
    })
}

/// Store the scheduling caller's next sync in the same update as the outcome, so a reader never
/// sees one without the other. `None` leaves the stored instant as it was: a one-shot sync has no
/// schedule to publish.
fn set_next_due(status: &mut Status, due: Option<DateTime<Utc>>) {
    if let Some(at) = due {
        status.next_due = Some(iso_z(&at));
    }
}

/// A sync finished without a run-level failure. `next_due` is the scheduling caller's next sync,
/// written together with the outcome; `None` leaves it alone.
pub fn record_ok(
    vault: &Path,
    source: Source,
    counts: Counts,
    next_due: Option<DateTime<Utc>>,
) -> Result<()> {
    update(vault, |s| {
        s.state = State::Idle;
        s.last_ok = Some(now_string());
        s.last_error = None;
        s.consecutive_failures = 0;
        s.last_report = Some(counts);
        s.source = Some(source);
        set_next_due(s, next_due);
    })
}

/// A sync failed as a whole. `message` must not hold a secret; it is cut to
/// [`MAX_ERROR_CHARS`]. `next_due` is the scheduling caller's retry, written together with the
/// outcome; `None` leaves it alone.
pub fn record_error(
    vault: &Path,
    source: Source,
    message: &str,
    next_due: Option<DateTime<Utc>>,
) -> Result<()> {
    let line: String = message.trim().chars().take(MAX_ERROR_CHARS).collect();
    update(vault, |s| {
        s.state = State::Error;
        s.last_error = Some(line);
        s.consecutive_failures = s.consecutive_failures.saturating_add(1);
        s.source = Some(source);
        set_next_due(s, next_due);
    })
}

/// No token is set, so no sync was attempted. This is not a failure: the counter stays.
/// `next_due` is the scheduling caller's next look, written together with the state; `None`
/// leaves it alone.
pub fn record_no_token(
    vault: &Path,
    source: Source,
    next_due: Option<DateTime<Utc>>,
) -> Result<()> {
    update(vault, |s| {
        s.state = State::NoToken;
        s.last_error = None;
        s.source = Some(source);
        set_next_due(s, next_due);
    })
}

/// Background sync is switched off (`interval_secs = 0` or `background = false`), or the hub's
/// Todoist sync was. Nothing is failing then, so no error stays.
pub fn record_off(vault: &Path, source: Source) -> Result<()> {
    update(vault, |s| {
        s.state = State::Off;
        s.last_error = None;
        s.next_due = None;
        s.source = Some(source);
    })
}

/// A scheduling caller says when it will sync next. Written with sub-second precision: a
/// scheduler that wakes inside a second of its due instant must still see the interval elapsed
/// only once, and a scaled-down test schedule has to survive the round trip.
pub fn record_next_due(vault: &Path, due: Option<DateTime<Utc>>) -> Result<()> {
    update(vault, |s| s.next_due = due.map(|at| iso_z(&at)))
}

/// The held overlap lock. Dropping it releases the lock.
#[derive(Debug)]
pub struct SyncLock {
    guard: LockGuard,
}

impl SyncLock {
    /// Take the lock. `None` means another live sync holds it.
    pub fn acquire(vault: &Path) -> Result<Option<SyncLock>> {
        match lock::acquire(&lock_path(vault)) {
            Ok(guard) => Ok(Some(SyncLock { guard })),
            Err(ShardsError::Lock(_)) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// Touch the lock so its TTL never marks a live, slow sync stale.
    pub fn refresh(&self) {
        lock::touch(self.guard.path());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn vault() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_missing_file_reads_as_a_default_idle_status() {
        let dir = vault();
        let status = read(dir.path()).unwrap();
        assert_eq!(status, Status::default());
        assert_eq!(status.state, State::Idle);
        assert!(!path(dir.path()).exists(), "reading writes nothing");
    }

    #[test]
    fn records_change_one_thing_each_and_keep_the_rest() {
        let dir = vault();
        let v = dir.path();
        record_running(v, Source::Watch).unwrap();
        let running = read(v).unwrap();
        // `running` with no lock reads stale, so check the raw file.
        let raw = load(v).unwrap().unwrap();
        assert_eq!(raw.state, State::Running);
        assert_eq!(raw.source, Some(Source::Watch));
        assert!(raw.last_started.is_some());
        assert_eq!(running.state, State::Error);

        record_error(v, Source::Watch, "boom", None).unwrap();
        record_error(v, Source::Cli, "boom again", None).unwrap();
        let failed = read(v).unwrap();
        assert_eq!(failed.state, State::Error);
        assert_eq!(failed.consecutive_failures, 2);
        assert_eq!(failed.last_error.as_deref(), Some("boom again"));
        assert_eq!(failed.source, Some(Source::Cli));
        assert!(failed.last_ok.is_none());

        record_no_token(v, Source::Watch, None).unwrap();
        let no_token = read(v).unwrap();
        assert_eq!(no_token.state, State::NoToken);
        assert_eq!(
            no_token.consecutive_failures, 2,
            "no token is not a failure"
        );
        assert!(no_token.last_error.is_none());

        let counts = Counts {
            pulled: 3,
            pushed: 2,
            conflicts: 1,
            failed: 0,
        };
        record_ok(v, Source::Host, counts.clone(), None).unwrap();
        let ok = read(v).unwrap();
        assert_eq!(ok.state, State::Idle);
        assert_eq!(ok.consecutive_failures, 0);
        assert_eq!(ok.last_report, Some(counts));
        assert!(ok.last_ok.is_some());
        assert!(ok.last_error.is_none());

        record_error(v, Source::Hub, "boom", None).unwrap();
        record_off(v, Source::Watch).unwrap();
        assert_eq!(read(v).unwrap().state, State::Off);
        assert_eq!(read(v).unwrap().last_error, None, "off is not failing");
        assert!(read(v).unwrap().last_ok.is_some(), "off keeps history");
    }

    #[test]
    fn next_due_is_written_and_cleared_by_the_scheduler() {
        let dir = vault();
        let due = now_utc() + Duration::seconds(300);
        record_next_due(dir.path(), Some(due)).unwrap();
        let stored = read(dir.path()).unwrap().next_due.expect("next_due");
        let back = DateTime::parse_from_rfc3339(&stored)
            .unwrap()
            .with_timezone(&Utc);
        // The file keeps microseconds; the clock has nanoseconds. Anything under 1 µs is the
        // same instant, and the scheduler's interval is never that short.
        let drift = (back - due).num_microseconds().unwrap_or(i64::MAX);
        assert!(
            drift.abs() <= 1,
            "sub-second precision survives the round trip: {stored} vs {due}"
        );
        record_next_due(dir.path(), None).unwrap();
        assert!(read(dir.path()).unwrap().next_due.is_none());
    }

    #[test]
    fn a_long_error_is_cut() {
        let dir = vault();
        record_error(dir.path(), Source::Cli, &"x".repeat(5000), None).unwrap();
        let status = read(dir.path()).unwrap();
        assert_eq!(status.last_error.unwrap().chars().count(), MAX_ERROR_CHARS);
    }

    #[test]
    fn running_is_live_only_with_a_live_lock_and_a_recent_start() {
        let dir = vault();
        let v = dir.path();
        record_running(v, Source::Cli).unwrap();
        assert_eq!(read(v).unwrap().state, State::Error, "no lock");

        let held = SyncLock::acquire(v).unwrap().expect("lock is free");
        assert_eq!(read(v).unwrap().state, State::Running, "live lock, fresh");
        let later = now_utc() + Duration::seconds(LOCK_TTL.as_secs() as i64 + 60);
        assert_eq!(
            read_at(v, later).unwrap().state,
            State::Error,
            "a start older than the TTL"
        );
        drop(held);
        assert_eq!(read(v).unwrap().state, State::Error, "lock released");
    }

    #[test]
    fn a_running_status_with_no_start_time_is_stale() {
        let dir = vault();
        let v = dir.path();
        write(
            v,
            &Status {
                state: State::Running,
                ..Status::default()
            },
        )
        .unwrap();
        let _held = SyncLock::acquire(v).unwrap().expect("lock is free");
        assert_eq!(read(v).unwrap().state, State::Error);
    }

    #[test]
    fn a_running_hub_sync_needs_no_lock_but_still_ages_out() {
        let dir = vault();
        let v = dir.path();
        record_running(v, Source::Hub).unwrap();
        assert_eq!(read(v).unwrap().state, State::Running);
        let later = now_utc() + Duration::seconds(LOCK_TTL.as_secs() as i64 + 60);
        assert_eq!(read_at(v, later).unwrap().state, State::Error);
    }

    #[test]
    fn an_unknown_source_reads_as_none_and_keeps_the_rest() {
        let dir = vault();
        let v = dir.path();
        std::fs::create_dir_all(v.join(".shards/todoist")).unwrap();
        std::fs::write(path(v), r#"{"state":"off","source":"satellite"}"#).unwrap();
        let status = read(v).unwrap();
        assert_eq!((status.state, status.source), (State::Off, None));
    }

    #[test]
    fn the_lock_is_exclusive_and_released_on_drop() {
        let dir = vault();
        let v = dir.path();
        let first = SyncLock::acquire(v).unwrap();
        assert!(first.is_some());
        assert!(SyncLock::acquire(v).unwrap().is_none(), "second is busy");
        assert!(lock_path(v).is_file());
        drop(first);
        assert!(!lock_path(v).exists());
        assert!(SyncLock::acquire(v).unwrap().is_some());
    }

    #[test]
    fn refresh_moves_the_lock_mtime_forward() {
        let dir = vault();
        let v = dir.path();
        let held = SyncLock::acquire(v).unwrap().unwrap();
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(lock_path(v))
            .unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        file.set_modified(old).unwrap();
        assert!(lock::is_stale(&lock_path(v)), "aged past the TTL");
        held.refresh();
        assert!(!lock::is_stale(&lock_path(v)), "refresh keeps it live");
    }

    #[test]
    fn a_write_leaves_only_the_file_and_is_valid_json() {
        let dir = vault();
        let v = dir.path();
        record_ok(v, Source::Cli, Counts::default(), None).unwrap();
        let names: Vec<String> = std::fs::read_dir(v.join(".shards/todoist"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["status.json".to_string()], "no temp file left");
        let text = std::fs::read_to_string(path(v)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["state"], "idle");
        assert_eq!(value["source"], "cli");
    }

    #[test]
    fn a_symlinked_status_file_is_refused_both_ways() {
        let dir = vault();
        let v = dir.path();
        std::fs::create_dir_all(v.join(".shards/todoist")).unwrap();
        let target = v.join("elsewhere.json");
        std::fs::write(&target, "{}").unwrap();
        std::os::unix::fs::symlink(&target, path(v)).unwrap();
        assert!(read(v).is_err());
        assert!(write(v, &Status::default()).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{}");
    }

    #[test]
    fn a_corrupt_file_is_an_error_to_read_and_replaced_by_an_update() {
        let dir = vault();
        let v = dir.path();
        std::fs::create_dir_all(v.join(".shards/todoist")).unwrap();
        std::fs::write(path(v), "{nope").unwrap();
        let err = read(v).unwrap_err();
        assert!(err.to_string().contains("status.json"), "{err}");
        record_ok(v, Source::Cli, Counts::default(), None).unwrap();
        assert_eq!(read(v).unwrap().state, State::Idle);
    }

    #[test]
    fn unknown_keys_and_missing_keys_both_load() {
        let dir = vault();
        let v = dir.path();
        std::fs::create_dir_all(v.join(".shards/todoist")).unwrap();
        std::fs::write(path(v), r#"{"state":"off","future":1}"#).unwrap();
        assert_eq!(read(v).unwrap().state, State::Off);
    }
}
