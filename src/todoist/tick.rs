//! The one background tick: is a sync due, and if so do it.
//!
//! Every interface that keeps Todoist fresh calls [`tick_if_due`]: `shards watch` from its loop,
//! the desktop host from its own thread. The rules live here, not in either caller:
//!
//! - no `[todoist]` section, `background = false` or `interval_secs = 0` is never due, and
//!   touches neither the network nor the status file;
//! - due-ness comes from the shared status file, through [`Schedule::resume`], so a restarted
//!   process honours the interval and failure backoff the last one wrote;
//! - a due tick runs one `sync`; `Busy` (another process holds the sync lock) is an outcome, not
//!   an error, and reschedules without touching the failure streak;
//! - every result is recorded through `status`, so the settings screen's "Last sync" and
//!   "Next sync" describe what actually happened.

use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use super::schedule::Schedule;
use super::status::{self, Counts, Source, State};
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
pub fn tick_if_due(cfg: &Config, config_path: &Path) -> Result<TickOutcome> {
    tick_in(cfg, config_path, Duration::from_secs(1), Source::Host)
}

/// [`tick_if_due`] with the schedule's second scaled and the status `source` named by the caller.
/// `shards watch` uses both: its test seam scales the clock, and the status file must keep saying
/// `watch`, not `host`. Production host callers use [`tick_if_due`].
pub(crate) fn tick_in(
    cfg: &Config,
    config_path: &Path,
    unit: Duration,
    source: Source,
) -> Result<TickOutcome> {
    let Some(todoist) = cfg.todoist.as_ref() else {
        return Ok(TickOutcome::NotDue);
    };
    if !todoist.background || todoist.interval_secs == 0 {
        return Ok(TickOutcome::NotDue);
    }

    let vault = cfg.vault();
    // The status is advisory (a corrupt file reads as a default), so a bad file cannot wedge the
    // loop. A missing one is a never-synced vault: due now.
    let stored = status::read(vault).unwrap_or_default();
    let next_due_in = stored
        .next_due
        .as_deref()
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|at| {
            (at.with_timezone(&Utc) - now_utc())
                .to_std()
                .unwrap_or(Duration::ZERO)
        });
    let mut schedule = Schedule::resume(
        todoist.interval_secs,
        todoist.background,
        unit,
        stored.consecutive_failures,
        next_due_in,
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
        let _ = status::record_no_token(vault, source);
        schedule.record_ok(Instant::now());
        publish_next_due(vault, &schedule);
        return Ok(TickOutcome::NoToken);
    }

    let result = sync(cfg, config_path, SyncOptions::new(source, false));
    // The sync may have taken a while: schedule from when it ended.
    let ended = Instant::now();
    match result {
        Ok(SyncOutcome::Done(report)) => {
            let counts = report.counts();
            schedule.record_ok(ended);
            publish_next_due(vault, &schedule);
            Ok(TickOutcome::Synced(counts))
        }
        Ok(SyncOutcome::Busy) => {
            schedule.record_busy(ended);
            publish_next_due(vault, &schedule);
            Ok(TickOutcome::Busy)
        }
        Err(error) => {
            // `sync` records a run-level failure itself (it wrote `running` first); only a
            // failure it never reached, such as losing the lock, needs recording here.
            let after = status::read(vault).unwrap_or_default();
            let recorded = after.state == State::Error && after.last_started != stored.last_started;
            let message = error.to_string();
            if !recorded {
                let _ = status::record_error(vault, source, &message);
            }
            schedule.record_err(ended);
            publish_next_due(vault, &schedule);
            Ok(TickOutcome::Failed(message))
        }
    }
}

/// Write when the next sync is due, for `todoist status` and the app. Advisory: a write failure
/// changes nothing.
fn publish_next_due(vault: &Path, schedule: &Schedule) {
    let due = schedule.next_due().and_then(|at| {
        let left = at.saturating_duration_since(Instant::now());
        chrono::Duration::from_std(left)
            .ok()
            .map(|left| now_utc() + left)
    });
    let _ = status::record_next_due(vault, due);
}
