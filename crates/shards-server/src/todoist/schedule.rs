//! The one task that starts Todoist runs. The next time is in `settings`, so it survives a
//! restart, and a run that was missed starts once. The status file is never asked.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::watch;

use super::{cause, run};
use crate::hub::{Hub, Vault, WriteError};

/// The shortest time between two repeated runs.
const MIN_INTERVAL_SECS: u64 = 60;

/// How long it waits before it reads the stored time again, also without a wake.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

enum Step {
    Run {
        due: i64,
        next: Option<DateTime<Utc>>,
    },
    Wait(Duration),
}

/// Start each run when it is due, until `stop` changes. A run in progress ends first.
pub(crate) async fn schedule(hub: Arc<Hub>, mut stop: watch::Receiver<()>) {
    // The run with no repeat that already started. A failed clear must not start it again.
    let mut started = None;
    while matches!(stop.has_changed(), Ok(false)) {
        let wait = match take(&hub, started).await {
            Ok(Step::Run { due, next }) => {
                let running = hub.clone();
                let done = tokio::task::spawn_blocking(move || run(&running, next)).await;
                // A run that panics is not started again.
                let finished = done.unwrap_or_else(|_| {
                    eprintln!("shards-server: the Todoist run failed");
                    true
                });
                if next.is_some() {
                    continue;
                }
                if finished {
                    started = Some(due);
                    let cleared = hub.vault().lock_owned().await.clear_todoist_next(due);
                    if let Err(error) = cleared {
                        report(&error);
                    }
                    continue;
                }
                // The time stays, so that the run is tried again.
                LONGEST_WAIT
            }
            Ok(Step::Wait(wait)) => wait,
            Err(error) => {
                report(&error);
                LONGEST_WAIT
            }
        };
        tokio::select! {
            _ = stop.changed() => return,
            () = hub.todoist_wake().notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
    }
}

fn report(error: &WriteError) {
    let cause = cause(error);
    eprintln!("shards-server: cannot schedule Todoist: {cause}");
}

async fn take(hub: &Hub, started: Option<i64>) -> Result<Step, WriteError> {
    step(&mut *hub.vault().lock_owned().await, started)
}

/// What to do now. A repeated run has its next time stored before it starts. A run with no
/// repeat keeps its time until it ends, so that a restart in between starts it again.
fn step(vault: &mut Vault, started: Option<i64>) -> Result<Step, WriteError> {
    let Some(due) = vault.todoist_next()? else {
        return Ok(Step::Wait(LONGEST_WAIT));
    };
    if started == Some(due) {
        vault.clear_todoist_next(due)?;
        return Ok(Step::Wait(LONGEST_WAIT));
    }
    let now = Utc::now().timestamp_millis();
    if due > now {
        let left = Duration::from_millis(due.abs_diff(now));
        return Ok(Step::Wait(left.min(LONGEST_WAIT)));
    }
    let settings = vault.todoist_settings()?;
    let Some(settings) = settings.filter(|settings| settings.enabled) else {
        vault.set_todoist_next(None)?;
        return Ok(Step::Wait(LONGEST_WAIT));
    };
    if settings.interval_secs == 0 {
        return Ok(Step::Run { due, next: None });
    }
    let interval = settings.interval_secs.max(MIN_INTERVAL_SECS);
    let interval = i64::try_from(interval.saturating_mul(1000)).unwrap_or(i64::MAX);
    let next = now.saturating_add(interval);
    vault.set_todoist_next(Some(next))?;
    let next = DateTime::from_timestamp_millis(next);
    Ok(Step::Run { due, next })
}
