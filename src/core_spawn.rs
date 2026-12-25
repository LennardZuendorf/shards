//! Spawn the resident core when no core serves the vault yet.
//!
//! Phase 2 of the resident-core rollout: [`ensure_core`] connects to the per-vault core and,
//! when none answers, takes the vault's `core.lock`, starts `shards-daemon --service` detached
//! and polls `GET /api/health` until the core is ready. A consumer that loses the lock race
//! only polls: two consumers never produce two cores.
//!
//! The spawner holds the lock only across the decision and the spawn. The core itself takes
//! the same lock before it binds, so the parent must release it or the child could never
//! become the vault's core. The core's own `flock` remains the single-instance guarantee.
//!
//! `SHARDS_CORE=off` disables the protocol entirely. `SHARDS_CORE_BIN` overrides where
//!  `shards-daemon` is found; the default is beside the running `shards` binary, then `PATH`.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::{flock, FlockOperation};
use sha2::{Digest, Sha256};

use crate::core_client::{default_run_dir, CoreClient, CoreClientError, Health};

mod legacy;

/// Refuse a previous installation's running owner even if the launch environments differ.
pub fn check_legacy_owner(vault: &Path, canonical: &Path) -> io::Result<()> {
    legacy::check(&state_key(vault), canonical)
}

/// How long a spawned core may take to answer health.
pub const SPAWN_BUDGET: Duration = Duration::from_secs(2);

/// How often the readiness condition is polled during the budget.
pub const SPAWN_POLL: Duration = Duration::from_millis(5);

/// One readiness attempt is cut this short so a socket that accepts but stays silent cannot
/// consume the whole spawn budget.
const READY_ATTEMPT: Duration = Duration::from_millis(250);

const LOCK_FILE: &str = "core.lock";
const MANIFEST_FILE: &str = "core.json";
const LOG_FILE: &str = "core.log";
const BIN_ENV: &str = "SHARDS_CORE_BIN";

/// A handle to the core that serves one vault, spawned by this process or joined.
#[derive(Debug, Clone)]
pub struct CoreHandle {
    client: CoreClient,
    pid: u32,
    spawned: bool,
    log: PathBuf,
}

impl CoreHandle {
    /// `GET /api/health` against the core this handle names.
    pub fn health(&self) -> Result<Health, CoreClientError> {
        self.client.health()
    }

    /// The core's pid, as health reported it.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Whether this process started the core.
    pub fn spawned(&self) -> bool {
        self.spawned
    }

    /// `<state-dir>/core.log`, the file the core's stdout and stderr go to.
    pub fn log(&self) -> &Path {
        &self.log
    }

    /// The client bound to this core's socket.
    pub fn client(&self) -> &CoreClient {
        &self.client
    }
}

/// Every way [`ensure_core`] can fail to produce a working handle.
#[derive(Debug, thiserror::Error)]
pub enum CoreSpawnError {
    /// The operator disabled the daemon. Vault commands report the refusal to the caller.
    #[error("resident core is disabled by SHARDS_CORE=off")]
    Disabled,
    /// No `shards-daemon` beside this executable or on `PATH`.
    #[error("cannot find `shards-daemon` at {}; install it beside `shards` or on PATH", path.display())]
    HostMissing { path: PathBuf },
    /// The core did not answer health within the budget.
    #[error(
        "resident core for {} did not become ready within {budget:?}; log: {}; pid {pid:?}",
        vault.display(),
        log.display()
    )]
    Timeout {
        vault: PathBuf,
        budget: Duration,
        log: PathBuf,
        pid: Option<u32>,
    },
    /// The state directory or its lock could not be prepared.
    #[error("resident core state {}: {source}", path.display())]
    State {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The child process could not be started.
    #[error("resident core `{}` could not be started: {source}", binary.display())]
    Spawn {
        binary: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A core exists but is not usable: mismatch, refusal, wedged or unreachable for a reason
    /// that is not "absent".
    #[error(transparent)]
    Core(#[from] CoreClientError),
}

/// Connect to the vault's core, spawning it when none exists.
///
/// `config` is the config path the caller resolved, passed through as `--config` when set.
pub fn ensure_core(vault: &Path, config: Option<&Path>) -> Result<CoreHandle, CoreSpawnError> {
    if core_disabled() {
        return Err(CoreSpawnError::Disabled);
    }
    let canonical = crate::core_client::canonical_vault(vault)?;
    let handle = ensure_core_for(&canonical, config, true)?;
    if let Some(config) = config {
        handle.client().health_for_binding(config, &canonical)?;
    }
    Ok(handle)
}

/// Inspect the daemon without opening the vault or starting a process.
pub fn running_daemon(vault: &Path, config: &Path) -> Result<Option<CoreHandle>, CoreSpawnError> {
    let client = CoreClient::new(vault)?;
    match client.management_health(config) {
        Ok(health) => Ok(Some(handle(&client, health, false, log_path(vault)))),
        Err(error) if absent(&error) => {
            let state =
                state_dir(&crate::core_client::canonical_vault(vault)?).ok_or_else(|| {
                    CoreClientError::Protocol("unavailable daemon runtime directory".into())
                })?;
            check_legacy_owner(&crate::core_client::canonical_vault(vault)?, &state).map_err(
                |source| CoreSpawnError::State {
                    path: state.clone(),
                    source,
                },
            )?;
            if lock_held(&state)? {
                return Err(CoreClientError::Binding(format!("daemon lock is held but its endpoint is unavailable; retry status or inspect {}", state.join(LOG_FILE).display())).into());
            }
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Probe an existing lock without creating a runtime directory or lock file.
fn lock_held(state: &Path) -> Result<bool, CoreSpawnError> {
    let path = state.join(LOCK_FILE);
    match file_lock_held(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        result => result.map_err(|source| CoreSpawnError::State { path, source }),
    }
}

fn file_lock_held(path: &Path) -> io::Result<bool> {
    let lock = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(false),
        Err(rustix::io::Errno::WOULDBLOCK) => Ok(true),
        Err(error) => Err(error.into()),
    }
}

/// Keep an already running daemon available after its clients disconnect.
pub fn pin_daemon(handle: &CoreHandle) -> Result<(), CoreSpawnError> {
    Ok(handle.client().set_running(true, handle.pid())?)
}

fn is_busy(error: &CoreClientError) -> bool {
    matches!(error, CoreClientError::Binding(message) if message.contains("daemon is busy"))
}

/// Only a core that says it is shutting down has done what a stop asks. A busy core keeps running,
/// so its 503 must fail the stop.
fn already_stopping(error: &CoreClientError) -> bool {
    error
        .to_string()
        .to_ascii_lowercase()
        .contains("shutting down")
}

/// Stop only the verified endpoint. Never send process signals based on a recorded pid.
pub fn stop_daemon(handle: &CoreHandle, config: &Path) -> Result<(), CoreSpawnError> {
    let client = handle.client();
    let state = handle
        .log()
        .parent()
        .ok_or_else(|| CoreClientError::Protocol("missing daemon runtime directory".into()))?;
    // A core that is already draining needs only the wait below, which proves retirement by the
    // lock. A busy core refused, and any other error fails the stop too.
    // Most calls end within moments, so a busy core is asked again for a while. It refused, so
    // nothing is replayed.
    let budget = Duration::from_secs(5);
    let asked = Instant::now();
    loop {
        match client.set_running(false, handle.pid()) {
            Ok(()) => break,
            Err(error) if already_stopping(&error) => break,
            Err(error) if is_busy(&error) && asked.elapsed() < budget => {
                std::thread::sleep(SPAWN_POLL);
            }
            Err(error) => return Err(error.into()),
        }
    }
    let started = Instant::now();
    loop {
        let remaining = budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(CoreClientError::Protocol(
                "daemon acknowledged shutdown but its lifetime lock is still held".into(),
            )
            .into());
        }
        // Once the owner has acknowledged shutdown, a listener may accept and drop a health
        // probe as it closes. Confirm retirement by the lock or a verified successor.
        let probe = client
            .clone()
            .with_deadline(remaining.min(READY_ATTEMPT))
            .management_health(config);
        if probe.is_ok_and(|health| health.pid != handle.pid()) || !lock_held(state)? {
            return Ok(());
        }
        std::thread::sleep(SPAWN_POLL);
    }
}

/// One pass of the protocol. `retry` licenses a single re-run after a lost race with a core
/// that exited while this consumer was polling for it.
fn ensure_core_for(
    vault: &Path,
    config: Option<&Path>,
    retry: bool,
) -> Result<CoreHandle, CoreSpawnError> {
    let client = CoreClient::new(vault)?;
    match probe(&client) {
        Probe::Ready(health) => return Ok(handle(&client, health, false, log_path(vault))),
        Probe::Broken(error) => return Err(error.into()),
        Probe::Absent => {}
    }

    let state = state_dir(vault).ok_or_else(|| CoreSpawnError::State {
        path: vault.to_path_buf(),
        source: io::Error::other("no OS account home for daemon state"),
    })?;
    check_legacy_owner(vault, &state).map_err(|source| CoreSpawnError::State {
        path: state.clone(),
        source,
    })?;
    verify_state_path(&state, true).map_err(|source| CoreSpawnError::State {
        path: state.clone(),
        source,
    })?;
    let log = state.join(LOG_FILE);

    let Some(lock) = SpawnLock::try_acquire(&state)? else {
        // Another process holds the lock: a core is serving or is being started. Wait for the
        // same readiness condition and never spawn a second core.
        return match wait_ready(vault, SPAWN_BUDGET) {
            Some((client, health)) => Ok(handle(&client, health, false, log)),
            // The holder may have exited between our probe and this wait (idle exit races the
            // connect); the protocol re-runs once before giving up.
            None if retry => ensure_core_for(vault, config, false),
            None => Err(CoreSpawnError::Timeout {
                vault: vault.to_path_buf(),
                budget: SPAWN_BUDGET,
                log,
                pid: manifest_pid(&state),
            }),
        };
    };

    // Under the lock: if a core became ready while the lock was being taken, join it.
    if let Ok(health) = client.clone().with_deadline(READY_ATTEMPT).health() {
        return Ok(handle(&client, health, false, log));
    }

    let binary = host_binary()?;
    // The core takes this same lock before it binds. The parent must release it *before* the
    // child runs: a child that arrives while this process still holds it is a lock loser and
    // exits without serving, leaving the consumer to time out against nothing. The lock
    // therefore serialises the decision, and the core's own flock picks the single winner if
    // two consumers still spawn in the gap; the loser exits 0 and this poll joins the winner.
    drop(lock);
    let mut child =
        spawn_core(&binary, config, vault, &log).map_err(|source| CoreSpawnError::Spawn {
            binary: binary.clone(),
            source,
        })?;
    let pid = child.id();

    match wait_ready(vault, SPAWN_BUDGET) {
        Some((client, health)) => {
            // The child outlives this call; a reaper keeps a long-lived consumer from
            // holding a zombie for the core's whole life.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            {
                let started = health.pid == pid;
                Ok(handle(&client, health, started, log))
            }
        }
        None => {
            // Only kill an unready child while holding the same lifetime lock it
            // would need to serve. A concurrent client's active daemon is never reaped.
            if let Some(_lock) = SpawnLock::try_acquire(&state)? {
                reap(&mut child);
            } else {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(CoreSpawnError::Timeout {
                vault: vault.to_path_buf(),
                budget: SPAWN_BUDGET,
                log,
                pid: Some(pid),
            })
        }
    }
}

fn handle(client: &CoreClient, health: Health, spawned: bool, log: PathBuf) -> CoreHandle {
    CoreHandle {
        client: client.clone(),
        pid: health.pid,
        spawned,
        log,
    }
}

enum Probe {
    Ready(Health),
    Absent,
    Broken(CoreClientError),
}

/// One `GET /api/health`, classified into "a core answered", "no core" and "a core is there
/// but refuses or cannot answer".
fn probe(client: &CoreClient) -> Probe {
    match client.health() {
        Ok(health) => Probe::Ready(health),
        Err(error) if absent(&error) => Probe::Absent,
        Err(error) => Probe::Broken(error),
    }
}

/// Whether the failure means no core can be reached: no socket, a refused socket, or a core
/// that is up without its token (a start or an exit in flight).
fn absent(error: &CoreClientError) -> bool {
    match error {
        CoreClientError::TokenMissing { .. } => true,
        CoreClientError::Unreachable { source, .. } => matches!(
            source.kind(),
            io::ErrorKind::NotFound
                | io::ErrorKind::ConnectionRefused
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
        ),
        _ => false,
    }
}

/// Poll `health` until it answers with a protocol-compatible core, or the budget runs out.
fn wait_ready(vault: &Path, budget: Duration) -> Option<(CoreClient, Health)> {
    let started = Instant::now();
    loop {
        let elapsed = started.elapsed();
        if elapsed >= budget {
            return None;
        }
        let attempt = (budget - elapsed).min(READY_ATTEMPT);
        if let Ok(client) = CoreClient::new(vault) {
            if let Ok(health) = client.clone().with_deadline(attempt).health() {
                return Some((client, health));
            }
        }
        let elapsed = started.elapsed();
        if elapsed >= budget {
            return None;
        }
        std::thread::sleep(SPAWN_POLL.min(budget - elapsed));
    }
}

/// `SHARDS_CORE=off`, the operator's opt-out.
fn core_disabled() -> bool {
    std::env::var("SHARDS_CORE").is_ok_and(|value| value.trim().eq_ignore_ascii_case("off"))
}

/// `core.lock` held for the span of one spawn decision.
#[derive(Debug)]
struct SpawnLock {
    _file: File,
}

impl SpawnLock {
    /// Take `<state>/core.lock` without blocking; `Ok(None)` when another process holds it.
    fn try_acquire(state: &Path) -> Result<Option<Self>, CoreSpawnError> {
        let path = state.join(LOCK_FILE);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&path)
            .map_err(|source| CoreSpawnError::State {
                path: path.clone(),
                source,
            })?;
        if let Err(source) = file.set_permissions(std::fs::Permissions::from_mode(0o600)) {
            return Err(CoreSpawnError::State { path, source });
        }
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(error) if error == rustix::io::Errno::WOULDBLOCK => Ok(None),
            Err(error) => Err(CoreSpawnError::State {
                path,
                source: error.into(),
            }),
        }
    }
}

/// The binary to start: `$SHARDS_CORE_BIN`, then `shards-daemon` beside this executable, then
/// `PATH`. A distribution ships the two binaries together.
fn host_binary() -> Result<PathBuf, CoreSpawnError> {
    if let Some(raw) = std::env::var_os(BIN_ENV).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(raw);
        return if is_executable(&path) {
            Ok(path)
        } else if path.components().count() == 1 {
            which::which(&path).map_err(|_| CoreSpawnError::HostMissing { path })
        } else {
            Err(CoreSpawnError::HostMissing { path })
        };
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let beside = dir.join("shards-daemon");
        if is_executable(&beside) {
            return Ok(beside);
        }
    }
    which::which("shards-daemon").map_err(|_| CoreSpawnError::HostMissing {
        path: PathBuf::from("shards-daemon"),
    })
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Start the core in its own process group, with no stdin and both output streams in the log.
fn spawn_core(binary: &Path, config: Option<&Path>, vault: &Path, log: &Path) -> io::Result<Child> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(log)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    let mut command = Command::new(binary);
    command.arg("--service");
    if let Some(config) = config {
        command.arg("--config").arg(config);
    }
    command.arg("--vault").arg(vault);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(file.try_clone()?))
        .stderr(Stdio::from(file))
        .process_group(0);
    command.spawn()
}

/// Kill and reap only the child this process started.
fn reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn manifest_pid(state: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(state.join(MANIFEST_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get("pid")
        .and_then(serde_json::Value::as_u64)
        .map(|pid| pid as u32)
}

/// `<state-dir>/core.log`, best effort: the directory may not exist before a spawn.
fn log_path(vault: &Path) -> PathBuf {
    state_dir(vault).unwrap_or_default().join(LOG_FILE)
}

/// Runtime authority is keyed on the canonical vault within the OS account's home.
pub fn state_dir(vault: &Path) -> Option<PathBuf> {
    let run = default_run_dir();
    run.is_absolute().then(|| run.join(state_key(vault)))
}

fn state_key(vault: &Path) -> String {
    let digest = Sha256::digest(vault.as_os_str().as_encoded_bytes());
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Verify the OS-account home before touching any descendant. Create each missing
/// private directory beneath a verified parent, never via a symlink.
pub fn verify_state_path(state: &Path, create: bool) -> io::Result<()> {
    let run = state
        .parent()
        .ok_or_else(|| io::Error::other("missing runtime directory"))?;
    let shards = run
        .parent()
        .ok_or_else(|| io::Error::other("missing Shards directory"))?;
    let home = shards
        .parent()
        .ok_or_else(|| io::Error::other("missing OS account home"))?;
    let uid = rustix::process::geteuid().as_raw();
    for dir in [home, shards, run, state] {
        let private = dir == run || dir == state;
        let meta = match std::fs::symlink_metadata(dir) {
            Ok(meta) => meta,
            Err(error) if dir != home && error.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(());
                }
                match std::fs::DirBuilder::new().mode(0o700).create(dir) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                std::fs::symlink_metadata(dir)?
            }
            Err(error) => return Err(error),
        };
        let mode = meta.mode();
        if !meta.is_dir()
            || meta.uid() != uid
            || mode & 0o022 != 0
            || (private && mode & 0o077 != 0)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "unsafe daemon runtime directory {}: require an owned, private directory",
                    dir.display()
                ),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn a_stop_outlasts_a_busy_moment_and_a_closed_health_probe() {
        let dir = tempfile::tempdir().unwrap();
        let lock = SpawnLock::try_acquire(dir.path()).unwrap().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let handle = CoreHandle {
            client: CoreClient::loopback(
                "127.0.0.1",
                listener.local_addr().unwrap().port(),
                Some("test-token".into()),
                PathBuf::new(),
                "test-vault".into(),
            ),
            pid: 123,
            spawned: false,
            log: dir.path().join(LOG_FILE),
        };
        let peer = std::thread::spawn(move || {
            let busy = r#"{"kind":"core_busy","message":"core has 1 call(s) in flight"}"#;
            for (status, body) in [("503 Service Unavailable", busy), ("200 OK", "{}")] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line, "POST /api/shutdown HTTP/1.1\r\n");
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                reader.read_exact(&mut [0; 2]).unwrap();
                let length = body.len();
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{body}"
                )
                .unwrap();
            }

            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert_eq!(line, "GET /api/daemon/status HTTP/1.1\r\n");
            drop(stream);
            drop(lock);
        });
        let result = stop_daemon(&handle, &config);
        peer.join().unwrap();
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn a_core_that_is_already_shutting_down_is_not_a_failed_stop() {
        // A stop can race an idle exit or a second `daemon stop`. A busy core is different.
        assert!(!already_stopping(&CoreClientError::Http {
            status: 503,
            kind: Some("core_busy".into())
        }));
        assert!(!already_stopping(&CoreClientError::Http {
            status: 500,
            kind: None
        }));
        assert!(!already_stopping(&CoreClientError::Protocol(
            "something else".into()
        )));
        assert!(already_stopping(&CoreClientError::Protocol(
            "daemon is shutting down".into()
        )));
    }
}
