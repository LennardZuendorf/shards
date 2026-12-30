//! The Todoist run on the hub. The run holds the vault while the core works on the files, and
//! lets it go for every request: it commits, unlocks, sends and takes the lock again.
//!
//! A step is on the volume before its request is sent. A stop is final: every later request is
//! refused, and what was not committed is restored.

mod credential;
mod routes;
mod schedule;

use std::cell::RefCell;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use shards::todoist::status::{self, Source};
use shards::todoist::{sync_with, Exchange, ExchangeReply, SyncOptions, SyncOutcome};

use crate::hub::{Hub, SharedVault, Vault, WriteError};

pub(crate) use credential::route as credential;
pub(crate) use routes::routes;
pub(crate) use schedule::schedule;

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;
const RETRIES: u32 = 3;
const MAX_RETRY_AFTER_SECS: u64 = 30;
const FIRST_BACKOFF_MS: u64 = 250;

/// The run's hold on the vault. It is empty while a request is out.
type Turn = Rc<RefCell<Option<tokio::sync::OwnedMutexGuard<Vault>>>>;

/// Why a run sends nothing more.
#[derive(Clone)]
enum Stop {
    SwitchedOff,
    Failed(String),
    Closing,
}

impl Stop {
    fn reason(&self) -> &str {
        match self {
            Stop::SwitchedOff => "Todoist was switched off",
            Stop::Failed(reason) => reason,
            Stop::Closing => "the server is stopping",
        }
    }
}

/// How the run ended.
enum Outcome {
    Synced(shards::Result<SyncOutcome>),
    Stopped(Stop),
}

/// Sync once with Todoist, if it is switched on. `next_due` is when the caller runs it again.
/// Runs never overlap: a second one waits. It blocks, so call it from a blocking thread.
/// False when the run is still owed: the vault failed before it began, or the server stopped.
pub fn run(hub: &Hub, next_due: Option<DateTime<Utc>>) -> bool {
    let _only = hub.todoist_turn().blocking_lock();
    let shared = hub.vault();
    let mut vault = shared.clone().blocking_lock_owned();
    match enabled(&vault) {
        Ok(true) => {}
        Ok(false) => return true,
        Err(error) => return cannot_run(&error),
    }
    let token = match credential::token(hub, &vault) {
        Ok(Some(token)) => token,
        Ok(None) => {
            let missing = "Todoist: set TODOIST_TOKEN or save a credential on the hub".into();
            record(&mut vault, Some(Outcome::failed(missing)), next_due);
            return true;
        }
        Err(()) => {
            let unavailable = "Todoist: the hub cannot read its managed credential".into();
            record(&mut vault, Some(Outcome::failed(unavailable)), next_due);
            return true;
        }
    };
    let config = match vault.begin() {
        Ok(config) => config,
        Err(error) => return cannot_run(&error),
    };

    let turn: Turn = Rc::new(RefCell::new(Some(vault)));
    let stopped = Rc::new(RefCell::new(None));
    let exchange = HubExchange {
        shared,
        turn: turn.clone(),
        stopped: stopped.clone(),
        base: hub.env().todoist_url.clone(),
        token,
        agent: agent(),
        stopping: hub.stopping(),
    };
    let options = SyncOptions::new(Source::Hub, false).deferring_outcome();
    let result = sync_with(&config, Path::new(""), options, Box::new(exchange));

    // Every exchange puts the guard back before it returns.
    let Some(mut vault) = turn.borrow_mut().take() else {
        return true;
    };
    // The core records a task's failure and goes on, so `result` alone does not show a stop.
    let stop = match stopped.borrow_mut().take() {
        Some(stop) => {
            vault.discard();
            Some(stop)
        }
        None => vault
            .keep()
            .err()
            .map(|error| Stop::Failed(cause(&error).into())),
    };
    let finished = !matches!(stop, Some(Stop::Closing));
    let off = matches!(stop, Some(Stop::SwitchedOff)) || matches!(enabled(&vault), Ok(false));
    // Switched off is no failure, so it records no reason.
    let outcome = (!off).then(|| stop.map_or(Outcome::Synced(result), Outcome::Stopped));
    record(&mut vault, outcome, next_due);
    finished
}

fn cannot_run(error: &WriteError) -> bool {
    eprintln!("shards-server: Todoist cannot run: {}", cause(error));
    false
}

impl Outcome {
    fn failed(message: String) -> Outcome {
        Outcome::Synced(Err(shards::ShardsError::Validation(message)))
    }
}

fn enabled(vault: &Vault) -> Result<bool, WriteError> {
    let settings = vault.todoist_settings()?;
    Ok(settings.is_some_and(|settings| settings.enabled))
}

fn cause(error: &WriteError) -> &'static str {
    match error {
        WriteError::Full => "the vault is full",
        WriteError::DiskFull => "the disk is full",
        _ => "the vault could not be written",
    }
}

/// Write how the run ended and when the next one is, in one commit. No outcome means Todoist
/// is off.
fn record(vault: &mut Vault, outcome: Option<Outcome>, next_due: Option<DateTime<Utc>>) {
    let written = vault.write(
        |config| {
            let path = config.vault();
            // A recorded `None` keeps the stored time, so a run with no repeat clears it.
            if next_due.is_none() {
                status::record_next_due(path, None)?;
            }
            match outcome {
                None => status::record_off(path, Source::Hub),
                Some(Outcome::Stopped(stop)) => {
                    let message = format!(
                        "Todoist: the run stopped early ({}); the next run continues",
                        stop.reason()
                    );
                    status::record_error(path, Source::Hub, &message, next_due)
                }
                Some(Outcome::Synced(Ok(SyncOutcome::Done(report)))) => {
                    status::record_ok(path, Source::Hub, report.counts(), next_due)
                }
                Some(Outcome::Synced(Ok(SyncOutcome::Busy))) => {
                    let message = "todoist: a sync is running";
                    status::record_error(path, Source::Hub, message, next_due)
                }
                Some(Outcome::Synced(Err(error))) => {
                    status::record_error(path, Source::Hub, &error.to_string(), next_due)
                }
            }
        },
        None,
    );
    if let Err(error) = written {
        let cause = cause(&error);
        eprintln!("shards-server: cannot record the Todoist status: {cause}");
    }
}

struct HubExchange {
    shared: SharedVault,
    turn: Turn,
    stopped: Rc<RefCell<Option<Stop>>>,
    base: String,
    token: String,
    agent: ureq::Agent,
    stopping: Arc<AtomicBool>,
}

impl HubExchange {
    /// Commit what the run changed and let the vault go. On a stop it stays held.
    fn release(&self) -> Result<(), Stop> {
        let mut turn = self.turn.borrow_mut();
        if let Some(vault) = turn.as_mut() {
            let failed = |error: WriteError| Stop::Failed(cause(&error).into());
            vault.keep().map_err(failed)?;
            // A commit the volume does not hold yet must not be followed by a request.
            if !vault.healthy() {
                return Err(failed(WriteError::Unavailable));
            }
            // Checked only here: a request already sent always gets its reply recorded.
            if !enabled(vault).map_err(failed)? {
                return Err(Stop::SwitchedOff);
            }
            // After the commit, so that the reply to the last request is kept.
            if self.stopping.load(Ordering::SeqCst) {
                return Err(Stop::Closing);
            }
        }
        *turn = None;
        Ok(())
    }

    fn stop(&self, stop: Stop) -> String {
        let reason = stop.reason().to_string();
        self.stopped.borrow_mut().get_or_insert(stop);
        reason
    }
}

impl Exchange for HubExchange {
    fn exchange(&self, path: &str, payload: Option<&str>) -> Result<ExchangeReply, String> {
        if let Some(stop) = self.stopped.borrow().as_ref() {
            return Err(stop.reason().to_string());
        }
        // `release` leaves the changes to restore, so it takes a new hold to go on.
        self.release().map_err(|stop| self.stop(stop))?;
        let sent = send(
            &self.agent,
            &self.base,
            &self.token,
            path,
            payload,
            &self.stopping,
        );
        let mut vault = self.shared.clone().blocking_lock_owned();
        if let Err(error) = vault.begin() {
            self.stop(Stop::Failed(cause(&error).into()));
        }
        *self.turn.borrow_mut() = Some(vault);
        sent.map_err(|reason| {
            let stopping = self.stopping.load(Ordering::SeqCst);
            self.stop(if stopping {
                Stop::Closing
            } else {
                Stop::Failed(reason)
            })
        })
    }

    /// `send` retries itself, so that the vault is not held while it waits.
    fn retries(&self) -> u32 {
        0
    }
}

/// No redirects, so the token goes to the configured host only.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
}

/// One request, sent again while Todoist answers 429.
fn send(
    agent: &ureq::Agent,
    base: &str,
    token: &str,
    path: &str,
    payload: Option<&str>,
    stopping: &AtomicBool,
) -> Result<ExchangeReply, String> {
    if !path.starts_with("/api/") {
        return Err("refused a request outside /api/".into());
    }
    let url = format!("{base}{path}");
    let bearer = format!("Bearer {token}");
    let mut attempt = 0;
    loop {
        let sent = match payload {
            Some(body) => agent
                .post(&url)
                .header("Authorization", &bearer)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .send(body),
            None => agent
                .get(&url)
                .header("Authorization", &bearer)
                .header("Accept", "application/json")
                .call(),
        };
        let mut response = sent.map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let retry_after_secs = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        if status == 429 && attempt < RETRIES {
            let wait = retry_after_secs
                .map_or(Duration::from_millis(FIRST_BACKOFF_MS << attempt), |secs| {
                    Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS))
                });
            pause(wait, stopping)?;
            attempt += 1;
            continue;
        }
        let body = if response.status().is_success() {
            let mut bytes = Vec::new();
            let limit = MAX_REPLY_BYTES as u64 + 1;
            let mut reader = response.body_mut().as_reader().take(limit);
            reader
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            if bytes.len() > MAX_REPLY_BYTES {
                return Err("the reply is over 8 MiB".into());
            }
            String::from_utf8(bytes).ok()
        } else {
            None
        };
        return Ok(ExchangeReply {
            status,
            retry_after_secs,
            body,
        });
    }
}

/// Wait before a request is sent again, unless the server stops.
fn pause(wait: Duration, stopping: &AtomicBool) -> Result<(), String> {
    let until = Instant::now() + wait;
    loop {
        if stopping.load(Ordering::SeqCst) {
            return Err("the server is stopping".into());
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

#[cfg(test)]
mod tests {
    use super::{agent, send};

    #[test]
    fn a_path_outside_api_is_refused_before_it_is_sent() {
        for path in ["/sync/v9/sync", "api/v1/tasks", "//elsewhere/api/", ""] {
            // Nothing listens on port 9, so a send would fail with another error.
            let refused = send(
                &agent(),
                "http://127.0.0.1:9",
                "token",
                path,
                None,
                &Default::default(),
            )
            .err();
            assert_eq!(refused.as_deref(), Some("refused a request outside /api/"));
        }
    }
}
