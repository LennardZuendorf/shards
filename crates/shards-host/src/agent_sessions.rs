//! Local ACP sessions for trusted Rust callers. Process groups assist cleanup and do
//! not confine an adapter running with the same OS identity.

use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
use rustix::process::{kill_process_group, Pid, Signal};
use sha2::{Digest, Sha256};
use shards::acp::{self, StopReason};

mod conversation;
mod pinned_launch;
pub use conversation::Conversation;
pub use pinned_launch::exec_pinned_adapter_if_requested;
use pinned_launch::{PinnedLaunch, MAX_EXECUTABLE_BYTES};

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
    pinned: Option<PinnedLaunch>,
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
            pinned: None,
            cwd,
            cwd_identity,
            args,
            env,
        })
    }

    /// Copy the confirmed executable into a daemon-owned 0700 directory before launch.
    /// Keep the directory private and available for the lifetime of this binding.
    pub fn pin_launch(mut self, private_dir: &Path, digest: &str) -> Result<Self, SessionError> {
        self.validate()?;
        let pinned = PinnedLaunch::create(&self, private_dir, digest)
            .map_err(|_| SessionError::LaunchPin)?;
        self.validate()?;
        self.pinned = Some(pinned);
        Ok(self)
    }

    pub fn validate(&self) -> Result<(), SessionError> {
        match (self.validate_executable(), self.validate_cwd()) {
            (Ok(true), Ok(true)) => {}
            _ => return Err(SessionError::BindingChanged),
        }
        if let Some(pinned) = &self.pinned {
            if !matches!(pinned.validate(), Ok(true)) {
                return Err(SessionError::BindingChanged);
            }
        }
        Ok(())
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
        let mut command = self.pinned.as_ref().map_or_else(
            || Command::new(&self.executable),
            |pinned| pinned.command(self.cwd_identity),
        );
        command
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
        Ok(Self::of(&metadata))
    }

    fn of(metadata: &Metadata) -> Self {
        Self {
            identity: file_identity(metadata),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            size: metadata.size(),
        }
    }
}

fn open_executable(path: &Path) -> io::Result<(fs::File, Metadata)> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.mode() & 0o111 == 0 {
        return Err(io::Error::other("expected a regular executable"));
    }
    if metadata.len() > MAX_EXECUTABLE_BYTES {
        return Err(io::Error::other("ACP adapter executable exceeds 128 MiB"));
    }
    Ok((file, metadata))
}

/// Hash the selected regular executable and fail if its identity changes during the read.
pub fn hash_executable(path: &Path) -> io::Result<String> {
    let (mut file, metadata) = open_executable(path)?;
    let mut digest = Sha256::new();
    let bytes = io::copy(
        &mut Read::by_ref(&mut file).take(metadata.len().saturating_add(1)),
        &mut digest,
    )?;
    let stamp = ExecutableStamp::of(&metadata);
    if bytes != metadata.len()
        || ExecutableStamp::of(&file.metadata()?) != stamp
        || ExecutableStamp::of(&path.symlink_metadata()?) != stamp
    {
        return Err(io::Error::other("the executable changed while reading"));
    }
    Ok(format!("{:x}", digest.finalize()))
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
    #[error("Could not pin the ACP executable in the private launch directory")]
    LaunchPin,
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
    active: Arc<Mutex<HashSet<String>>>,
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
        let control = Control::new(Instant::now() + limit.min(MAX_TURN), cancellation);
        control.check()?;
        let _slot = self.reserve(&binding.identity)?;
        acp::validate_prompt(prompt)?;
        let (_child, mut session) = open_session(binding, &control)?;
        let mut text = String::new();
        let stop_reason = prompt_session(&mut session, &control, prompt, |chunk| {
            control.append_text(&mut text, chunk);
        })?;
        Ok(Turn { text, stop_reason })
    }

    fn reserve(&self, identity: &str) -> Result<Slot, SessionError> {
        let mut active = self.active.lock().map_err(|_| SessionError::Unavailable)?;
        if active.contains(identity) {
            return Err(SessionError::IdentityBusy);
        }
        if active.len() >= MAX_ACTIVE {
            return Err(SessionError::AtCapacity);
        }
        active.insert(identity.to_owned());
        Ok(Slot {
            active: Arc::clone(&self.active),
            identity: identity.to_owned(),
        })
    }
}

struct Slot {
    active: Arc<Mutex<HashSet<String>>>,
    identity: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut active) = self.active.lock() {
            active.remove(&self.identity);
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

type Session<'a> = acp::Session<BufReader<Pipe<'a, ChildStdout>>, Pipe<'a, ChildStdin>>;

fn open_session<'a>(
    binding: &PreparedBinding,
    control: &'a Control<'a>,
) -> Result<(RunningChild, Session<'a>), SessionError> {
    binding.validate()?;
    control.check()?;
    let mut child = RunningChild(binding.spawn()?);
    let input = child.0.stdout.take().ok_or_else(missing_pipe)?;
    let output = child.0.stdin.take().ok_or_else(missing_pipe)?;
    let input = BufReader::new(Pipe::new(input, control)?);
    let output = Pipe::new(output, control)?;
    let session = acp::Session::open(input, output, &binding.cwd);
    control.check()?;
    Ok((child, session?))
}

fn prompt_session(
    session: &mut Session<'_>,
    control: &Control<'_>,
    prompt: &str,
    on_text: impl FnMut(&str),
) -> Result<StopReason, SessionError> {
    control.check()?;
    let result = session.prompt(prompt, on_text);
    control.check()?;
    Ok(result?)
}

struct Control<'a> {
    deadline: Cell<Instant>,
    cancellation: &'a Cancellation,
    output_exceeded: Cell<bool>,
}

impl<'a> Control<'a> {
    fn new(deadline: Instant, cancellation: &'a Cancellation) -> Self {
        Self {
            deadline: Cell::new(deadline),
            cancellation,
            output_exceeded: Cell::new(false),
        }
    }

    fn append_text(&self, text: &mut String, chunk: &str) {
        if chunk.len() > MAX_TEXT - text.len() {
            self.output_exceeded.set(true);
        } else if !self.output_exceeded.get() {
            text.push_str(chunk);
        }
    }

    fn check(&self) -> Result<(), SessionError> {
        if self.cancellation.0.load(Ordering::Relaxed) {
            return Err(SessionError::Cancelled);
        }
        if Instant::now() >= self.deadline.get() {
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
                            .get()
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
