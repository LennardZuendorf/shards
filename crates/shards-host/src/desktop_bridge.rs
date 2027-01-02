//! Native desktop connection. Only the daemon interprets vault operations and watches files.
use super::{core_service, ui_session::BOOTSTRAP_FILE, CallError, VaultChange};
use serde_json::{json, Value};
use shards::config::{create_first_config, load_config, pinned_outside_vault, resolve_config_path};
use shards::core_client::input_capability;
use shards::core_client::ui::{
    EventReader, NativeAgentClient, StopEvents, NATIVE_AGENT_CAPABILITY, NATIVE_BOOTSTRAP_FILE,
};
use shards::core_client::{CoreClient, CoreClientError, Shape};
use shards::mcp::schema;
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

mod agent;
pub use agent::{AgentLinkSelection, PendingLink};

pub enum BridgeEvent {
    State(&'static str),
    Changed(VaultChange),
}

pub struct DesktopBridge {
    state: Mutex<State>,
    config: PathBuf,
    emit: Box<dyn Fn(BridgeEvent) + Send + Sync>,
}

#[derive(Default)]
struct State {
    selection: u64,
    switching: bool,
    closing: bool,
    active: Option<Binding>,
    error: Option<String>,
}

struct Binding {
    selection: u64,
    vault: PathBuf,
    session: Arc<Session>,
    _events: StopEvents,
}

struct Session {
    workspace: String,
    epoch: u64,
    client: CoreClient,
    capabilities: BTreeSet<String>,
    native: Option<NativeAgentClient>,
    agent_activity: Mutex<agent::Activity>,
    released: AtomicBool,
}

impl Session {
    fn release(&self) -> Result<(), CoreClientError> {
        if self.released.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        if self.native.is_some() {
            return self
                .client
                .clone()
                .with_deadline(Duration::from_secs(6))
                .release_ui();
        }
        self.client.release_ui()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

fn unknown(message: impl Into<String>) -> CallError {
    CallError::Unknown {
        message: message.into(),
    }
}

fn domain(message: impl Into<String>) -> CallError {
    CallError::Domain {
        message: message.into(),
    }
}

/// `$SHARDS_VAULT` (or its legacy spelling) for this process.
pub fn env_vault() -> Option<String> {
    shards::config::env_var(shards::config::ENV_VAULT)
}

/// The folder offered on first run, the same one `shards init` defaults to.
pub fn default_vault() -> PathBuf {
    shards::config::home_path("vault")
}

/// `$SHARDS_VAULT` beats the config file, so a choice of another folder would not show up in
/// this app. Refuse it and say why.
fn follows_env(folder: &Path, env_vault: Option<&str>) -> Result<(), CallError> {
    let Some(pinned) = env_vault else {
        return Ok(());
    };
    let real = |path: &str| {
        let path = shards::spaces::expand_user(path);
        std::fs::canonicalize(&path).unwrap_or(path)
    };
    if folder
        .to_str()
        .is_some_and(|folder| real(folder) == real(pinned))
    {
        return Ok(());
    }
    Err(domain(format!(
        "SHARDS_VAULT is set to {pinned}, so the app stays on that folder. Unset it and reopen Shards to use another one."
    )))
}

fn client_error(e: CoreClientError) -> CallError {
    match e {
        CoreClientError::Refused { envelope, .. } if envelope["kind"] == "domain" => {
            CallError::Domain {
                message: envelope["message"]
                    .as_str()
                    .unwrap_or("daemon refused the call")
                    .into(),
            }
        }
        CoreClientError::Refused { envelope, .. } => CallError::Domain {
            message: envelope.to_string(),
        },
        e => unknown(e.to_string()),
    }
}

impl DesktopBridge {
    pub fn new(
        config: Option<&Path>,
        emit: impl Fn(BridgeEvent) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            config: resolve_config_path(config),
            emit: Box::new(emit),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn connection_state(&self) -> &'static str {
        let state = self.state();
        if state.switching {
            "connecting"
        } else if state.active.is_some() && state.error.is_none() {
            "live"
        } else {
            "offline"
        }
    }

    /// Keep the previous binding until the new daemon has answered health, admitted the UI
    /// and accepted its event subscription. A later selection wins even if this one finishes last.
    pub fn select(self: &Arc<Self>, vault: Option<&Path>) -> Result<PathBuf, CallError> {
        let selection = {
            let mut state = self.state();
            if state.closing {
                return Err(unknown("the desktop is closing"));
            }
            state.selection += 1;
            state.switching = true;
            (self.emit)(BridgeEvent::State("connecting"));
            state.selection
        };
        let result = self.bind(selection, vault);
        let mut state = self.state();
        if state.selection != selection {
            return Err(unknown("vault selection changed"));
        }
        state.switching = false;
        if state.closing {
            return Err(unknown("the desktop is closing"));
        }
        match result {
            Ok((binding, reader)) => {
                let vault = binding.vault.clone();
                let previous = state.active.replace(binding);
                state.error = None;
                (self.emit)(BridgeEvent::State("live"));
                (self.emit)(BridgeEvent::Changed(VaultChange {
                    spaces: Vec::new(),
                    paths: Vec::new(),
                }));
                drop(state);
                drop(previous);
                Self::follow(Arc::downgrade(self), selection, vault.clone(), reader);
                Ok(vault)
            }
            Err(error) => {
                if state.active.is_none() {
                    state.error = Some(error.clone());
                }
                let live = state.active.is_some() && state.error.is_none();
                (self.emit)(BridgeEvent::State(if live { "live" } else { "offline" }));
                Err(unknown(error))
            }
        }
    }

    /// Whether there is a config file at all. A broken one counts: it is never replaced.
    pub fn configured(&self) -> bool {
        self.config.symlink_metadata().is_ok()
    }

    /// Whether "Change folder…" may be offered at all, asked before the dialog opens.
    pub fn can_change_vault(&self, env_vault: Option<&str>) -> Result<(), CallError> {
        if let Some(pinned) = env_vault {
            return Err(domain(format!(
                "SHARDS_VAULT is set to {pinned}, which overrides the config. Unset it and reopen Shards to change the folder."
            )));
        }
        let text = std::fs::read_to_string(&self.config).map_err(|e| domain(e.to_string()))?;
        self.can_move(&text)
    }

    /// A link or a space elsewhere would stay behind, or follow into a folder it was never
    /// set up for. That is a choice for the person to make in the file.
    fn can_move(&self, config_text: &str) -> Result<(), CallError> {
        let pinned = pinned_outside_vault(config_text).map_err(|e| domain(e.to_string()))?;
        if pinned.is_empty() {
            return Ok(());
        }
        Err(domain(format!(
            "The app cannot change the folder because {}. Edit [core].vault_path in {} by hand, and check those settings while you are there.",
            pinned.join(", and "),
            self.config.display()
        )))
    }

    /// Write the first config and connect to its vault. `env_vault` is `$SHARDS_VAULT`.
    /// A failed connection removes the file again, so the person can retry.
    pub fn first_run(
        self: &Arc<Self>,
        folder: &Path,
        name: &str,
        env_vault: Option<&str>,
    ) -> Result<PathBuf, CallError> {
        follows_env(folder, env_vault)?;
        let written =
            create_first_config(&self.config, folder, name).map_err(|e| domain(e.to_string()))?;
        self.select(env_vault.map(Path::new)).inspect_err(|_| {
            if std::fs::read_to_string(&self.config).is_ok_and(|now| now == written.contents) {
                let _ = std::fs::remove_file(&self.config);
            }
        })
    }

    /// Point `[core].vault_path` at another folder and follow it. The config is written first,
    /// because a daemon is bound to the value it was started under; if the new folder cannot
    /// be served, the file goes back byte for byte and the old binding carries on.
    pub fn change_vault(
        self: &Arc<Self>,
        folder: &Path,
        env_vault: Option<&str>,
    ) -> Result<PathBuf, CallError> {
        self.can_change_vault(env_vault)?;
        if !folder.is_dir() {
            return Err(domain(format!("not a folder: {}", folder.display())));
        }
        let value = folder
            .to_str()
            .ok_or_else(|| domain("the folder path is not valid UTF-8"))?;
        let failed = |e: &dyn std::fmt::Display| domain(e.to_string());
        let previous = std::fs::read_to_string(&self.config).map_err(|e| failed(&e))?;
        // Again on the exact text the write below is pinned to.
        self.can_move(&previous)?;
        let revision = shards::ids::sha256_hex(previous.as_bytes());
        shards::cli::admin::write_config_setting(
            &self.config,
            "core.vault_path",
            value,
            Some(&revision),
            None,
        )
        .map_err(|e| failed(&e))?;
        let written = std::fs::read_to_string(&self.config).map_err(|e| failed(&e))?;
        self.select(None).map_err(|error| {
            match shards::storage::atomic::replace_unchanged(
                &self.config,
                &previous,
                Some(&written),
            ) {
                Ok(true) => error,
                _ => {
                    let (CallError::Domain { message } | CallError::Unknown { message }) = &error;
                    domain(format!(
                        "{message}. The config at {} now names {value}; check [core].vault_path.",
                        self.config.display()
                    ))
                }
            }
        })
    }

    fn bind(&self, selection: u64, vault: Option<&Path>) -> Result<(Binding, EventReader), String> {
        let cfg = load_config(Some(&self.config), vault).map_err(|e| e.to_string())?;
        let vault = std::fs::canonicalize(cfg.vault()).map_err(|e| e.to_string())?;
        let root = std::fs::metadata(&vault).map_err(|error| error.to_string())?;
        let client =
            shards::core_connection::connect(&vault, &self.config).map_err(|e| e.to_string())?;
        let state_dir =
            core_service::state_dir(&vault).ok_or("no state directory for this vault")?;
        let client = client
            .admit_ui(&state_dir.join(BOOTSTRAP_FILE))
            .map_err(|e| e.to_string())?;
        // Non-secret UI cache keys. A reconnect drops the conversation, but a draft
        // belongs to the underlying workspace even when its desktop lease changes.
        static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);
        let mut session = Session {
            workspace: shards::ids::sha256_hex(format!("{}:{}", root.dev(), root.ino()).as_bytes()),
            epoch: NEXT_EPOCH.fetch_add(1, Ordering::Relaxed),
            client,
            capabilities: BTreeSet::new(),
            native: None,
            agent_activity: Mutex::default(),
            released: AtomicBool::new(false),
        };
        session.capabilities = session.client.capabilities().map_err(|e| e.to_string())?;
        let (reader, events) = session.client.ui_events().map_err(|e| e.to_string())?;
        session.native = session
            .client
            .native_agent(&state_dir.join(NATIVE_BOOTSTRAP_FILE))
            .ok();
        let current = std::fs::metadata(&vault).map_err(|error| error.to_string())?;
        if (root.dev(), root.ino()) != (current.dev(), current.ino()) {
            return Err("the workspace changed during desktop admission".to_owned());
        }
        Ok((
            Binding {
                selection,
                vault,
                session: Arc::new(session),
                _events: events,
            },
            reader,
        ))
    }

    fn follow(weak: Weak<Self>, selection: u64, vault: PathBuf, mut reader: EventReader) {
        std::thread::spawn(move || loop {
            let next = reader.next_change();
            let Some(bridge) = weak.upgrade() else { return };
            let mut state = bridge.state();
            if state.active.as_ref().map(|b| b.selection) != Some(selection) {
                return;
            }
            match next.and_then(|v| serde_json::from_value(v).map_err(std::io::Error::other)) {
                Ok(change) => (bridge.emit)(BridgeEvent::Changed(change)),
                Err(error) => {
                    state.error = Some(error.to_string());
                    if !state.switching {
                        (bridge.emit)(BridgeEvent::State("offline"));
                    }
                    drop(state);
                    drop(bridge);
                    Self::recover(&weak, selection, &vault);
                    return;
                }
            }
        });
    }

    /// The subscription can reattach after an installation or configuration is repaired. No
    /// previous operation is replayed. A sleeping worker owns neither the bridge nor a lease.
    fn recover(weak: &Weak<Self>, selection: u64, vault: &Path) {
        let mut pause = Duration::from_millis(250);
        while let Some(bridge) = weak.upgrade() {
            if bridge.try_reconnect(selection, vault) {
                return;
            }
            drop(bridge);
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(8));
        }
    }

    fn try_reconnect(self: &Arc<Self>, selection: u64, vault: &Path) -> bool {
        {
            let state = self.state();
            if state.active.as_ref().map(|b| b.selection) != Some(selection) {
                return true;
            }
            if state.switching || state.closing {
                return false;
            }
        }
        let result = self.bind(selection, Some(vault));
        let mut state = self.state();
        if state.active.as_ref().map(|b| b.selection) != Some(selection) {
            return true;
        }
        if state.switching || state.closing {
            return false;
        }
        match result {
            Ok((binding, reader)) => {
                let previous = state.active.replace(binding);
                state.error = None;
                (self.emit)(BridgeEvent::State("live"));
                (self.emit)(BridgeEvent::Changed(VaultChange {
                    spaces: vec![],
                    paths: vec![],
                }));
                drop(state);
                drop(previous);
                Self::follow(Arc::downgrade(self), selection, vault.to_owned(), reader);
                true
            }
            Err(error) => {
                if state.error.as_ref() != Some(&error) {
                    state.error = Some(error);
                    (self.emit)(BridgeEvent::State("offline"));
                }
                false
            }
        }
    }

    fn target(&self) -> Result<(u64, Arc<Session>), CallError> {
        let state = self.state();
        if state.switching {
            return Err(unknown("switching vaults"));
        }
        if let Some(error) = &state.error {
            return Err(unknown(error.clone()));
        }
        let binding = state
            .active
            .as_ref()
            .ok_or_else(|| unknown("no vault daemon connected"))?;
        Ok((binding.selection, binding.session.clone()))
    }

    fn check_selection(&self, generation: u64) -> Result<(), CallError> {
        let state = self.state();
        if state.switching || state.active.as_ref().map(|b| b.selection) != Some(generation) {
            return Err(unknown(
                "vault selection changed; reconcile the result in the original vault",
            ));
        }
        Ok(())
    }

    pub fn call(&self, tool: &str, args: &Value) -> Result<Value, CallError> {
        let (generation, session) = self.target()?;
        // A protocol route reachable only through the generic native IPC command.
        if tool == "/api/capabilities" {
            let mut ids = session.client.capabilities().map_err(client_error)?;
            if session.native.is_some() {
                ids.insert(NATIVE_AGENT_CAPABILITY.to_owned());
            }
            self.check_selection(generation)?;
            return Ok(json!({"value":ids,"list":true}));
        }
        let missing = |ids: &BTreeSet<String>| -> Option<String> {
            if !ids.contains(tool) {
                return Some(tool.to_owned());
            }
            let optional = |key: &str| match super::ui_inputs(tool) {
                Some((_, keys)) => keys.contains(&key),
                None => schema::find(tool).is_some_and(|def| {
                    def.params
                        .iter()
                        .any(|p| p.name == key && !p.kind.is_required())
                }),
            };
            args.as_object()
                .into_iter()
                .flat_map(|map| map.keys())
                .filter(|key| optional(key))
                .map(|key| input_capability(tool, key))
                .find(|id| !ids.contains(id))
        };
        if missing(&session.capabilities).is_some() {
            if let Some(id) = missing(&session.client.capabilities().map_err(client_error)?) {
                return Err(CallError::Domain { message: json!({"kind":"unknown_tool","message":format!("daemon capability unavailable: {id}")}).to_string() });
            }
        }
        let mutates = super::tool_mutates(tool);
        let result = session
            .client
            .clone()
            .with_deadline(Duration::from_secs(if mutates { 30 } else { 5 }))
            .call_shaped(
                tool,
                args,
                Shape::Mcp,
                shards::config::env_var(shards::config::ENV_AGENT).as_deref(),
            );
        self.check_selection(generation)?;
        let reply = result.map_err(|error| {
            if mutates && error.uncertain_reply() {
                return CallError::Domain {
                    message: json!({"kind":"outcome_unknown","code":1,
                    "message":"The daemon response was lost. Re-read the vault before retrying."})
                    .to_string(),
                };
            }
            client_error(error)
        })?;
        let mut value = reply.value;
        if tool == "host_status" && session.native.is_some() && value.is_object() {
            if !Arc::ptr_eq(&session, &self.target()?.1) {
                return Err(unknown("the desktop session changed"));
            }
            value["desktop_workspace"] = json!(session.workspace);
            value["desktop_session"] = json!(session.epoch.to_string());
        }
        Ok(json!({"value":value,"list":reply.list}))
    }

    pub fn openable_path(&self, path: &str) -> Result<PathBuf, CallError> {
        let (generation, session) = self.target()?;
        let result = session.client.ui_open_path(path);
        self.check_selection(generation)?;
        result.map_err(client_error)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn shards_vault_and_the_chosen_folder_match_however_home_is_written() {
        let short = "~/no-such-shards-vault";
        let full = shards::spaces::expand_user(short);
        let full = full.to_str().unwrap();
        for (folder, env_vault) in [(short, short), (short, full), (full, short)] {
            follows_env(Path::new(folder), Some(env_vault)).unwrap();
        }
        follows_env(Path::new("~/another"), Some(short)).unwrap_err();
    }
}
