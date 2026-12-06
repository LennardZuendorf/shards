//! Spawn the resident core when no core serves the vault yet.
//!
//! Phase 2 of the resident-core rollout: [`ensure_core`] connects to the per-vault core and,
//! when none answers, takes the vault's `core.lock`, starts `shards-host --service` detached
//! and polls `GET /api/health` until the core is ready. A consumer that loses the lock race
//! only polls: two consumers never produce two cores.
//!
//! The spawner holds the lock only across the decision and the spawn. The core itself takes
//! the same lock before it binds, so the parent must release it or the child could never
//! become the vault's core. The core's own `flock` remains the single-instance guarantee.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core_client::{CoreClient, CoreClientError, Health};

/// How long a spawned core may take to answer health.
pub const SPAWN_BUDGET: Duration = Duration::from_secs(2);

/// How often the readiness condition is polled during the budget.
pub const SPAWN_POLL: Duration = Duration::from_millis(5);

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
    /// `SHARDS_CORE=off`: the caller runs the linked core in-process.
    #[error("resident core is disabled by SHARDS_CORE=off")]
    Disabled,
    /// No `shards-host` beside this executable or on `PATH`.
    #[error("cannot find `shards-host` at {}; install it beside `shards` or on PATH", path.display())]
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
pub fn ensure_core(
    vault: &Path,
    config: Option<&Path>,
) -> Result<CoreHandle, CoreSpawnError> {
    let _ = (vault, config);
    unimplemented!("phase 2: the resident-core spawn protocol")
}
