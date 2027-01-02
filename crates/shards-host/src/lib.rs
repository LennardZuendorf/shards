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

pub mod agent_sessions;
mod avatar;
mod binding;
pub mod core_service;
pub mod desktop_bridge;
pub mod members;
pub mod network;
mod remote_server;
mod schedule;
pub mod sync_loop;
mod tools;
pub mod uds;
pub mod ui_session;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use shards::config::{load_config, resolve_config_path};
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

/// A surface cannot discover or call operations whose owning space is disabled.
pub fn tool_space(tool: &str) -> Option<Space> {
    let name = tool
        .strip_prefix("shards_")
        .or_else(|| tool.strip_prefix("host_"))?;
    match name.split('_').next()? {
        "note" | "notes" | "project" | "projects" => Some(Space::Notes),
        "task" => Some(Space::Tasks),
        "memory" => Some(Space::Memories),
        "scratch" => Some(Space::Scratch),
        "asset" => Some(Space::Assets),
        _ => None,
    }
}

/// The same write classification drives daemon job recovery and desktop response-loss handling.
pub fn tool_mutates(tool: &str) -> bool {
    if let Some(def) = shards::mcp::schema::find(tool) {
        return def.ann != shards::mcp::schema::Ann::ReadOnly;
    }
    !matches!(
        tool,
        "host_status"
            | "host_notes_browse"
            | "host_note_read"
            | "host_members"
            | "host_projects"
            | "host_dashboard"
            | "host_todoist_status"
            | "host_hub_status"
            | "host_hub_check"
            | "host_hub_token_list"
            | "host_hub_todoist_credential_status"
    )
}

/// Wire inputs for the private UI methods. Value types and required fields are checked by
/// the existing host implementations; an unsupported field is never silently discarded.
pub fn ui_inputs(tool: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    if !HOST_TOOLS.contains(&tool) {
        return None;
    }
    Some(match tool {
        "host_config_set" => (&["key", "value"], &["expected_revision"]),
        "host_project_update" => (
            &["id"],
            &[
                "title", "color", "icon", "archived", "order", "sections", "renames",
            ],
        ),
        "host_todoist_token_set" | "host_todoist_connect" => (&["token"], &[]),
        "host_hub_check" => (&[], &["url"]),
        "host_hub_link" => (
            &[
                "vault",
                "url",
                "device",
                "expected_owner",
                "admin_secret",
                "todoist_configured",
            ],
            &[],
        ),
        "host_hub_sync_now" => (&["vault", "url"], &[]),
        "host_hub_unlink" => (&["vault", "url"], &["force"]),
        "host_hub_token_list" | "host_hub_todoist_credential_status" => {
            (&["url", "admin_secret"], &["vault"])
        }
        "host_hub_token_create" => (
            &["vault", "url", "admin_secret", "agent", "days", "read_only"],
            &[],
        ),
        "host_hub_token_revoke" => (&["vault", "url", "admin_secret", "id"], &[]),
        "host_hub_todoist_set_credential" => (
            &["vault", "url", "admin_secret", "token"],
            &["override_deployment"],
        ),
        "host_note_read" => (&["path"], &[]),
        "host_task_delete" | "host_note_delete" | "host_memory_forget" => (&["id"], &[]),
        "host_scratch_clear" => (&["name"], &["agent"]),
        "host_restore" => (&["path", "content"], &[]),
        "host_task_set_body"
        | "host_note_set_body"
        | "host_memory_set_body"
        | "host_memory_update_body" => (&["id", "body"], &["expect_sha256"]),
        _ => (&[], &[]),
    })
}

/// One vault, one dispatcher. Cheap to clone.
#[derive(Clone)]
pub struct Host {
    server: Arc<Server>,
    binding: Option<Arc<binding::Binding>>,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
}

impl Host {
    pub fn new(config: Option<PathBuf>, vault: Option<PathBuf>) -> Host {
        Host {
            server: Arc::new(Server::new(config.clone(), vault.clone()).with_desktop_reads()),
            binding: None,
            config,
            vault,
        }
    }

    /// Bind the daemon to one initial authority. Ordinary config edits are loaded
    /// into a fresh snapshot; changing the vault, root identities or grants needs a restart.
    pub fn bind(config: Option<PathBuf>, vault: Option<PathBuf>) -> shards::Result<Host> {
        let config_path = resolve_config_path(config.as_deref()).canonicalize()?;
        let binding = binding::Binding::new(&config_path, vault.as_deref())?;
        let mut host = Self::new(Some(config_path), vault);
        host.binding = Some(Arc::new(binding));
        Ok(host)
    }

    fn snapshot(&self) -> shards::Result<binding::Snapshot> {
        match &self.binding {
            Some(binding) => binding.snapshot(),
            None => Ok(binding::Snapshot {
                config: load_config(self.config.as_deref(), self.vault.as_deref())?,
                members: members::read_host_config(&self.config_path()),
            }),
        }
    }

    /// The complete validated config for one operation, including scheduled work.
    pub fn admitted_config(&self) -> shards::Result<shards::config::Config> {
        self.snapshot().map(|snapshot| snapshot.config)
    }

    /// Remember roots created lazily by admitted work before its result becomes visible.
    /// A concurrent external replacement is reported by the next admission.
    pub fn observe_created_roots(&self) {
        if let Some(binding) = &self.binding {
            let _ = binding.check_directories();
        }
    }

    /// Blocking: run on a blocking thread (spawn_blocking), never on an async executor thread.
    ///
    /// `host_*` names are the UI-only tools this crate implements; every other name is
    /// forwarded to the agent MCP dispatcher unchanged. Both answer `{value, list}`.
    pub fn call(&self, tool: &str, args: &Value) -> Result<Value, CallError> {
        self.call_ui(tool, args, None)
    }

    /// The UI's configured human takes precedence over its local session fallback.
    pub fn call_ui(
        &self,
        tool: &str,
        args: &Value,
        caller_actor: Option<&str>,
    ) -> Result<Value, CallError> {
        let result = (|| {
            let binding::Snapshot {
                mut config,
                members,
            } = self.snapshot()?;
            if self.binding.is_some() {
                if let Some(actor) = members.me.as_deref().or(caller_actor) {
                    config.core.agent = Some(actor.to_owned());
                }
                if tool_space(tool).is_some_and(|space| !config.spaces.enabled(space)) {
                    return Err(shards::ShardsError::validation(
                        "operation unavailable for this vault",
                    ));
                }
            }
            if tool.starts_with("host_") {
                let src = tools::Sources {
                    config: &config,
                    path: self.config_path(),
                    members: &members,
                };
                tools::call(&src, tool, args)
            } else {
                self.server.call_with(config.clone(), tool, args).map(|o| {
                    let mut value = o.value;
                    if matches!(tool, "shards_task_list" | "shards_task_get") {
                        shards::todoist::linkstate::annotate(&config, &mut value);
                    }
                    (value, o.list)
                })
            }
        })();
        match result {
            Ok((value, list)) => Ok(json!({ "value": value, "list": list })),
            Err(e) => Err(CallError::Domain {
                message: shards::mcp::tool_error(&e),
            }),
        }
    }

    /// Agent dispatch on the daemon: never use the UI's augmented task view or host tools.
    pub fn call_agent(
        &self,
        tool: &str,
        args: &Value,
        profile: shards::mcp::ToolProfile,
        actor: Option<String>,
        client_name: Option<String>,
    ) -> Result<Value, CallError> {
        let run = || {
            let mut cfg = self.admitted_config()?;
            if tool_space(tool).is_some_and(|s| !cfg.spaces.enabled(s)) {
                return Err(shards::ShardsError::validation(
                    "operation unavailable for this vault",
                ));
            }
            cfg.core.agent = actor;
            let server = Server::for_daemon_request(cfg, profile, client_name);
            server.call(tool, args)
        };
        run()
            .map(|o| json!({"value":o.value, "list":o.list}))
            .map_err(|e| CallError::Domain {
                message: shards::mcp::tool_error(&e),
            })
    }

    /// Admit a principal another local process resolved (the private gateway). The core keeps
    /// its own authority: every member the declaration names must be declared in this vault's
    /// `[tasks].collections` or `[[members]]`, and must pass its identity rules. Returns the
    /// configuration the admitted call then runs against.
    pub fn admit_principal(&self, principal: &Principal) -> shards::Result<shards::config::Config> {
        let binding::Snapshot { config, members } = self.snapshot()?;
        let declared = |id: &str| {
            config.tasks.collections.iter().any(|c| c == id)
                || members.members.iter().any(|m| m.id == id)
        };
        if principal.members().iter().any(|m| !declared(&m.id)) {
            return Err(shards::ShardsError::validation("remote access denied"));
        }
        principal.validate_config(&config)?;
        Ok(config)
    }

    /// Agent dispatch restricted to an admitted principal: the same dispatcher and the same
    /// visibility and write rules a linked private call applies.
    pub fn call_principal(
        &self,
        config: shards::config::Config,
        tool: &str,
        args: &Value,
        principal: Principal,
    ) -> Result<Value, CallError> {
        let server =
            Server::for_daemon_request(config.clone(), shards::mcp::ToolProfile::All, None);
        let ctx = shards::ctx::CallCtx {
            cfg: Arc::new(config),
            principal: Some(principal),
        };
        server
            .call_in(&ctx, tool, args)
            .map(|o| json!({"value":o.value, "list":o.list}))
            .map_err(|e| CallError::Domain {
                message: shards::mcp::tool_error(&e),
            })
    }

    pub fn enabled_spaces(&self) -> shards::Result<Vec<Space>> {
        let cfg = self.admitted_config()?;
        Ok(Space::ALL
            .into_iter()
            .filter(|s| cfg.spaces.enabled(*s))
            .collect())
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
        let mut cfg = self.admitted_config().map_err(|e| CliFailure::of(&e))?;
        cfg.core.agent = actor.map(str::to_owned);
        if tool == shards::cli::daemon_request::CAPABILITY {
            let invocation: shards::cli::daemon_request::Invocation =
                serde_json::from_value(args.clone()).map_err(|e| {
                    CliFailure::of(&shards::ShardsError::validation(format!(
                        "invalid CLI operation: {e}"
                    )))
                })?;
            return invocation
                .execute(cfg, self.config_path())
                .map_err(|e| CliFailure::of(&e));
        }
        let (globals, command) =
            shards::cli::forward::decode(tool, args).map_err(|e| CliFailure::of(&e))?;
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

    /// The config file this host reads (`--config`, `$SHARDS_CONFIG_PATH`, then the default).
    pub fn config_path(&self) -> PathBuf {
        resolve_config_path(self.config.as_deref())
    }

    /// The resolved vault root, when the config loads.
    pub fn vault_root(&self) -> Option<PathBuf> {
        self.admitted_config().ok().map(|c| c.vault().to_path_buf())
    }

    /// Every enabled space root, deduplicated, with the space name.
    pub fn roots(&self) -> Vec<(String, PathBuf)> {
        let Ok(cfg) = self.admitted_config() else {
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
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct VaultChange {
    pub spaces: Vec<String>,
    pub paths: Vec<String>,
}

/// Same rule as shards' private `cli::watch::interesting` (watch.rs:94-115): only
/// create/modify/remove, no directories, and no dot-path component below a root.
/// Skipping dot paths is what stops `.locks/` writes (and read-triggered events) from looping.
pub use shards::cli::watch::interesting;

type Debouncer = notify_debouncer_full::Debouncer<
    notify::RecommendedWatcher,
    notify_debouncer_full::RecommendedCache,
>;
type Targets = std::collections::BTreeMap<PathBuf, notify::RecursiveMode>;

/// Dropping the last handle stops this vault's filesystem subscriptions.
pub struct Watcher {
    _state: Arc<std::sync::Mutex<Option<(Debouncer, Targets)>>>,
}

fn watch_targets(roots: &[PathBuf], config: &Path) -> Targets {
    let mut targets = Targets::new();
    if let Some(parent) = config.parent().filter(|d| d.is_dir()) {
        targets.insert(parent.to_owned(), notify::RecursiveMode::NonRecursive);
    }
    for root in roots {
        if let Some(ancestor) = root.ancestors().find(|p| p.is_dir()) {
            if ancestor == root {
                targets.insert(root.clone(), notify::RecursiveMode::Recursive);
            } else {
                // A missing root is lazy. Observe the first missing component's
                // parent and advance the watch after each directory is created.
                targets
                    .entry(ancestor.to_owned())
                    .or_insert(notify::RecursiveMode::NonRecursive);
            }
        }
    }
    targets
}

/// Watch the next set of folders. True when it differs, which makes everything suspect.
/// `lost` is called for a folder that cannot be watched.
fn rewatch(
    debouncer: &mut Debouncer,
    registered: &mut Targets,
    next: Targets,
    lost: &impl Fn(),
) -> bool {
    if next == *registered {
        return false;
    }
    registered.retain(|path, mode| {
        if next.get(path) == Some(mode) {
            return true;
        }
        let _ = debouncer.unwatch(path);
        false
    });
    for (path, mode) in next {
        if registered.contains_key(&path) {
            continue;
        }
        if debouncer.watch(&path, mode).is_ok() {
            registered.insert(path, mode);
        } else {
            lost();
        }
    }
    true
}

/// What one debouncer result says: whether everything may have changed, and the paths that did.
/// Lost events and errors name no path, so they count as a change to everything.
fn read_events(
    result: notify_debouncer_full::DebounceEventResult,
    config: &Path,
    roots: &[PathBuf],
) -> (bool, Vec<PathBuf>) {
    let Ok(events) = result else {
        return (true, Vec::new());
    };
    let mut everything = false;
    let mut paths = Vec::new();
    for ev in events {
        everything |= ev.event.need_rescan();
        for p in &ev.event.paths {
            if p == config {
                everything |= matches!(
                    ev.event.kind,
                    notify::EventKind::Create(_)
                        | notify::EventKind::Modify(_)
                        | notify::EventKind::Remove(_)
                );
            } else if roots.iter().any(|root| p.starts_with(root))
                && interesting(&ev.event.kind, p, roots)
                && !paths.contains(p)
            {
                paths.push(p.clone());
            }
        }
    }
    (everything, paths)
}

/// Emit each batch of changes. `lost` is called when a folder can no longer be watched.
pub fn watch<F>(
    host: &Host,
    debounce: Duration,
    emit: F,
    lost: impl Fn() + Send + 'static,
) -> notify::Result<Watcher>
where
    F: Fn(VaultChange) + Send + 'static,
{
    let named = host.roots();
    let roots: Vec<PathBuf> = named.iter().map(|(_, r)| r.clone()).collect();
    let config = host.config_path();
    let targets = watch_targets(&roots, &config);
    let state: Arc<std::sync::Mutex<Option<(Debouncer, Targets)>>> = Arc::default();
    let weak = Arc::downgrade(&state);
    let mut debouncer = notify_debouncer_full::new_debouncer(
        debounce,
        None,
        move |result: notify_debouncer_full::DebounceEventResult| {
            let Some(state) = weak.upgrade() else { return };
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let Some((watcher, registered)) = state.as_mut() else {
                return;
            };
            let next = watch_targets(&roots, &config);
            let moved = rewatch(watcher, registered, next, &lost);
            drop(state);
            let (everything, paths) = read_events(result, &config, &roots);
            let invalidate_all = moved || everything;
            if paths.is_empty() && !invalidate_all {
                return;
            }
            let spaces = named
                .iter()
                .filter(|(_, r)| invalidate_all || paths.iter().any(|p| p.starts_with(r)))
                .map(|(name, _)| name.clone())
                .collect();
            emit(VaultChange {
                spaces,
                paths: paths.iter().map(|p| p.display().to_string()).collect(),
            });
        },
    )?;
    for (path, mode) in &targets {
        debouncer.watch(path, *mode)?;
    }
    *state.lock().unwrap_or_else(|e| e.into_inner()) = Some((debouncer, targets));
    Ok(Watcher { _state: state })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod watch_tests {
    use super::*;
    use notify_debouncer_full::DebouncedEvent;

    #[test]
    fn lost_events_and_watcher_errors_count_as_a_change_to_everything() {
        let rescan =
            notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan);
        let lost = Ok(vec![DebouncedEvent::new(rescan, std::time::Instant::now())]);
        let failed = Err(vec![notify::Error::generic("overflow")]);
        for result in [lost, failed] {
            let (everything, paths) = read_events(result, Path::new("/c/config.toml"), &[]);
            assert!(everything);
            assert!(paths.is_empty());
        }
    }

    #[test]
    fn a_folder_that_cannot_be_watched_again_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut debouncer =
            notify_debouncer_full::new_debouncer(Duration::from_millis(50), None, |_| {}).unwrap();
        let mut registered = Targets::new();
        let lost = std::cell::Cell::new(0);
        let report = || lost.set(lost.get() + 1);
        let there = Targets::from([(dir.path().to_owned(), notify::RecursiveMode::Recursive)]);
        assert!(rewatch(&mut debouncer, &mut registered, there, &report));
        assert_eq!(lost.get(), 0);
        let gone = Targets::from([(dir.path().join("gone"), notify::RecursiveMode::Recursive)]);
        assert!(rewatch(&mut debouncer, &mut registered, gone, &report));
        assert_eq!(lost.get(), 1);
    }
}
