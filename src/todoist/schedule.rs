//! The background-sync scheduler: when is the next sync due.
//!
//! Pure on purpose. Time is passed in as an [`Instant`] and nothing here reads a clock, sleeps or
//! spawns a thread, so every rule is tested without waiting. The callers that run a loop
//! (`shards watch`, the desktop host) only ask [`Schedule::due`], then report the result with
//! `record_ok`, `record_err` or `record_busy`. [`Schedule::resume`] rebuilds the same rules from
//! the persisted status, so a loop that just started honours the one before it.
//!
//! The rules: the first sync is due at start; after a success the next is due one interval later;
//! after a run-level failure the delay is 30 s, doubling to a 900 s cap, and a success resets it;
//! `Busy` (another process holds the sync lock) reschedules one interval later and neither adds
//! nor clears a failure. An interval of 0 or `background = false` is never due.

use std::time::{Duration, Instant};

/// The first retry delay after a failure, in schedule seconds.
const BACKOFF_BASE_SECS: u64 = 30;
/// The longest retry delay, in schedule seconds.
const BACKOFF_CAP_SECS: u64 = 900;

/// When the next sync is due.
#[derive(Clone, Debug)]
pub struct Schedule {
    /// `None` when background sync is off (`interval_secs = 0` or `background = false`).
    interval: Option<Duration>,
    /// What one schedule second lasts. One real second, except in tests.
    unit: Duration,
    failures: u32,
    next_due: Option<Instant>,
}

impl Schedule {
    /// A schedule whose first sync is due at `start`. `interval_secs = 0` or `background =
    /// false` makes it never due.
    pub fn new(interval_secs: u64, background: bool, start: Instant) -> Schedule {
        Schedule::scaled(interval_secs, background, start, Duration::from_secs(1))
    }

    /// Like [`Schedule::new`] with a shorter "second": every delay is scaled by `unit`, so the
    /// ratios (interval, 30 s doubling to 900 s) stay the same. Tests use it to run a real
    /// loop in milliseconds.
    pub fn scaled(
        interval_secs: u64,
        background: bool,
        start: Instant,
        unit: Duration,
    ) -> Schedule {
        let on = background && interval_secs > 0;
        Schedule {
            interval: on.then(|| scale(unit, interval_secs)),
            unit,
            failures: 0,
            next_due: on.then_some(start),
        }
    }

    /// A schedule picked up from the shared status file: `failures` is the stored streak (so the
    /// backoff continues across processes and restarts) and `next_due_in` is how long until the
    /// next sync. `None` means nothing was ever scheduled, so the first sync is due now; an
    /// overdue instant collapses to zero.
    pub fn resume(
        interval_secs: u64,
        background: bool,
        unit: Duration,
        failures: u32,
        next_due_in: Option<Duration>,
    ) -> Schedule {
        let now = Instant::now();
        let mut schedule = Schedule::scaled(interval_secs, background, now, unit);
        schedule.failures = failures;
        if schedule.interval.is_some() {
            schedule.next_due = Some(now + next_due_in.unwrap_or(Duration::ZERO));
        }
        schedule
    }

    /// Whether background sync is switched on at all.
    pub fn enabled(&self) -> bool {
        self.interval.is_some()
    }

    /// Whether a sync is due at `now`. Never when the schedule is off.
    pub fn due(&self, now: Instant) -> bool {
        self.next_due.is_some_and(|at| now >= at)
    }

    /// The consecutive failures recorded since the last success.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// The instant the next sync is due; `None` when the schedule is off.
    pub fn next_due(&self) -> Option<Instant> {
        self.next_due
    }

    /// How long a loop may block at `now`: the time to the next due sync, at most `cap`, and
    /// zero when one is due. An off schedule waits the whole `cap`.
    pub fn wait(&self, now: Instant, cap: Duration) -> Duration {
        match self.next_due {
            Some(at) => at.saturating_duration_since(now).min(cap),
            None => cap,
        }
    }

    /// A sync finished: the next one is due one interval later and the backoff resets.
    pub fn record_ok(&mut self, now: Instant) {
        self.failures = 0;
        self.schedule_after(now, self.interval);
    }

    /// A sync failed as a whole: back off 30 s, doubling to the 900 s cap.
    pub fn record_err(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        let shift = self.failures.saturating_sub(1).min(16);
        let secs = BACKOFF_BASE_SECS
            .saturating_mul(1u64 << shift)
            .min(BACKOFF_CAP_SECS);
        self.schedule_after(now, self.interval.map(|_| scale(self.unit, secs)));
    }

    /// Another process holds the sync lock: try again one interval later, no failure either
    /// way.
    pub fn record_busy(&mut self, now: Instant) {
        self.schedule_after(now, self.interval);
    }

    fn schedule_after(&mut self, now: Instant, delay: Option<Duration>) {
        self.next_due = delay.map(|delay| now + delay);
    }
}

fn scale(unit: Duration, secs: u64) -> Duration {
    unit.saturating_mul(u32::try_from(secs).unwrap_or(u32::MAX))
}
