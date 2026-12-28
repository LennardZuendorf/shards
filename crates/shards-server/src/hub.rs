//! The running hub: the vault, the queue in front of it and the key lookup. The layers in
//! `mcp`, `sync` and `todoist` reach the server through this module only.

use std::sync::Arc;

use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

use crate::env::Env;
use crate::vault::{Faults, SharedVault, StartError, Vault};

/// How many calls may wait for the vault.
const QUEUE: usize = 64;

/// Which of the two key kinds a route takes. A kind never passes for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Agent,
    Device,
}

/// Who a live key belongs to.
#[derive(Clone, Debug)]
pub struct Grant {
    pub id: String,
    pub name: String,
    pub scopes: Vec<String>,
}

/// Find the live key of this kind. It runs with the vault locked, so it must be quick.
pub type Lookup = Arc<dyn Fn(&mut Vault, Kind, &str) -> Option<Grant> + Send + Sync>;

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
    vault: SharedVault,
    waiting: Arc<Semaphore>,
    lookup: Lookup,
    revs: watch::Receiver<u64>,
}

impl Hub {
    /// Open the hub. No keys exist yet, so every agent and device key is refused.
    pub fn open(env: Env, faults: Faults) -> Result<Arc<Hub>, StartError> {
        Hub::open_with(env, faults, Arc::new(|_, _, _| None))
    }

    pub fn open_with(env: Env, faults: Faults, lookup: Lookup) -> Result<Arc<Hub>, StartError> {
        let vault = Vault::open(&env.data, env.max_vault_bytes, faults)?;
        let revs = vault.revs();
        Ok(Arc::new(Hub {
            env,
            vault: Arc::new(tokio::sync::Mutex::new(vault)),
            waiting: Arc::new(Semaphore::new(QUEUE)),
            lookup,
            revs,
        }))
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    /// The head after each commit.
    pub fn revs(&self) -> watch::Receiver<u64> {
        self.revs.clone()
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
    pub(crate) async fn lookup(&self, kind: Kind, key: &str) -> Option<Grant> {
        (self.lookup)(&mut *self.vault.lock().await, kind, key)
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
        drop(self.vault.lock().await);
    }
}
