use std::sync::{Condvar, MutexGuard, PoisonError};

use rustix::process::{waitid, WaitId, WaitIdOptions};
use serde_json::{json, Value};

use super::*;

const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const IDLE_CHECK: Duration = Duration::from_millis(100);

/// One private conversation on a daemon worker. Dropping its handle requests stop.
/// The process slot and daemon lease are held through process cleanup.
pub struct Conversation {
    shared: Arc<Shared>,
    turn_limit: Duration,
}

pub(super) struct Limits {
    pub(super) turn: Duration,
    pub(super) idle: Duration,
}

impl Conversation {
    /// Reserve a slot synchronously and dispatch the first explicit prompt.
    pub fn start(
        supervisor: Arc<Supervisor>,
        binding: Arc<PreparedBinding>,
        first: String,
        lease: impl Send + 'static,
    ) -> Result<Self, String> {
        Self::start_with_limits(
            supervisor,
            binding,
            first,
            lease,
            Limits {
                turn: MAX_TURN,
                idle: IDLE_TIMEOUT,
            },
        )
    }

    pub(super) fn start_with_limits(
        supervisor: Arc<Supervisor>,
        binding: Arc<PreparedBinding>,
        first: String,
        lease: impl Send + 'static,
        limits: Limits,
    ) -> Result<Self, String> {
        validate_input(&first)?;
        binding.validate().map_err(|error| error.to_string())?;
        let slot = supervisor
            .reserve(&binding.identity)
            .map_err(|error| error.to_string())?;
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        let first = Prompt::new(first, limits.turn);
        thread::Builder::new()
            .name("shards-acp".into())
            .spawn(move || {
                let result = worker.run(&binding, first, limits.idle);
                drop(slot);
                drop(lease);
                worker.finish(result);
            })
            .map_err(|_| "Could not start ACP worker".to_owned())?;
        Ok(Self {
            shared,
            turn_limit: limits.turn,
        })
    }

    /// Admit a follow-up only while the same connection is ready and unexpired.
    pub fn ask(&self, prompt: String) -> Result<(), String> {
        validate_input(&prompt)?;
        let mut state = self.shared.lock();
        if self.shared.cancelled() {
            return Err("ACP conversation is stopping".to_owned());
        }
        match state.status {
            Status::Ready { expires } if Instant::now() < expires => {}
            Status::Running => return Err("An ACP turn is already running".to_owned()),
            _ => return Err("ACP conversation has ended".to_owned()),
        }
        state.turn += 1;
        state.status = Status::Running;
        state.text.clear();
        state.reason = None;
        state.pending = Some(Prompt::new(prompt, self.turn_limit));
        self.shared.wakeup.notify_one();
        Ok(())
    }

    /// Request cancellation of the current turn and close the connection on its worker.
    pub fn stop(&self) {
        let mut state = self.shared.lock();
        self.shared.cancellation.cancel();
        state.pending = None;
        self.shared.wakeup.notify_one();
    }

    /// Return the current turn and its visible text without waiting for model I/O.
    pub fn snapshot(&self) -> Value {
        let state = self.shared.lock();
        let status = match state.status {
            Status::Running => "running",
            Status::Ready { .. } => "ready",
            Status::Stopped => "stopped",
            Status::Failed => "failed",
        };
        json!({
            "state": status, "turn": state.turn, "text": state.text,
            "reason": state.reason, "error": state.error,
        })
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.stop();
    }
}

fn validate_input(prompt: &str) -> Result<(), String> {
    acp::validate_prompt(prompt).map_err(|error| error.to_string())?;
    if prompt.trim().is_empty() {
        return Err("ACP requires a prompt".to_owned());
    }
    Ok(())
}

struct Prompt {
    text: String,
    deadline: Instant,
}

impl Prompt {
    fn new(text: String, limit: Duration) -> Self {
        Self {
            text,
            deadline: Instant::now() + limit,
        }
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wakeup: Condvar,
    cancellation: Cancellation,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cancelled(&self) -> bool {
        self.cancellation.0.load(Ordering::Relaxed)
    }

    fn run(
        &self,
        binding: &PreparedBinding,
        mut prompt: Prompt,
        idle: Duration,
    ) -> Result<(), SessionError> {
        let control = Control::new(prompt.deadline, &self.cancellation);
        let (child, mut session) = open_session(binding, &control)?;
        loop {
            control.deadline.set(prompt.deadline);
            let reason = prompt_session(&mut session, &control, &prompt.text, |chunk| {
                control.append_text(&mut self.lock().text, chunk);
            })?;
            drop(prompt);
            let Some(next) = self.next_prompt(&child, reason, idle)? else {
                return Ok(());
            };
            binding.validate()?;
            prompt = next;
        }
    }

    fn next_prompt(
        &self,
        child: &RunningChild,
        reason: StopReason,
        idle: Duration,
    ) -> Result<Option<Prompt>, SessionError> {
        let expires = Instant::now() + idle;
        let mut state = self.lock();
        state.status = Status::Ready { expires };
        state.reason = Some(json!(reason));
        loop {
            if self.cancelled() {
                return Err(SessionError::Cancelled);
            }
            if let Err(error) = check_child(child) {
                // Close admission before returning to process and lease cleanup.
                state.status = Status::Ready {
                    expires: Instant::now(),
                };
                return Err(error);
            }
            if let Some(prompt) = state.pending.take() {
                return Ok(Some(prompt));
            }
            let remaining = expires.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            (state, _) = self
                .wakeup
                .wait_timeout(state, remaining.min(IDLE_CHECK))
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn finish(&self, result: Result<(), SessionError>) {
        let mut state = self.lock();
        state.pending = None;
        let (status, reason, error) = match result {
            Ok(()) => (Status::Stopped, Some(json!("expired")), None),
            Err(SessionError::Cancelled) => (Status::Stopped, Some(json!("cancelled")), None),
            Err(error) => (Status::Failed, None, Some(error.to_string())),
        };
        state.status = status;
        state.reason = reason;
        state.error = error;
    }
}

fn check_child(child: &RunningChild) -> Result<(), SessionError> {
    // Observe exit without reaping the leader before process-group cleanup.
    match waitid(
        WaitId::Pid(Pid::from_child(&child.0)),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
    ) {
        Ok(None) | Err(rustix::io::Errno::INTR) => Ok(()),
        Ok(Some(_)) => Err(acp::Error::Disconnected.into()),
        Err(error) => Err(io::Error::from(error).into()),
    }
}

struct State {
    status: Status,
    turn: u64,
    text: String,
    reason: Option<Value>,
    error: Option<String>,
    pending: Option<Prompt>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            status: Status::Running,
            turn: 1,
            text: String::new(),
            reason: None,
            error: None,
            pending: None,
        }
    }
}

#[derive(Clone, Copy)]
enum Status {
    Running,
    Ready { expires: Instant },
    Stopped,
    Failed,
}
