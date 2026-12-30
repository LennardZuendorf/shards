//! The running hub: the vault, the queue in front of it and the key lookup. The layers in
//! `mcp`, `sync` and `todoist` reach the server through this module only.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use shards::mcp::ToolProfile;
use tokio::sync::{watch, Notify, OwnedSemaphorePermit, Semaphore};

use crate::env::Env;
use crate::keys;
use crate::vault::{now_ms, Faults, StartError};

pub(crate) use crate::bridge;
pub(crate) use crate::http::problem as refused;
pub(crate) use crate::http::{bearer, json_object};
pub use crate::keys::principal;
pub(crate) use crate::vault::Record;
pub use crate::vault::{SharedVault, TodoistSettings, Vault, WriteError};

/// How many calls may wait for the vault.
const QUEUE: usize = 64;

const CALLS_PER_MINUTE: u32 = 300;

/// Which of the two key kinds a route takes. A kind never passes for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Agent,
    Device,
}

/// Who a live key belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub profile: ToolProfile,
}

/// Find the live key of this kind. It runs with the vault locked, so it must be quick.
pub type Lookup =
    Arc<dyn Fn(&mut Vault, Kind, &str) -> rusqlite::Result<Option<Grant>> + Send + Sync>;

/// One of the queue places. It is free again when the call starts, or when this is dropped.
#[derive(Clone)]
pub struct Slot {
    _place: Arc<OwnedSemaphorePermit>,
}

/// Every queue place is taken.
#[derive(Debug)]
pub struct Busy;

/// The call panicked.
#[derive(Debug)]
pub struct Failed;

pub struct Hub {
    env: Env,
    pub(crate) bridge: crate::bridge::Bridge,
    vault: SharedVault,
    waiting: Arc<Semaphore>,
    lookup: Lookup,
    revs: watch::Receiver<u64>,
    /// Sent after a key was revoked, so open streams look theirs up again.
    revocations: watch::Sender<()>,
    /// True once the server stops. Every open stream holds a receiver.
    closing: watch::Sender<bool>,
    stopping: Arc<AtomicBool>,
    /// Sent when the time of the next Todoist run changed.
    todoist_wake: Notify,
    /// Held by the one Todoist run.
    todoist_turn: tokio::sync::Mutex<()>,
    /// Per key: the minute it last called in, and how often.
    calls: Mutex<HashMap<String, (u64, u32)>>,
}

impl Hub {
    /// Open the hub with the keys in its database.
    pub fn open(env: Env, faults: Faults) -> Result<Arc<Hub>, StartError> {
        let lookup: Lookup =
            Arc::new(|vault, kind, key| keys::lookup(vault.key_table(), key, kind, now_ms()));
        Hub::open_with(env, faults, lookup)
    }

    pub fn open_with(env: Env, faults: Faults, lookup: Lookup) -> Result<Arc<Hub>, StartError> {
        let vault = Vault::open(&env.data, env.max_vault_bytes, faults)?;
        let revs = vault.revs();
        Ok(Arc::new(Hub {
            env,
            bridge: Default::default(),
            vault: Arc::new(tokio::sync::Mutex::new(vault)),
            waiting: Arc::new(Semaphore::new(QUEUE)),
            lookup,
            revs,
            revocations: watch::Sender::new(()),
            closing: watch::Sender::new(false),
            stopping: Arc::default(),
            calls: Mutex::default(),
            todoist_wake: Notify::new(),
            todoist_turn: tokio::sync::Mutex::new(()),
        }))
    }

    /// The vault itself, for work that takes the lock more than once.
    pub(crate) fn vault(&self) -> SharedVault {
        self.vault.clone()
    }

    pub(crate) fn todoist_wake(&self) -> &Notify {
        &self.todoist_wake
    }

    /// Taken for a whole Todoist run, always before the vault.
    pub(crate) fn todoist_turn(&self) -> &tokio::sync::Mutex<()> {
        &self.todoist_turn
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    /// The head after each commit.
    pub fn revs(&self) -> watch::Receiver<u64> {
        self.revs.clone()
    }

    /// Tell the open streams that a key was revoked.
    pub(crate) fn revoked(&self) {
        self.revocations.send_replace(());
    }

    /// Changes after each revocation.
    pub(crate) fn revocations(&self) -> watch::Receiver<()> {
        self.revocations.subscribe()
    }

    /// Turns true when the server stops. Hold it for as long as the stream is open.
    pub(crate) fn closing(&self) -> watch::Receiver<bool> {
        self.closing.subscribe()
    }

    /// Ask every stream to close, and wait until each one has.
    pub(crate) async fn close_streams(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.closing.send_replace(true);
        {
            let _vault = self.vault.lock().await;
            self.bridge.close();
        }
        self.closing.closed().await;
    }

    /// True once the server stops. For blocking work, which must not hold up the streams.
    pub(crate) fn stopping(&self) -> Arc<AtomicBool> {
        self.stopping.clone()
    }

    /// Count a call of this key. False once it has made 300 in this minute.
    pub fn admit(&self, key_id: &str) -> bool {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let minute = since.map_or(0, |since| since.as_secs() / 60);
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = calls.entry(key_id.to_string()).or_default();
        if seen.0 != minute {
            *seen = (minute, 0);
        }
        seen.1 = seen.1.saturating_add(1);
        seen.1 <= CALLS_PER_MINUTE
    }

    pub fn reserve(&self) -> Result<Slot, Busy> {
        let place = self.waiting.clone().try_acquire_owned().map_err(|_| Busy)?;
        Ok(Slot {
            _place: Arc::new(place),
        })
    }

    /// Run one call on the vault, on a blocking thread. A call that has started finishes even
    /// when the caller goes away.
    pub async fn call<T: Send + 'static>(
        &self,
        slot: Slot,
        f: impl FnOnce(&mut Vault) -> T + Send + 'static,
    ) -> Result<T, Failed> {
        let mut vault = self.vault.clone().lock_owned().await;
        drop(slot);
        tokio::task::spawn_blocking(move || f(&mut vault))
            .await
            .map_err(|_| Failed)
    }

    /// Look a key up, outside the queue.
    pub(crate) async fn lookup(&self, kind: Kind, key: &str) -> rusqlite::Result<Option<Grant>> {
        (self.lookup)(&mut *self.vault.lock().await, kind, key)
    }

    /// Validate the admitted key again under the same vault lock as dispatch.
    pub(crate) fn confirms(
        &self,
        vault: &mut Vault,
        kind: Kind,
        key: &str,
        granted: &Grant,
    ) -> rusqlite::Result<bool> {
        Ok((self.lookup)(vault, kind, key)?.as_ref() == Some(granted))
    }

    /// Whether every committed write is on the volume and SQLite answers.
    pub(crate) async fn healthy(&self) -> bool {
        let vault = self.vault.lock().await;
        vault.healthy() && vault.epoch().is_ok()
    }

    /// Retry what an earlier call left unfinished: a pending journal or a restore.
    pub(crate) async fn retry(&self) {
        let mut vault = self.vault.clone().lock_owned().await;
        if vault.healthy() {
            return;
        }
        let retried = tokio::task::spawn_blocking(move || {
            // A commit that only restores answers `Storage`: health says whether it worked.
            let result = vault.commit();
            if !vault.healthy() {
                eprintln!("shards-server: the vault is still unavailable: {result:?}");
            }
        });
        if retried.await.is_err() {
            eprintln!("shards-server: the retry failed");
        }
    }

    /// Wait for the running call and its commit.
    pub(crate) async fn settle(&self) {
        // A Todoist run lets the vault go during a request: wait until it has ended.
        let _run = self.todoist_turn.lock().await;
        drop(self.vault.lock().await);
    }
}
