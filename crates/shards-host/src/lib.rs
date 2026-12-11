//! Host glue shared by the Tauri app and the browser-mode HTTP server:
//! one generic `call` over `shards::mcp::tools::Server`, and a passive vault watcher.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::string_slice
)]

mod avatar;
pub mod core_service;
pub mod members;
mod schedule;
mod tools;
pub mod uds;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use shards::config::{load_config, resolve_config_path};
use shards::ctx::CallCtx;
use shards::mcp::remote::Principal;
use shards::mcp::tools::Server;
use shards::spaces::Space;

pub use tools::HOST_TOOLS;

pub use schedule::{Scheduler, TICK_EVERY};

/// Error envelope sent to the UI. `Domain` carries shards' agent-facing JSON envelope text.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CallError {
    Domain { message: String },
    Unknown { message: String },
}

/// A forwarded CLI verb that failed: the envelope the linked verb renders, as its JSON text, and
/// the exit status it maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliFailure {
    pub envelope: String,
    pub code: i32,
}

impl CliFailure {
    fn of(error: &shards::ShardsError) -> CliFailure {
        let line = shards::cli::out::json_line(&shards::cli::out::error_envelope(error));
        CliFailure {
            envelope: line.trim_end().to_string(),
            code: error.code(),
        }
    }
}

/// Make the configured human `[core].me` the acting identity of every core verb this process
/// runs, and return it. `None` (and no change) when the config names no `me`.
///
/// The core resolves the actor of a write (task owner, claimer, the Outcome stamp of a finish)
/// from `$SHARDS_AGENT`, then `[core].agent`. The app acts as the human (DECISIONS D4), so the
/// host sets `$SHARDS_AGENT` to `me`, overriding any agent identity the launching shell exported.
/// The env var is process-wide: call this once at process start, before any thread is spawned
/// (the shards-host `main` before its runtime starts, the Tauri `run` before the builder).
pub fn adopt_configured_identity(config: Option<&Path>) -> Option<String> {
    let me = members::read_host_config(&resolve_config_path(config)).me?;
    std::env::set_var(shards::config::ENV_AGENT, &me);
    Some(me)
}

/// `obsidian://open?path=…` for an absolute file path: Obsidian opens the file in whichever of
/// its registered vaults contains it. Every byte outside RFC 3986 "unreserved" is
/// percent-encoded, `/` included.
pub fn obsidian_url(path: &Path) -> String {
    let mut out = String::from("obsidian://open?path=");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Who a `shape=mcp` call acts as.
#[derive(Debug, Clone)]
pub enum Caller {
    /// No `x-shards-actor`: the identity this process resolved.
    Core,
    /// The client's own identity; `None` means it has none.
    Actor(Option<String>),
    /// A remote principal the gateway resolved, carried over the local socket only. The call
    /// runs under its visibility and write rules, exactly as the linked gateway ran it.
    Principal(Principal),
}

/// One vault, one dispatcher. Cheap to clone.
#[derive(Clone)]
pub struct Host {
    server: Arc<Server>,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
}

impl Host {
    pub fn new(config: Option<PathBuf>, vault: Option<PathBuf>) -> Host {
        Host {
            server: Arc::new(Server::new(config.clone(), vault.clone())),
            config,
            vault,
        }
    }

    /// Blocking: run on a blocking thread (spawn_blocking), never on an async executor thread.
    ///
    /// `host_*` names are the UI-only tools this crate implements; every other name is
    /// forwarded to the agent MCP dispatcher unchanged. Both answer `{value, list}`.
    pub fn call(&self, tool: &str, args: &Value) -> Result<Value, CallError> {
        let result = if tool.starts_with("host_") {
            let src = tools::Sources {
                config: self.config.as_deref(),
                vault: self.vault.as_deref(),
            };
            tools::call(&src, tool, args)
        } else {
            self.server
                .call(tool, args)
                .map(|o| (self.annotated(tool, o.value), o.list))
        };
        match result {
            Ok((value, list)) => Ok(json!({ "value": value, "list": list })),
            Err(e) => Err(CallError::Domain {
                message: shards::mcp::tool_error(&e),
            }),
        }
    }

    /// Blocking. The agent shape (`shape=mcp`): the reply `shards::mcp::tools::Server` gives
    /// the linked stdio MCP for the same call, never annotated, so an agent sees the same bytes
    /// through the core as linked. `host_*` names keep their `Host::call` dispatch.
    pub fn call_agent(
        &self,
        tool: &str,
        args: &Value,
        caller: &Caller,
    ) -> Result<Value, CallError> {
        if tool.starts_with("host_") {
            return self.call(tool, args);
        }
        let result = match caller {
            Caller::Core => self.server.call(tool, args),
            // The guide reads no vault: it answers even when no config loads, as linked.
            Caller::Actor(_) if tool == "shards_guide" => self.server.call(tool, args),
            Caller::Actor(actor) => load_config(self.config.as_deref(), self.vault.as_deref())
                .and_then(|mut cfg| {
                    cfg.core.agent = actor.clone().filter(|a| !a.trim().is_empty());
                    self.server.call_with(cfg, tool, args)
                }),
            Caller::Principal(principal) => {
                load_config(self.config.as_deref(), self.vault.as_deref()).and_then(|cfg| {
                    self.server.call_in(
                        &CallCtx {
                            cfg: Arc::new(cfg),
                            principal: Some(principal.clone()),
                        },
                        tool,
                        args,
                    )
                })
            }
        };
        match result {
            Ok(outcome) => Ok(json!({ "value": outcome.value, "list": outcome.list })),
            Err(e) => Err(CallError::Domain {
                message: shards::mcp::tool_error(&e),
            }),
        }
    }

    /// Whether this vault's own configuration declares `actor`: a `[tasks].collections` entry
    /// or a `[[members]]` id. A principal whose actor this core does not know is refused, never
    /// run as an anonymous local call; an open roster declares no one.
    pub fn declares(&self, actor: &str) -> bool {
        if actor.trim().is_empty() {
            return false;
        }
        let Ok(cfg) = load_config(self.config.as_deref(), self.vault.as_deref()) else {
            return false;
        };
        cfg.tasks.collections.iter().any(|c| c == actor)
            || members::read_host_config(&self.config_path())
                .members
                .iter()
                .any(|m| m.id == actor)
    }

    /// Blocking. One forwarded CLI verb (`shape=cli`): decode the tool arguments back into the
    /// parsed command, run the linked verb as `actor` with its output captured, and answer the
    /// bytes the linked CLI would have printed. This path never annotates: `source` and
    /// `sync_state` are desktop fields, and the CLI's `--json` carries neither.
    ///
    /// `actor` replaces the identity this process resolved (the spawner's `$SHARDS_AGENT`, or
    /// `[core].me`): a forwarded write acts as the client that sent it. `None` means the client
    /// has no identity, and the verb runs without one.
    pub fn call_cli(
        &self,
        tool: &str,
        args: &Value,
        actor: Option<&str>,
    ) -> Result<Value, CliFailure> {
        let (globals, command) =
            shards::cli::forward::decode(tool, args).map_err(|e| CliFailure::of(&e))?;
        let mut cfg = load_config(self.config.as_deref(), self.vault.as_deref())
            .map_err(|e| CliFailure::of(&e))?;
        cfg.core.agent = actor.map(str::to_string);
        let mut ctx = shards::ctx::Ctx::with_config(globals, cfg, false);
        let (result, captured) =
            shards::cli::out::capture(|| shards::cli::dispatch(&mut ctx, command));
        let exit = result.map_err(|e| CliFailure::of(&e))?;
        let value =
            serde_json::from_str::<Value>(captured.stdout.trim_end()).unwrap_or(Value::Null);
        Ok(json!({
            "value": value,
            "list": value.is_array(),
            "shape": "cli",
            "stdout": captured.stdout,
            "stderr": captured.stderr,
            "exit": exit,
        }))
    }

    /// The canonical path of a regular file inside one of this vault's enabled space roots, for
    /// the "Open in" actions. Relative paths, directories, missing files and anything that
    /// resolves outside every root (`..`, symlinks) are refused.
    pub fn openable_path(&self, path: &str) -> Result<PathBuf, CallError> {
        let refuse = |why: &str| CallError::Unknown {
            message: format!("cannot open {path}: {why}"),
        };
        if !Path::new(path).is_absolute() {
            return Err(refuse("not an absolute path"));
        }
        let real = std::fs::canonicalize(path).map_err(|_| refuse("no such file"))?;
        if !real.is_file() {
            return Err(refuse("not a file"));
        }
        let inside = self
            .roots()
            .into_iter()
            .any(|(_, root)| std::fs::canonicalize(&root).is_ok_and(|r| real.starts_with(r)));
        if inside {
            Ok(real)
        } else {
            Err(refuse("outside the vault"))
        }
    }

    /// The desktop's task reads carry two derived fields the agent tools do not: `source` and
    /// `sync_state` (see `shards::todoist::linkstate`). They are added here, on the host side of
    /// the dispatcher, so the agent MCP schema and replies stay unchanged. Only `shards_task_list`
    /// and `shards_task_get` are annotated. A config that no longer loads leaves the reply as is.
    fn annotated(&self, tool: &str, mut value: Value) -> Value {
        if matches!(tool, "shards_task_list" | "shards_task_get") {
            if let Ok(cfg) = load_config(self.config.as_deref(), self.vault.as_deref()) {
                shards::todoist::linkstate::annotate(&cfg, &mut value);
            }
        }
        value
    }

    /// The config file this host reads (`--config`, `$SHARDS_CONFIG_PATH`, then the default).
    pub fn config_path(&self) -> PathBuf {
        resolve_config_path(self.config.as_deref())
    }

    /// The config and vault overrides this host was built with, for the background scheduler:
    /// it reloads the config each tick so a token saved in the app is seen without a restart.
    pub(crate) fn sources(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        (self.config.clone(), self.vault.clone())
    }

    /// The resolved vault root, when the config loads.
    pub fn vault_root(&self) -> Option<PathBuf> {
        load_config(self.config.as_deref(), self.vault.as_deref())
            .ok()
            .map(|c| c.vault().to_path_buf())
    }

    /// Every enabled space root, deduplicated, with the space name.
    pub fn roots(&self) -> Vec<(String, PathBuf)> {
        let Ok(cfg) = load_config(self.config.as_deref(), self.vault.as_deref()) else {
            return Vec::new();
        };
        let mut out: Vec<(String, PathBuf)> = Vec::new();
        for space in Space::ALL {
            if let Ok(root) = cfg.root(space) {
                if !out.iter().any(|(_, r)| r == root) {
                    out.push((space.name().to_string(), root.to_path_buf()));
                }
            }
        }
        out
    }
}

/// The batched payload of one `vault://changed` event.
#[derive(Debug, Clone, Serialize)]
pub struct VaultChange {
    pub spaces: Vec<String>,
    pub paths: Vec<String>,
}

/// Same rule as shards' private `cli::watch::interesting` (watch.rs:94-115): only
/// create/modify/remove, no directories, and no dot-path component below a root.
/// Skipping dot paths is what stops `.locks/` writes (and read-triggered events) from looping.
pub fn interesting(kind: &notify::EventKind, path: &Path, roots: &[PathBuf]) -> bool {
    use notify::EventKind;
    if !matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    ) {
        return false;
    }
    if path.is_dir() {
        return false;
    }
    let relative = roots
        .iter()
        .filter_map(|root| path.strip_prefix(root).ok())
        .min_by_key(|rest| rest.components().count())
        .unwrap_or_else(|| Path::new(path.file_name().unwrap_or(path.as_os_str())));
    !relative
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

/// Start a passive observer (no lock, no reconcile). Calls `emit` once per debounce tick
/// with every interesting path. Returns the debouncer: drop it to stop watching.
/// A running vault watcher; dropping it stops watching.
pub type Watcher = notify_debouncer_full::Debouncer<
    notify::RecommendedWatcher,
    notify_debouncer_full::RecommendedCache,
>;

pub fn watch<F>(host: &Host, debounce: Duration, emit: F) -> notify::Result<Watcher>
where
    F: Fn(VaultChange) + Send + 'static,
{
    let named = host.roots();
    let roots: Vec<PathBuf> = named.iter().map(|(_, r)| r.clone()).collect();
    let roots_cb = roots.clone();
    let mut debouncer = notify_debouncer_full::new_debouncer(
        debounce,
        None,
        move |res: notify_debouncer_full::DebounceEventResult| {
            let Ok(events) = res else { return };
            let mut paths: Vec<PathBuf> = Vec::new();
            for ev in events {
                for p in &ev.event.paths {
                    if roots_cb.iter().any(|root| p.starts_with(root))
                        && interesting(&ev.event.kind, p, &roots_cb)
                        && !paths.contains(p)
                    {
                        paths.push(p.clone());
                    }
                }
            }
            if paths.is_empty() {
                return;
            }
            let mut spaces: Vec<String> = Vec::new();
            for p in &paths {
                if let Some((name, _)) = named.iter().find(|(_, r)| p.starts_with(r)) {
                    if !spaces.contains(name) {
                        spaces.push(name.clone());
                    }
                }
            }
            emit(VaultChange {
                spaces,
                paths: paths.iter().map(|p| p.display().to_string()).collect(),
            });
        },
    )?;
    let mut targets = Vec::new();
    for root in &roots {
        let mut target = root.clone();
        while !target.exists() {
            let Some(parent) = target.parent() else { break };
            target = parent.to_path_buf();
        }
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    let candidates = targets.clone();
    targets.retain(|candidate| {
        !candidates
            .iter()
            .any(|other| other != candidate && candidate.starts_with(other))
    });
    for target in targets {
        debouncer.watch(&target, notify::RecursiveMode::Recursive)?;
    }
    Ok(debouncer)
}
