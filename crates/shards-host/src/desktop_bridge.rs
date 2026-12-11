//! Native desktop connection. Only the daemon interprets vault operations and watches files.
use super::{core_service, ui_session::BOOTSTRAP_FILE, CallError, VaultChange};
use serde_json::{json, Value};
use shards::config::{load_config, resolve_config_path};
use shards::core_client::input_capability;
use shards::core_client::ui::{EventReader, StopEvents};
use shards::core_client::{CoreClient, CoreClientError, Shape};
use shards::mcp::schema;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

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
    client: CoreClient,
    capabilities: BTreeSet<String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.client.release_ui();
    }
}

fn unknown(message: impl Into<String>) -> CallError {
    CallError::Unknown {
        message: message.into(),
    }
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

    /// Persist only the vault which still owns the active binding.
    pub fn if_selected(&self, vault: &Path, write: impl FnOnce()) {
        let state = self.state();
        if !state.switching
            && state
                .active
                .as_ref()
                .is_some_and(|binding| binding.vault == vault)
        {
            write();
        }
    }

    fn bind(&self, selection: u64, vault: Option<&Path>) -> Result<(Binding, EventReader), String> {
        let cfg = load_config(Some(&self.config), vault).map_err(|e| e.to_string())?;
        let vault = std::fs::canonicalize(cfg.vault()).map_err(|e| e.to_string())?;
        let client =
            shards::core_connection::connect(&vault, &self.config).map_err(|e| e.to_string())?;
        let bootstrap = core_service::state_dir(&vault)
            .ok_or("no state directory for this vault")?
            .join(BOOTSTRAP_FILE);
        let client = client.admit_ui(&bootstrap).map_err(|e| e.to_string())?;
        let mut session = Session {
            client,
            capabilities: BTreeSet::new(),
        };
        session.capabilities = session.client.capabilities().map_err(|e| e.to_string())?;
        let (reader, events) = session.client.ui_events().map_err(|e| e.to_string())?;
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
            if state.switching {
                return false;
            }
        }
        let result = self.bind(selection, Some(vault));
        let mut state = self.state();
        if state.active.as_ref().map(|b| b.selection) != Some(selection) {
            return true;
        }
        if state.switching {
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
            let ids = session.client.capabilities().map_err(client_error)?;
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
        Ok(json!({"value":reply.value,"list":reply.list}))
    }

    pub fn openable_path(&self, path: &str) -> Result<PathBuf, CallError> {
        let (generation, session) = self.target()?;
        let result = session.client.ui_open_path(path);
        self.check_selection(generation)?;
        result.map_err(client_error)
    }
}
