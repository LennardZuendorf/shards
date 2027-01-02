//! One local ACP turn for a trusted Rust caller. Process groups assist cleanup and do
//! not confine an adapter running with the same OS identity.

use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io::{self, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
use rustix::process::{kill_process_group, Pid, Signal};
use shards::acp::{self, StopReason};

const MAX_ACTIVE: usize = 2;
const MAX_TURN: Duration = Duration::from_secs(15 * 60);
const MAX_TEXT: usize = 1024 * 1024;
const PIPE_RETRY: Duration = Duration::from_millis(10);

/// Explicit launch parameters selected by a caller that has already verified the adapter.
/// Preparing a binding records the selected paths and file identities. It grants no authority.
pub struct PreparedBinding {
    identity: String,
    executable: PathBuf,
    executable_stamp: ExecutableStamp,
    cwd: PathBuf,
    cwd_identity: (u64, u64),
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
}

impl PreparedBinding {
    pub fn prepare(
        identity: String,
        executable: &Path,
        cwd: &Path,
        args: Vec<OsString>,
        env: Vec<(OsString, OsString)>,
    ) -> Result<Self, SessionError> {
        if identity.trim().is_empty() || !executable.is_absolute() || !cwd.is_absolute() {
            return Err(SessionError::InvalidBinding);
        }
        let executable = canonical(executable)?;
        let cwd = canonical(cwd)?;
        if cwd.to_str().is_none() {
            return Err(SessionError::InvalidBinding);
        }
        let executable_stamp = ExecutableStamp::read(&executable)?;
        let cwd_identity = directory_identity(&cwd)?;
        Ok(Self {
            identity,
            executable,
            executable_stamp,
            cwd,
            cwd_identity,
            args,
            env,
        })
    }

    fn validate(&self) -> Result<(), SessionError> {
        match (self.validate_executable(), self.validate_cwd()) {
            (Ok(true), Ok(true)) => Ok(()),
            _ => Err(SessionError::BindingChanged),
        }
    }

    fn validate_executable(&self) -> Result<bool, SessionError> {
        Ok(canonical(&self.executable)? == self.executable
            && ExecutableStamp::read(&self.executable)? == self.executable_stamp)
    }

    fn validate_cwd(&self) -> Result<bool, SessionError> {
        Ok(
            canonical(&self.cwd)? == self.cwd
                && directory_identity(&self.cwd)? == self.cwd_identity,
        )
    }

    fn spawn(&self) -> io::Result<Child> {
        Command::new(&self.executable)
            .current_dir(&self.cwd)
            .args(&self.args)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
    }
}

fn canonical(path: &Path) -> Result<PathBuf, SessionError> {
    path.canonicalize()
        .map_err(|_| SessionError::InvalidBinding)
}

#[derive(PartialEq, Eq)]
struct ExecutableStamp {
    identity: (u64, u64),
    changed: (i64, i64),
    size: u64,
}

impl ExecutableStamp {
    fn read(path: &Path) -> Result<Self, SessionError> {
        let metadata = fs::metadata(path).map_err(|_| SessionError::InvalidBinding)?;
        if !metadata.is_file() || metadata.mode() & 0o111 == 0 {
            return Err(SessionError::InvalidBinding);
        }
        Ok(Self {
            identity: file_identity(&metadata),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            size: metadata.size(),
        })
    }
}

fn directory_identity(path: &Path) -> Result<(u64, u64), SessionError> {
    let metadata = fs::metadata(path).map_err(|_| SessionError::InvalidBinding)?;
    if !metadata.is_dir() {
        return Err(SessionError::InvalidBinding);
    }
    Ok(file_identity(&metadata))
}

fn file_identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

/// Cancellation for one invocation. Another thread can request it while the run is active.
#[derive(Default)]
pub struct Cancellation(AtomicBool);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug)]
pub struct Turn {
    pub text: String,
    pub stop_reason: StopReason,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("ACP requires a valid identity, absolute executable and working directory")]
    InvalidBinding,
    #[error("ACP executable or working directory changed after preparation")]
    BindingChanged,
    #[error("An ACP turn is already running for this identity")]
    IdentityBusy,
    #[error("All ACP process slots are occupied")]
    AtCapacity,
    #[error("ACP process slots are unavailable")]
    Unavailable,
    #[error("ACP turn cancelled")]
    Cancelled,
    #[error("ACP turn deadline exceeded")]
    DeadlineExceeded,
    #[error("ACP visible text limit exceeded")]
    OutputLimit,
    #[error("ACP process I/O failed")]
    Process(#[from] io::Error),
    #[error(transparent)]
    Protocol(#[from] acp::Error),
}

/// Owns the process slots. The trusted host should share one supervisor across its callers.
#[derive(Default)]
pub struct Supervisor {
    active: Mutex<HashSet<String>>,
}

impl Supervisor {
    /// Run synchronously on a blocking worker, with a slot held through process cleanup.
    pub fn run(
        &self,
        binding: &PreparedBinding,
        prompt: &str,
        limit: Duration,
        cancellation: &Cancellation,
    ) -> Result<Turn, SessionError> {
        let control = Control {
            deadline: Instant::now() + limit.min(MAX_TURN),
            cancellation,
            output_exceeded: Cell::new(false),
        };
        control.check()?;
        let _slot = self.reserve(&binding.identity)?;
        binding.validate()?;
        control.check()?;
        let mut child = RunningChild(binding.spawn()?);
        let input = child.0.stdout.take().ok_or_else(missing_pipe)?;
        let output = child.0.stdin.take().ok_or_else(missing_pipe)?;
        let input = BufReader::new(Pipe::new(input, &control)?);
        let output = Pipe::new(output, &control)?;

        let mut text = String::new();
        let result = acp::run_turn(input, output, &binding.cwd, prompt, |chunk| {
            if !control.output_exceeded.get() {
                if chunk.len() > MAX_TEXT - text.len() {
                    control.output_exceeded.set(true);
                } else {
                    text.push_str(chunk);
                }
            }
        });
        drop(child);
        control.check()?;
        Ok(Turn {
            text,
            stop_reason: result?,
        })
    }

    fn reserve<'a>(&'a self, identity: &'a str) -> Result<Slot<'a>, SessionError> {
        let mut active = self.active.lock().map_err(|_| SessionError::Unavailable)?;
        if active.contains(identity) {
            return Err(SessionError::IdentityBusy);
        }
        if active.len() >= MAX_ACTIVE {
            return Err(SessionError::AtCapacity);
        }
        active.insert(identity.to_owned());
        Ok(Slot {
            supervisor: self,
            identity,
        })
    }
}

struct Slot<'a> {
    supervisor: &'a Supervisor,
    identity: &'a str,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.supervisor.active.lock() {
            active.remove(self.identity);
        }
    }
}

struct RunningChild(Child);

impl Drop for RunningChild {
    fn drop(&mut self) {
        // Signal before reaping the leader so its PID cannot be reused as another group ID.
        if kill_process_group(Pid::from_child(&self.0), Signal::KILL).is_err() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn missing_pipe() -> io::Error {
    io::Error::other("missing private ACP pipe")
}

struct Control<'a> {
    deadline: Instant,
    cancellation: &'a Cancellation,
    output_exceeded: Cell<bool>,
}

impl Control<'_> {
    fn check(&self) -> Result<(), SessionError> {
        if self.cancellation.0.load(Ordering::Relaxed) {
            return Err(SessionError::Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(SessionError::DeadlineExceeded);
        }
        if self.output_exceeded.get() {
            return Err(SessionError::OutputLimit);
        }
        Ok(())
    }
}

struct Pipe<'a, T> {
    io: T,
    control: &'a Control<'a>,
}

impl<'a, T: AsFd> Pipe<'a, T> {
    fn new(io: T, control: &'a Control<'a>) -> io::Result<Self> {
        fcntl_setfl(&io, fcntl_getfl(&io)? | OFlags::NONBLOCK)?;
        Ok(Self { io, control })
    }
}

impl<T> Pipe<'_, T> {
    fn perform<U>(&mut self, mut op: impl FnMut(&mut T) -> io::Result<U>) -> io::Result<U> {
        loop {
            self.control.check().map_err(io::Error::other)?;
            match op(&mut self.io) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(
                    PIPE_RETRY.min(
                        self.control
                            .deadline
                            .saturating_duration_since(Instant::now()),
                    ),
                ),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => return result,
            }
        }
    }
}

impl<T: Read> Read for Pipe<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.perform(|pipe| pipe.read(buf))
    }
}

impl<T: Write> Write for Pipe<'_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.perform(|pipe| pipe.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.perform(Write::flush)
    }
}

#[cfg(test)]
#[path = "agent_sessions_tests.rs"]
mod tests;
