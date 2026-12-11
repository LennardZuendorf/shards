//! The host's background Todoist tick: one thread that wakes on a fixed cadence, reloads the
//! config, and asks the core whether a sync is due.
//!
//! The thread owns no schedule of its own: [`shards::todoist::tick::tick_if_due`] reads the
//! shared status file, so the interval and the failure backoff survive restarts and are the same
//! rules `shards watch` runs. The thread only decides how often to ask. The sync lock already
//! keeps two processes from syncing at once, so a busy tick is an outcome, not an error.
//!
//! Nothing here panics: a sync or a config reload that fails is recorded in the status file (by
//! the core) and the loop carries on. Dropping the [`Scheduler`] stops and joins the thread.

use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use shards::todoist::tick;

use crate::Host;

/// How often the host asks whether a sync is due. The interval itself lives in `[todoist]`; this
/// only bounds how late a due sync can start (and how quickly a saved token is noticed).
pub const TICK_EVERY: Duration = Duration::from_secs(15);

/// One background thread per host. Drop it to stop the thread; the join waits for an in-flight
/// sync to finish.
pub struct Scheduler {
    /// `(stop flag, wake signal)`. A condition variable, not a sleep, so `stop` joins at once.
    state: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl Scheduler {
    /// Start the thread for this host's config and vault. It ticks immediately, then every
    /// [`TICK_EVERY`]. A host with no readable config simply has nothing to tick.
    pub fn start(host: &Host) -> Scheduler {
        let host = host.clone();
        Self::spawn(true, move || {
            if let Ok(cfg) = host.admitted_config() {
                let _ = tick::tick_if_due(&cfg, &host.config_path());
            }
        })
    }

    /// The daemon waits for initial clients before starting its independent periodic tick.
    pub fn periodic(tick: impl Fn() + Send + 'static) -> Scheduler {
        Self::spawn(false, tick)
    }

    fn spawn(immediate: bool, tick: impl Fn() + Send + 'static) -> Scheduler {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_state = Arc::clone(&state);
        let handle = std::thread::Builder::new()
            .name("todoist-tick".to_string())
            .spawn(move || {
                if immediate {
                    tick();
                }
                while !wait(&thread_state, TICK_EVERY) {
                    tick();
                }
            })
            .ok();
        Scheduler { state, handle }
    }

    /// Stop and join the thread. `true` when it shut down cleanly (or was never started).
    pub fn stop(&mut self) -> bool {
        {
            let (flag, wake) = &*self.state;
            let mut stopped = match flag.lock() {
                Ok(guard) => guard,
                // A panicking tick cannot poison the loop: the lock guards one bool.
                Err(poisoned) => poisoned.into_inner(),
            };
            *stopped = true;
            wake.notify_all();
        }
        match self.handle.take() {
            Some(handle) => handle.join().is_ok(),
            None => true,
        }
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Block for at most `every`, returning `true` when the scheduler was stopped meanwhile.
fn wait(state: &(Mutex<bool>, Condvar), every: Duration) -> bool {
    let (flag, wake) = state;
    let stopped = match flag.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let (stopped, _) = match wake.wait_timeout_while(stopped, every, |stop| !*stop) {
        Ok(pair) => pair,
        Err(poisoned) => poisoned.into_inner(),
    };
    *stopped
}
