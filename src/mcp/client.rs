//! The stdio MCP's route to the vault's resident core.
//!
//! Resolution runs once per session, at `initialize` (or at the first `tools/call` when a
//! client skips it), in the order `tech-resident-core-transport.md` fixes:
//!
//! 1. `SHARDS_CORE=off` → the linked [`super::tools::Server`] for the whole session. No
//!    discovery, no spawn.
//! 2. `SHARDS_HOST_URL` → that pinned endpoint, with the CLI's token precedence. No discovery,
//!    no spawn.
//! 3. Otherwise → [`ensure_core`]. `Disabled` and `HostMissing` mean no core can exist: one
//!    stderr notice, then linked for this session. Any other failure means a core exists but
//!    refuses, mismatches or wedges: every `tools/call` answers its error envelope and re-runs
//!    the spawn protocol on the next call. It never falls back to the linked core.
//!
//! A session never switches mid-way: one that started linked stays linked. A call whose
//! connection failed before a byte was sent re-runs the spawn protocol once and answers its own
//! `core_unavailable` envelope; the call is not resent, and the next one reaches the respawned
//! core. A call that failed after the body was sent may have landed, so a mutation reports
//! `outcome_unknown` and is never resent.
//!
//! Replies render through [`super::errors`], the code the linked path uses, so an agent sees
//! the same bytes on both paths for the same vault.

use std::path::PathBuf;

use serde_json::Value as Json;

use super::errors;
use crate::cli::forward;
use crate::config::{load_config, resolve_config_path};
use crate::core_client::{CoreClient, CoreClientError, Shape};
use crate::core_spawn::{ensure_core, CoreHandle, CoreSpawnError};
use crate::error::ShardsError;

/// What the session does with one `tools/call`.
pub enum Dispatch {
    /// Run it on the linked server.
    Linked,
    /// The `tools/call` result the core (or its failure) produced.
    Answered(Json),
}

enum State {
    /// Not resolved: no `initialize` yet, or the config did not load when it came. A call in
    /// this state runs linked, which answers the config's own error and touches no vault.
    Pending,
    /// The linked core, for the rest of the session.
    Linked,
    /// A core answered. `spawn` is `(vault, config)` for the one permitted re-run of the
    /// spawn protocol; `None` for a pinned endpoint.
    Core {
        client: CoreClient,
        pid: Option<u32>,
        spawn: Option<(PathBuf, PathBuf)>,
    },
    /// A core exists but refused, mismatched or wedged: fail closed, re-running the spawn
    /// protocol on every call until it answers.
    Broken { vault: PathBuf, config: PathBuf },
    /// `SHARDS_HOST_URL` does not parse: every call answers this validation error.
    Invalid(String),
}

/// One stdio session's route.
pub struct Route {
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
    client_name: Option<String>,
    state: State,
}

impl Route {
    /// An unresolved route for the server's `--config` and `--vault`.
    pub fn new(config: Option<PathBuf>, vault: Option<PathBuf>) -> Route {
        Route {
            config,
            vault,
            client_name: None,
            state: State::Pending,
        }
    }

    /// Record `clientInfo.name`: the linked server's default harness for a session claim,
    /// which a forwarded call states explicitly instead.
    pub fn set_client_name(&mut self, name: Option<String>) {
        self.client_name = name;
    }

    /// Pick the route for this session. Only a pending route resolves, so a session never
    /// switches once it has one.
    pub fn resolve(&mut self) {
        if !matches!(self.state, State::Pending) {
            return;
        }
        if forward::core_off() {
            self.state = State::Linked;
            return;
        }
        let Ok(cfg) = load_config(self.config.as_deref(), self.vault.as_deref()) else {
            return;
        };
        let vault = cfg.vault().to_path_buf();
        match forward::pinned(&vault) {
            Err(error) => {
                self.state = State::Invalid(error.to_string());
                return;
            }
            Ok(Some(client)) => {
                self.state = State::Core {
                    client,
                    pid: None,
                    spawn: None,
                };
                return;
            }
            Ok(None) => {}
        }
        let config = resolve_config_path(self.config.as_deref());
        self.state = match ensure_core(&vault, Some(&config)) {
            Ok(handle) => core_state(&handle, vault, config),
            Err(CoreSpawnError::Disabled) => State::Linked,
            Err(error @ CoreSpawnError::HostMissing { .. }) => {
                // The one fallback: no core can exist, so the linked core is the only writer.
                eprintln!("shards-mcp: no resident core ({error}); this session runs in-process");
                State::Linked
            }
            Err(error) => {
                eprintln!("shards-mcp: resident core refused this session: {error}");
                State::Broken { vault, config }
            }
        };
    }

    /// Route one `tools/call` whose name is mounted and whose arguments are an object.
    pub fn call(&mut self, name: &str, arguments: &Json) -> Dispatch {
        self.resolve();
        if let State::Broken { vault, config } = &self.state {
            let (vault, config) = (vault.clone(), config.clone());
            match ensure_core(&vault, Some(&config)) {
                Ok(handle) => self.state = core_state(&handle, vault, config),
                Err(error) => return answered(&forward::spawn_error(error)),
            }
        }
        match &self.state {
            State::Pending | State::Linked => return Dispatch::Linked,
            State::Invalid(message) => {
                return answered(&ShardsError::Validation(message.clone()));
            }
            State::Broken { .. } | State::Core { .. } => {}
        }
        let State::Core { client, pid, spawn } = &self.state else {
            return Dispatch::Linked;
        };
        let (client, pid, spawn) = (client.clone(), *pid, spawn.clone());
        let args = with_default_harness(name, arguments, self.client_name.as_deref());
        // The invoking identity, resolved as the linked server would: the core replaces its own
        // with it, and an empty value means this session has none.
        let actor = load_config(self.config.as_deref(), self.vault.as_deref())
            .ok()
            .and_then(|cfg| cfg.agent().map(str::to_string))
            .unwrap_or_default();
        let deadline = forward::deadline(name, forward::timeout_override().as_deref());
        let result = client.clone().with_deadline(deadline).call_shaped(
            name,
            &args,
            Shape::Mcp,
            Some(&actor),
        );
        match result {
            Ok(reply) => Dispatch::Answered(errors::success(&reply.value, reply.list)),
            Err(error) if error.before_send() => answered(&self.reconnect(&client, spawn, error)),
            Err(CoreClientError::Timeout { deadline }) if forward::mutating(name) => answered(
                &outcome_unknown(name, &format!("within {} ms", deadline.as_millis())),
            ),
            Err(CoreClientError::Timeout { deadline }) => {
                answered(&ShardsError::CoreTimeout(format!(
                    "resident core at {} (pid {}) did not answer {name} within {} ms; stop it \
                     with `shards core stop`, then retry",
                    client.endpoint().display(),
                    pid.map_or_else(|| "unknown".to_string(), |pid| pid.to_string()),
                    deadline.as_millis()
                )))
            }
            Err(error @ (CoreClientError::Unreachable { .. } | CoreClientError::Protocol(_)))
                if forward::mutating(name) =>
            {
                answered(&outcome_unknown(name, &format!("({error})")))
            }
            Err(error) => answered(&forward::client_error(error)),
        }
    }

    /// The connection failed before a byte was sent. Re-run the spawn protocol once so the
    /// next call reaches a live core, and answer this call's own error: it is never resent.
    fn reconnect(
        &mut self,
        client: &CoreClient,
        spawn: Option<(PathBuf, PathBuf)>,
        error: CoreClientError,
    ) -> ShardsError {
        let endpoint = client.endpoint().display().to_string();
        let Some((vault, config)) = spawn else {
            return ShardsError::CoreUnavailable(format!(
                "{error}; start the core {endpoint} names, or unset {} to use the local core",
                forward::ENV_URL
            ));
        };
        match ensure_core(&vault, Some(&config)) {
            Ok(handle) => {
                let pid = handle.pid();
                self.state = core_state(&handle, vault, config);
                ShardsError::CoreUnavailable(format!(
                    "{error}; the resident core was restarted (pid {pid}); the call was not \
                     sent, so retry it"
                ))
            }
            Err(spawn_error) => {
                self.state = State::Broken { vault, config };
                ShardsError::CoreUnavailable(format!(
                    "{error}; restarting it failed: {spawn_error}; run `shards core start`, or \
                     install `shards-host` beside `shards`"
                ))
            }
        }
    }
}

fn core_state(handle: &CoreHandle, vault: PathBuf, config: PathBuf) -> State {
    State::Core {
        client: handle.client().clone(),
        pid: Some(handle.pid()),
        spawn: Some((vault, config)),
    }
}

fn answered(error: &ShardsError) -> Dispatch {
    Dispatch::Answered(errors::failure(error))
}

/// A mutation the core may have applied: never resent, and never reported as "not written".
fn outcome_unknown(tool: &str, detail: &str) -> ShardsError {
    ShardsError::OutcomeUnknown(format!(
        "resident core did not answer {tool} {detail}; the write may have landed; re-read the \
         entity before retrying"
    ))
}

/// The linked server defaults a session claim's `harness` from `clientInfo.name`; the core
/// never saw `initialize`, so a forwarded call states that default explicitly.
fn with_default_harness(tool: &str, arguments: &Json, client_name: Option<&str>) -> Json {
    let mut args = arguments.clone();
    let Some(name) = client_name else {
        return args;
    };
    if !matches!(
        tool,
        "shards_task_claim" | "shards_task_release" | "shards_task_next"
    ) {
        return args;
    }
    if let Some(map) = args.as_object_mut() {
        let has_session = map.get("session").is_some_and(Json::is_string);
        let has_harness = map.get("harness").is_some_and(|value| !value.is_null());
        if has_session && !has_harness {
            map.insert(
                "harness".into(),
                Json::String(crate::domain::claim_session::harness_from_client(name)),
            );
        }
    }
    args
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_session_claim_states_the_client_harness_the_linked_server_would_default() {
        let args = json!({"task_id": "t-1", "session": "s1"});
        assert_eq!(
            with_default_harness("shards_task_claim", &args, Some("claude-code")),
            json!({"task_id": "t-1", "session": "s1", "harness": "claude-code"})
        );
        let explicit = json!({"session": "s1", "harness": "codex"});
        assert_eq!(
            with_default_harness("shards_task_claim", &explicit, Some("claude-code")),
            explicit
        );
        let null = json!({"session": "s1", "harness": null});
        assert_eq!(
            with_default_harness("shards_task_next", &null, Some("codex-mcp-client"))["harness"],
            "codex"
        );
        let plain = json!({"task_id": "t-1"});
        assert_eq!(
            with_default_harness("shards_task_claim", &plain, Some("codex")),
            plain
        );
        assert_eq!(
            with_default_harness("shards_task_list", &args, Some("codex")),
            args
        );
        assert_eq!(with_default_harness("shards_task_claim", &args, None), args);
    }

    #[test]
    fn a_failed_mutation_is_outcome_unknown_and_never_not_written() {
        let error = outcome_unknown("shards_task_new", "within 30000 ms");
        assert_eq!(error.kind(), "outcome_unknown");
        assert_eq!(error.code(), 1);
        assert!(error.to_string().contains("may have landed"), "{error}");
    }
}
