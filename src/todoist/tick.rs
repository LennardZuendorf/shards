//! The one background tick: is a sync due, and if so do it.
//!
//! Every interface that keeps Todoist fresh calls [`tick_if_due`]: `shards watch` from its loop,
//! the desktop host from its own thread. The rules live here, not in either caller:
//!
//! - no `[todoist]` section, a linked hub, `background = false` or `interval_secs = 0` is never due, and
//!   touches neither the network nor the status file;
//! - due-ness comes from the shared status file, through [`Schedule::resume`], so a restarted
//!   process honours the interval and failure backoff the last one wrote;
//! - a due tick runs one `sync`; `Busy` (another process holds the sync lock) is an outcome, not
//!   an error, and reschedules without touching the failure streak;
//! - every result is recorded through `status`, so the settings screen's "Last sync" and
//!   "Next sync" describe what actually happened;
//! - the outcome and `next_due` are published in one `status` update, so no reader — the app's
//!   poll, `shards todoist status`, a test — can catch a finished sync with nothing scheduled.

use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use super::schedule::Schedule;
use super::status::{self, Counts, Source};
use super::{client, sync, SyncOptions, SyncOutcome};
use crate::config::Config;
use crate::error::Result;
use crate::timefmt::now_utc;

/// What one call to [`tick_if_due`] came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TickOutcome {
    /// Switched off, or the interval has not elapsed. Nothing was read or written.
    NotDue,
    /// Another process holds the sync lock. Nothing was read or sent.
    Busy,
    /// No token is stored. No sync was attempted; the status says `no_token`.
    NoToken,
    /// One sync ran; the counts are the ones the status file now holds.
    Synced(Counts),
    /// One sync failed as a whole; the reason is in the status file.
    Failed(String),
}

/// Run one tick when the shared schedule says one is due. See the module docs for the rules.
///
/// The host has no memory of its own between calls, so it continues the failure streak the
/// status file holds: a restart resumes the same backoff instead of starting over at 30 s.
pub fn tick_if_due(cfg: &Config, config_path: &Path) -> Result<TickOutcome> {
    tick_if_due_observing(cfg, config_path, |_| {})
}

/// [`tick_if_due`] with one test seam: `before_publish` runs in the tick's own thread immediately
/// before it publishes the run's status — the instant in which a concurrent reader sees what the
/// previous write left. Production callers use [`tick_if_due`], whose callback is a no-op; the
/// `todoist_tick` tests pass a callback that reads the status file there and asserts it is never
/// internally inconsistent.
///
/// A tick publishes one snapshot: the outcome (`last_ok`/`last_error`/`state`/counts) and
/// `next_due` go out in the same `status` update, so the seam runs once per tick.
#[doc(hidden)]
pub fn tick_if_due_observing(
    cfg: &Config,
    config_path: &Path,
    mut before_publish: impl FnMut(&Path),
) -> Result<TickOutcome> {
    let stored = cfg
        .todoist
        .as_ref()
        .map(|_| status::read(cfg.vault()).unwrap_or_default());
    let failures = stored.map_or(0, |s| s.consecutive_failures);
    tick_in_observing(
        cfg,
        config_path,
        Duration::from_secs(1),
        Source::Host,
        failures,
        &mut before_publish,
    )
}

/// [`tick_if_due`] with the schedule's second scaled, the status `source` named, and the failure
/// streak supplied by the caller's own loop.
///
/// `shards watch` passes the streak its in-memory [`Schedule`] holds, exactly as it did before the
/// tick moved into the core: a freshly started watcher begins at 30 schedule seconds, while a
/// long-running one keeps counting, and neither inherits a one-shot CLI command's failures. The
/// host passes the stored count, because it has no loop state of its own. A `unit` of one second
/// is production; scaling only changes how long a schedule second lasts, never a rule.
pub(crate) fn tick_in(
    cfg: &Config,
    config_path: &Path,
    unit: Duration,
    source: Source,
    failures: u32,
) -> Result<TickOutcome> {
    tick_in_observing(cfg, config_path, unit, source, failures, &mut |_| {})
}

fn tick_in_observing(
    cfg: &Config,
    config_path: &Path,
    unit: Duration,
    source: Source,
    failures: u32,
    before_publish: &mut dyn FnMut(&Path),
) -> Result<TickOutcome> {
    let Some(todoist) = cfg.todoist.as_ref() else {
        return Ok(TickOutcome::NotDue);
    };
    // A linked vault's hub does this.
    if cfg.sync.hub.is_some() || !todoist.background || todoist.interval_secs == 0 {
        return Ok(TickOutcome::NotDue);
    }

    let vault = cfg.vault();
    let mut schedule = Schedule::resume(
        todoist.interval_secs,
        todoist.background,
        unit,
        failures,
        scheduled_delay(vault),
    );
    if !schedule.due(Instant::now()) {
        return Ok(TickOutcome::NotDue);
    }

    // No token is not a failure and must not back off: look again at the next interval, so a
    // token saved in the app is picked up without restarting anything.
    if client::token_store(todoist, config_path, vault)
        .get()
        .is_none()
    {
        schedule.record_ok(Instant::now());
        before_publish(vault);
        let _ = status::record_no_token(vault, source, next_due(&schedule));
        return Ok(TickOutcome::NoToken);
    }

    // The tick writes the outcome itself: it holds the schedule, so it publishes the outcome and
    // `next_due` in one update and no reader sees a finished sync with nothing scheduled.
    let result = sync(
        cfg,
        config_path,
        SyncOptions::new(source, false).deferring_outcome(),
    );
    // The sync may have taken a while: schedule from when it ended.
    let ended = Instant::now();
    match result {
        Ok(SyncOutcome::Done(report)) => {
            let counts = report.counts();
            schedule.record_ok(ended);
            before_publish(vault);
            let _ = status::record_ok(vault, source, counts.clone(), next_due(&schedule));
            Ok(TickOutcome::Synced(counts))
        }
        Ok(SyncOutcome::Busy) => {
            schedule.record_busy(ended);
            before_publish(vault);
            let _ = status::record_next_due(vault, next_due(&schedule));
            Ok(TickOutcome::Busy)
        }
        Err(error) => {
            // `sync` deferred the outcome to this caller, so the tick records the failure and
            // the backoff in one update.
            let message = error.to_string();
            schedule.record_err(ended);
            before_publish(vault);
            let _ = status::record_error(vault, source, &message, next_due(&schedule));
            Ok(TickOutcome::Failed(message))
        }
    }
}

/// Time remaining until the persisted next tick. A missing or malformed status is due now.
pub(crate) fn scheduled_delay(vault: &Path) -> Option<Duration> {
    let stored = status::read(vault).ok()?;
    let next = DateTime::parse_from_rfc3339(stored.next_due.as_deref()?).ok()?;
    Some(
        (next.with_timezone(&Utc) - now_utc())
            .to_std()
            .unwrap_or(Duration::ZERO),
    )
}

/// When the next sync is due on the wall clock. The schedule keeps monotonic instants; the status
/// file keeps a UTC time, and a process restart rebuilds the one from the other.
fn next_due(schedule: &Schedule) -> Option<DateTime<Utc>> {
    let at = schedule.next_due()?;
    let left = at.saturating_duration_since(Instant::now());
    chrono::Duration::from_std(left)
        .ok()
        .map(|left| now_utc() + left)
}
