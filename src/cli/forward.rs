//! Route one CLI invocation to the vault's resident core, or run it linked.
//!
//! Resolution, in the order `tech-resident-core-transport.md` fixes:
//!
//! 1. `SHARDS_CORE=off` → the linked core for every verb. No state dir, no socket, no spawn.
//! 2. `SHARDS_HOST_URL` → that pinned loopback endpoint, with `SHARDS_CORE_TOKEN`, else
//!    `SHARDS_CORE_TOKEN_FILE`, else the legacy `SHARDS_HOST_TOKEN_FILE` /
//!    `~/.shards/run/host-<port>.token`. Discovery and spawn are suppressed.
//! 3. Otherwise → [`ensure_core`]: connect to the per-vault socket, spawning the core when none
//!    serves the vault. Only "no core can exist" (`shards-host` is not installed) falls back to
//!    the linked core, after one stderr notice; a core that exists but refuses, mismatches or
//!    wedges fails closed with exit 1, because reading the vault here would be a second writer.
//!
//! Only machine output moves: a verb forwards when it renders `--json` without `--quiet` and
//! every flag it was given has a spelling in its MCP tool's schema. The request names the tool
//! and its schema arguments; the core decodes them back into the same parsed command
//! ([`decode`]) and runs the linked verb under `shape=cli`, so the bytes it sends back are the
//! bytes this process would have printed. Everything else (`--help`, `--version`, `init`,
//! `mcp`, `watch`, the dashboard, human and `--quiet` output) never reaches this module's
//! network path.
//!
//! Deadlines: reads 5 s, mutating verbs 30 s, both overridden by `SHARDS_CORE_TIMEOUT_MS`. A read
//! past its deadline is `core_timeout`; a mutation past it is `outcome_unknown`, reconciled by a
//! re-read and never resent. Only a connection that failed before a byte was written is retried,
//! once.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value as Json};

use crate::cli::globals::GlobalOpts;
use crate::cli::{
    out, AssetArgs, AssetSub, BuildContextArgs, Command, GraphArgs, MemoryArgs, MemorySub,
    NoteArgs, NoteSub, OutFlags, ProjectArgs, RecentActivityArgs, ScratchArgs, ScratchSub,
    SearchArgs, SessionStartArgs, TaskArgs, TaskSub,
};
use crate::config::resolve_config_path;
use crate::core_client::{vault_digest, CoreClient, CoreClientError, Shape};
use crate::core_spawn::{ensure_core, CoreSpawnError};
use crate::ctx::Ctx;
use crate::domain::select::parse_csv;
use crate::domain::tasks::parse_order;
use crate::error::{exit_code_for_kind, Result, ShardsError};
use crate::mcp::schema::{self, Ann};

/// The env var pinning an explicit core endpoint, e.g. `http://127.0.0.1:7878`.
pub const ENV_URL: &str = "SHARDS_HOST_URL";
/// The legacy env var naming the host token file for [`ENV_URL`].
pub const ENV_TOKEN_FILE: &str = "SHARDS_HOST_TOKEN_FILE";
/// The bearer token for [`ENV_URL`], given directly.
pub const ENV_CORE_TOKEN: &str = "SHARDS_CORE_TOKEN";
/// The file holding the bearer token for [`ENV_URL`].
pub const ENV_CORE_TOKEN_FILE: &str = "SHARDS_CORE_TOKEN_FILE";
/// `off` runs every verb linked.
pub const ENV_CORE: &str = "SHARDS_CORE";
/// One deadline, in milliseconds, for every forwarded call.
pub const ENV_TIMEOUT_MS: &str = "SHARDS_CORE_TIMEOUT_MS";

/// A read waits at most this long for the core.
pub const READ_DEADLINE: Duration = Duration::from_secs(5);
/// A mutation may legitimately wait out the 15 s entity-lock budget inside the core.
pub const WRITE_DEADLINE: Duration = Duration::from_secs(30);

/// The resident core this process was told to use, if any.
pub fn url() -> Option<String> {
    std::env::var(ENV_URL)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `SHARDS_CORE=off`, the operator's linked mode.
pub fn core_off() -> bool {
    std::env::var(ENV_CORE).is_ok_and(|value| value.trim().eq_ignore_ascii_case("off"))
}

/// One forwardable invocation: the MCP tool and its schema-named arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub tool: &'static str,
    pub args: Json,
    /// The entity a mutation addresses, re-read once when its outcome is unknown.
    pub reread: Option<Reread>,
}

/// How to re-read what a mutation addressed, once, after a timeout. The tool and arguments
/// are the mutation's own address, so it works for every space instead of assuming a task id.
#[derive(Debug, Clone, PartialEq)]
pub struct Reread {
    pub tool: &'static str,
    pub args: Json,
    /// The addressee the `outcome_unknown` envelope names.
    pub target: String,
}

/// Run one parsed command: through the resident core when it is a forwardable `--json` verb,
/// else linked in this process.
pub fn run(ctx: &mut Ctx, command: Command) -> Result<i32> {
    if core_off() {
        return crate::cli::dispatch(ctx, command);
    }
    let Some(request) = plan(ctx, &command) else {
        return crate::cli::dispatch(ctx, command);
    };
    // A local `--json` is folded into the root flags only by the linked verb's coalesce; a
    // forwarded failure must still render as the JSON envelope.
    ctx.g.json = true;
    match resolve(ctx)? {
        Some(route) => forward(ctx, &route, &request),
        None => crate::cli::dispatch(ctx, command),
    }
}

/// Where a forwarded call goes, and how to reach it again for the one permitted retry.
struct Route {
    client: CoreClient,
    pid: Option<u32>,
    /// `(vault, config)` to re-run the spawn protocol with; `None` for a pinned endpoint.
    spawn: Option<(PathBuf, PathBuf)>,
}

/// Pick the endpoint, or `None` for the linked core.
fn resolve(ctx: &Ctx) -> Result<Option<Route>> {
    // A config that does not load is the linked verb's own error, printed by the linked verb.
    let Ok(cfg) = ctx.cfg() else {
        return Ok(None);
    };
    let vault = cfg.vault().to_path_buf();
    if let Some(client) = pinned(&vault)? {
        return Ok(Some(Route {
            client,
            pid: None,
            spawn: None,
        }));
    }
    let config = resolve_config_path(ctx.g.config.as_deref());
    match ensure_core(&vault, Some(&config)) {
        Ok(handle) => Ok(Some(Route {
            client: handle.client().clone(),
            pid: Some(handle.pid()),
            spawn: Some((vault, config)),
        })),
        Err(CoreSpawnError::Disabled) => Ok(None),
        Err(error @ CoreSpawnError::HostMissing { .. }) => {
            // The one fallback: no core can exist, so the linked core is the only writer.
            out::err_line(&format!(
                "shards: no resident core ({error}); running this command in-process"
            ));
            Ok(None)
        }
        Err(error) => Err(spawn_error(error)),
    }
}

/// The pinned endpoint `SHARDS_HOST_URL` names, with its token precedence, or `None` when it is
/// unset. Discovery and spawn are suppressed for a pinned endpoint.
pub fn pinned(vault: &std::path::Path) -> Result<Option<CoreClient>> {
    let Some(url) = url() else {
        return Ok(None);
    };
    let (host, port) = parse_url(&url).ok_or_else(|| {
        ShardsError::Validation(format!(
            "invalid {ENV_URL}: '{url}' (expected http://127.0.0.1:<port>)"
        ))
    })?;
    let inline = std::env::var(ENV_CORE_TOKEN)
        .ok()
        .filter(|value| !value.trim().is_empty());
    Ok(Some(CoreClient::loopback(
        &host,
        port,
        inline,
        token_path(port),
        vault_digest(vault).unwrap_or_default(),
    )))
}

/// Send the request, retrying once only when nothing was sent, and print the core's bytes.
fn forward(ctx: &Ctx, route: &Route, request: &Request) -> Result<i32> {
    let deadline = deadline(request.tool, timeout_override().as_deref());
    let actor = ctx.actor().map(str::to_string);
    let send = |client: &CoreClient| {
        client.clone().with_deadline(deadline).call_shaped(
            request.tool,
            &request.args,
            Shape::Cli,
            actor.as_deref(),
        )
    };
    let mut client = route.client.clone();
    let mut result = send(&client);
    if result.as_ref().is_err_and(CoreClientError::before_send) {
        // The core may have exited between its health answer and this connect. The request
        // never left this process, so one fresh pass of the spawn protocol is safe.
        if let Some((vault, config)) = &route.spawn {
            client = ensure_core(vault, Some(config))
                .map_err(spawn_error)?
                .client()
                .clone();
        }
        result = send(&client);
    }
    match result {
        Ok(reply) => {
            let stdout = reply.stdout.unwrap_or_else(|| out::json_line(&reply.value));
            out::emit_rendered(&stdout, &reply.stderr);
            Ok(reply.exit)
        }
        Err(CoreClientError::Timeout { deadline }) if mutating(request.tool) => Err(
            outcome_unknown(&client, request, actor.as_deref(), deadline),
        ),
        Err(CoreClientError::Timeout { deadline }) => Err(ShardsError::CoreTimeout(format!(
            "resident core at {} (pid {}) did not answer {} within {} ms; stop it with \
             `shards-host --shutdown`, then retry",
            client.endpoint().display(),
            route
                .pid
                .map_or_else(|| "unknown".to_string(), |pid| pid.to_string()),
            request.tool,
            deadline.as_millis()
        ))),
        Err(error) => Err(client_error(error)),
    }
}

/// A mutation the core did not answer in time may have landed. Re-read the entity it addressed
/// so the caller sees what the vault holds now, and never claim the write did not happen.
fn outcome_unknown(
    client: &CoreClient,
    request: &Request,
    actor: Option<&str>,
    deadline: Duration,
) -> ShardsError {
    let target = request.reread.as_ref().map(|r| r.target.as_str());
    let message = format!(
        "resident core did not answer {} within {} ms; the write may have landed{}",
        request.tool,
        deadline.as_millis(),
        target
            .map(|id| format!("; re-read {id} before retrying"))
            .unwrap_or_default()
    );
    let mut envelope = Map::new();
    envelope.insert("kind".into(), Json::String("outcome_unknown".into()));
    envelope.insert("message".into(), Json::String(message.clone()));
    envelope.insert(
        "next_action".into(),
        Json::String(
            ShardsError::OutcomeUnknown(String::new())
                .next_action()
                .to_string(),
        ),
    );
    envelope.insert("tool".into(), Json::String(request.tool.to_string()));
    if let Some(reread) = &request.reread {
        envelope.insert("target".into(), Json::String(reread.target.clone()));
        let reread = client
            .clone()
            .with_deadline(deadline_for_read(timeout_override().as_deref()))
            .call_shaped(reread.tool, &reread.args, Shape::Cli, actor);
        match reread {
            Ok(reply) => {
                envelope.insert("observed".into(), reply.value);
            }
            Err(error) => {
                envelope.insert("observed_error".into(), Json::String(error.to_string()));
            }
        }
    }
    ShardsError::Remote {
        message,
        code: 1,
        envelope: Json::Object(envelope),
    }
}

/// A core-side failure as the CLI reports it. Only a core-rendered envelope keeps its own kind
/// and code; every transport failure is an environment error, exit 1.
pub(crate) fn client_error(error: CoreClientError) -> ShardsError {
    match error {
        CoreClientError::Refused { envelope, code, .. } => {
            let kind = envelope
                .get("kind")
                .and_then(Json::as_str)
                .unwrap_or("error")
                .to_string();
            let message = envelope
                .get("message")
                .and_then(Json::as_str)
                .unwrap_or("the resident core refused the call")
                .to_string();
            ShardsError::Remote {
                message,
                code: code.unwrap_or_else(|| exit_code_for_kind(&kind)),
                envelope,
            }
        }
        CoreClientError::VersionMismatch {
            core_version,
            core_protocol,
            client_version,
            client_protocol,
        } => {
            if core_protocol == client_protocol {
                ShardsError::CoreVersionMismatch {
                    core: core_version,
                    client: client_version,
                }
            } else {
                ShardsError::ProtocolMismatch {
                    core: core_protocol,
                    client: client_protocol,
                }
            }
        }
        CoreClientError::Timeout { deadline } => ShardsError::CoreTimeout(format!(
            "resident core did not answer within {} ms; stop it with `shards-host --shutdown`, \
             then retry",
            deadline.as_millis()
        )),
        other => ShardsError::CoreUnavailable(other.to_string()),
    }
}

pub(crate) fn spawn_error(error: CoreSpawnError) -> ShardsError {
    match error {
        CoreSpawnError::Core(error) => client_error(error),
        other => ShardsError::CoreSpawn(other.to_string()),
    }
}

/// `SHARDS_CORE_TIMEOUT_MS`, when set.
pub(crate) fn timeout_override() -> Option<String> {
    std::env::var(ENV_TIMEOUT_MS).ok()
}

/// Whether `tool` may write: every tool but the read-only ones.
pub(crate) fn mutating(tool: &str) -> bool {
    schema::find(tool).is_none_or(|def| def.ann != Ann::ReadOnly)
}

/// The deadline one call gets: the override, else 5 s for a read and 30 s for a mutation.
pub(crate) fn deadline(tool: &str, override_ms: Option<&str>) -> Duration {
    if let Some(ms) = parse_override(override_ms) {
        return ms;
    }
    if mutating(tool) {
        WRITE_DEADLINE
    } else {
        READ_DEADLINE
    }
}

fn deadline_for_read(override_ms: Option<&str>) -> Duration {
    parse_override(override_ms).unwrap_or(READ_DEADLINE)
}

fn parse_override(value: Option<&str>) -> Option<Duration> {
    value
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
}

/// Parse `http://<loopback>:<port>`, rejecting anything that would leak the token off-box.
fn parse_url(url: &str) -> Option<(String, u16)> {
    let rest = url.trim().trim_end_matches('/').strip_prefix("http://")?;
    let (host, port) = rest.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host {
        "localhost" | "127.0.0.1" | "::1" => Some((host.to_string(), port)),
        _ => None,
    }
}

/// The token file for a pinned endpoint: `$SHARDS_CORE_TOKEN_FILE`, else the legacy
/// `$SHARDS_HOST_TOKEN_FILE`, else `~/.shards/run/host-<port>.token`.
fn token_path(port: u16) -> PathBuf {
    for var in [ENV_CORE_TOKEN_FILE, ENV_TOKEN_FILE] {
        if let Ok(path) = std::env::var(var) {
            if !path.trim().is_empty() {
                return PathBuf::from(path);
            }
        }
    }
    dirs::home_dir()
        .unwrap_or_default()
        .join(".shards")
        .join("run")
        .join(format!("host-{port}.token"))
}

// ---------------------------------------------------------------------------------------
// encode: the parsed command → the tool and its schema arguments
// ---------------------------------------------------------------------------------------

/// Schema-named arguments under construction.
#[derive(Default)]
struct Out(Map<String, Json>);

impl Out {
    fn text(&mut self, key: &str, value: &Option<String>) {
        if let Some(value) = value {
            self.0.insert(key.into(), Json::String(value.clone()));
        }
    }
    fn flag(&mut self, key: &str, value: bool) {
        if value {
            self.0.insert(key.into(), Json::Bool(true));
        }
    }
    fn csv(&mut self, key: &str, value: &Option<String>) {
        if let Some(value) = value {
            self.0.insert(key.into(), strings(&parse_csv(value)));
        }
    }
    fn opt_int(&mut self, key: &str, value: Option<i64>) {
        if let Some(value) = value {
            self.0.insert(key.into(), Json::from(value));
        }
    }
    fn num(&mut self, key: &str, value: Option<f64>) {
        if let Some(value) = value.and_then(serde_json::Number::from_f64) {
            self.0.insert(key.into(), Json::Number(value));
        }
    }
    fn paths(&mut self, key: &str, paths: &[PathBuf]) {
        self.0.insert(
            key.into(),
            Json::Array(
                paths
                    .iter()
                    .map(|path| Json::String(path.display().to_string()))
                    .collect(),
            ),
        );
    }
    fn json(self) -> Json {
        Json::Object(self.0)
    }
}

fn strings(items: &[String]) -> Json {
    Json::Array(items.iter().map(|s| Json::String(s.clone())).collect())
}

/// `--owner` as the verb's coalesce pass leaves it: a local value wins (blank reads as absent),
/// else the root flag.
fn merged_owner(root: &Option<String>, local: &Option<String>) -> Option<String> {
    let owner = if local.is_some() { local } else { root };
    owner.clone().filter(|owner| !owner.trim().is_empty())
}

/// The forwardable request for `command`, or `None` when it runs linked.
///
/// A verb forwards only when its effective output is `--json` without `--quiet`, and only with
/// flags its MCP tool can express. Each linked fallback below names the flag that forces it.
pub fn plan(ctx: &Ctx, command: &Command) -> Option<Request> {
    let g = &ctx.g;
    let machine = |out: &OutFlags| (g.json || out.json) && !(g.quiet || out.quiet);
    match command {
        Command::Task(TaskArgs { sub: Some(sub) }) => plan_task(ctx, sub, machine),
        Command::Note(NoteArgs { sub: Some(sub) }) => plan_note(ctx, sub, machine),
        Command::Memory(MemoryArgs { sub: Some(sub) }) => plan_memory(ctx, sub, machine),
        Command::Scratch(ScratchArgs { sub: Some(sub) }) => plan_scratch(ctx, sub, machine),
        Command::Asset(AssetArgs { sub: Some(sub) }) => plan_asset(ctx, sub, machine),
        Command::RecentActivity(args) => {
            // `--space` narrows to a space set the MCP tool does not take: linked.
            if !machine(&args.out) || args.space.is_some() {
                return None;
            }
            let mut a = Out::default();
            a.text("since", &args.since);
            a.text("owner", &merged_owner(&g.owner, &args.owner));
            a.flag("mine", g.mine || args.mine);
            a.0.insert("limit".into(), Json::from(args.limit));
            Some(request("shards_recent_activity", a, None))
        }
        // `search` is machine-first: its payload is one JSON line whatever the flags say, so
        // `--json` is the trigger but adds nothing to the bytes. `--health` answers from a
        // different tool's payload, and `--status` takes a CSV union the schema can only spell
        // as a single value: both stay linked.
        Command::Search(args) => {
            if !machine(&args.out) || args.health {
                return None;
            }
            if args
                .status
                .as_deref()
                .is_some_and(|value| value.contains(','))
            {
                return None;
            }
            let mut a = Out::default();
            a.text("query", &args.query);
            // The flag is `--type`; the schema argument is `type_filter`.
            a.text("type_filter", &args.type_filter);
            if !args.tags.is_empty() {
                // Repeatable *and* CSV on both sides, so split before sending: the schema wants
                // the list, and `["alpha,beta"]` would be one literal tag.
                a.csv("tags", &Some(args.tags.join(",")));
            }
            a.text("owner", &merged_owner(&g.owner, &args.owner));
            a.text("status", &args.status);
            a.text("kind", &args.kind);
            a.text("project", &args.project);
            a.csv("spaces", &args.space);
            a.0.insert("engine".into(), Json::String(args.engine.clone()));
            a.0.insert("limit".into(), Json::from(args.limit));
            if let Some(threshold) = args.threshold {
                a.0.insert("threshold".into(), Json::from(threshold));
            }
            a.flag("meta_only", args.meta_only);
            a.flag("full", args.full);
            Some(request("shards_search", a, None))
        }
        // No lens tool takes a space set, and each walks a fixed one: a requested `--space`
        // has no schema spelling, so that invocation stays linked rather than forwarding a
        // wider corpus than the caller asked for.
        Command::BuildContext(args) => {
            if !machine(&args.out) || args.space.is_some() {
                return None;
            }
            let mut a = Out::default();
            a.0.insert("seed_id".into(), Json::String(args.seed_id.clone()));
            a.0.insert("depth".into(), Json::from(args.depth));
            Some(request("shards_build_context", a, None))
        }
        Command::Graph(args) => {
            if !machine(&args.out) || args.space.is_some() {
                return None;
            }
            let mut a = Out::default();
            a.0.insert("seed_id".into(), Json::String(args.seed_id.clone()));
            a.0.insert("depth".into(), Json::from(args.depth));
            a.0.insert("direction".into(), Json::String(args.direction.clone()));
            Some(request("shards_graph", a, None))
        }
        Command::Project(args) => {
            if !machine(&args.out) || args.space.is_some() {
                return None;
            }
            let mut a = Out::default();
            a.0.insert("project_id".into(), Json::String(args.project_id.clone()));
            Some(request("shards_project", a, None))
        }
        Command::SessionStart(args) => {
            if !machine(&args.out) || args.space.is_some() {
                return None;
            }
            let mut a = Out::default();
            a.text("owner", &merged_owner(&g.owner, &args.owner));
            a.flag("team", args.team);
            a.flag("meta_only", args.meta_only);
            a.flag("no_memories", args.no_memories);
            a.0.insert("budget".into(), Json::from(args.budget));
            Some(request("shards_session_start", a, None))
        }
        // Every other verb has no forwarded `--json` shape yet, or is in-process by design.
        _ => None,
    }
}

/// One mutation's address, for the single re-read `outcome_unknown` permits.
impl Reread {
    fn task(id: &str) -> Self {
        Self {
            tool: "shards_task_get",
            args: serde_json::json!({ "id": id }),
            target: id.to_string(),
        }
    }
    fn note(target: &str) -> Self {
        Self {
            tool: "shards_note_get",
            args: serde_json::json!({ "id": target }),
            target: target.to_string(),
        }
    }
    fn memory(target: &str) -> Self {
        Self {
            tool: "shards_memory_get",
            args: serde_json::json!({ "target": target }),
            target: target.to_string(),
        }
    }
    fn scratch(name: &str, agent: &str) -> Self {
        Self {
            tool: "shards_scratch_get",
            args: serde_json::json!({ "name": name, "agent": agent }),
            target: name.to_string(),
        }
    }
    fn asset(asset_id: &str) -> Self {
        Self {
            tool: "shards_asset_get",
            args: serde_json::json!({ "asset_id": asset_id }),
            target: asset_id.to_string(),
        }
    }
}

fn request(tool: &'static str, args: Out, reread: Option<Reread>) -> Request {
    Request {
        tool,
        args: args.json(),
        reread,
    }
}

fn plan_task(ctx: &Ctx, sub: &TaskSub, machine: impl Fn(&OutFlags) -> bool) -> Option<Request> {
    let g = &ctx.g;
    let mut a = Out::default();
    match sub {
        TaskSub::New {
            title,
            priority,
            tags,
            owner,
            body,
            project,
            blocks,
            blocked_by,
            due,
            deadline,
            recur,
            recur_from,
            parent,
            section,
            order,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("title".into(), Json::String(title.clone()));
            a.text("priority", priority);
            a.csv("tags", tags);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.text("body", body);
            a.text("project", project);
            a.csv("blocks", blocks);
            a.csv("blocked_by", blocked_by);
            a.text("due", due);
            a.text("deadline", deadline);
            a.text("recur", recur);
            a.text("recur_from", recur_from);
            a.text("parent", parent);
            a.text("section", section);
            if let Some(order) = order {
                // An unparseable order is the linked verb's own validation error.
                if let Some(value) = parse_order(order).ok()? {
                    a.0.insert("order".into(), Json::from(value));
                }
            }
            Some(request("shards_task_new", a, None))
        }
        TaskSub::Update {
            task_id,
            priority,
            tags,
            title,
            project,
            owner,
            blocks,
            blocked_by,
            status,
            due,
            deadline,
            recur,
            recur_from,
            parent,
            section,
            order,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.text("priority", priority);
            a.text("tags", tags);
            a.text("title", title);
            a.text("project", project);
            // The reassignment `--owner`, never the root identity.
            a.text("owner", owner);
            a.csv("blocks", blocks);
            a.csv("blocked_by", blocked_by);
            a.text("status", status);
            a.text("due", due);
            a.text("deadline", deadline);
            a.text("recur", recur);
            a.text("recur_from", recur_from);
            a.text("parent", parent);
            a.text("section", section);
            if let Some(order) = order {
                let value = match parse_order(order).ok()? {
                    Some(value) => Json::from(value),
                    None => Json::String(String::new()),
                };
                a.0.insert("order".into(), value);
            }
            Some(request(
                "shards_task_update",
                a,
                Some(Reread::task(task_id)),
            ))
        }
        TaskSub::Append {
            task_id,
            text,
            section,
            timestamp,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.0.insert("text".into(), Json::String(text.clone()));
            a.text("section", section);
            a.flag("timestamp", *timestamp);
            Some(request(
                "shards_task_append",
                a,
                Some(Reread::task(task_id)),
            ))
        }
        // No MCP tool replaces a description against a sha: linked.
        TaskSub::SetBody { .. } => None,
        TaskSub::Claim {
            task_id,
            strict,
            no_strict,
            takeover,
            out,
            harness,
            session,
            label,
        } => {
            // `harness`, `session` and `label` are recordable only on the linked path: the tool
            // carries no argument for them, so the verb stays linked rather than forwarding a
            // claim that loses them.
            if !machine(out) || harness.is_some() || session.is_some() || label.is_some() {
                return None;
            }
            // The tool has no `no_strict`; the effective gate is what the linked verb computes.
            let strict = !*no_strict && (*strict || ctx.cfg().ok()?.tasks.strict);
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.text("claimer", &g.owner);
            a.flag("strict", strict);
            a.flag("takeover", *takeover);
            Some(request("shards_task_claim", a, Some(Reread::task(task_id))))
        }
        TaskSub::Release {
            task_id,
            force,
            takeover,
            note,
            out,
            // Recorded only on the linked path; no MCP argument carries them.
            harness: _,
            session: _,
        } => {
            // `--force` has no MCP analogue (the tool carries no force override), and `--note`
            // is a second write the tool does not make: both stay linked.
            if !machine(out) || *force || note.is_some() {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.text("owner", &g.owner);
            a.flag("takeover", *takeover);
            Some(request(
                "shards_task_release",
                a,
                Some(Reread::task(task_id)),
            ))
        }
        TaskSub::Finish {
            task_id,
            outcome,
            expected_due,
            r#final,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.text("outcome", outcome);
            a.text("expected_due", expected_due);
            a.flag("final", *r#final);
            Some(request(
                "shards_task_finish",
                a,
                Some(Reread::task(task_id)),
            ))
        }
        TaskSub::Cancel {
            task_id,
            reason,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.text("reason", reason);
            Some(request(
                "shards_task_cancel",
                a,
                Some(Reread::task(task_id)),
            ))
        }
        TaskSub::Get {
            task_id,
            meta_only,
            out,
            ..
        } => {
            // `--meta-only` drops the body from the JSON; the tool has no such argument.
            // `--full` changes only the human preview.
            if !machine(out) || *meta_only {
                return None;
            }
            a.0.insert("id".into(), Json::String(task_id.clone()));
            Some(request("shards_task_get", a, None))
        }
        TaskSub::List {
            status,
            owner,
            mine,
            tags,
            any_tag,
            project,
            since,
            stale,
            available,
            ready,
            blocked,
            due_before,
            due_after,
            overdue,
            has_due,
            parent,
            section,
            sort,
            limit,
            all,
            out,
        } => {
            // `--all` lifts the cap; the tool's `limit` always caps.
            if !machine(out) || *all {
                return None;
            }
            a.text("status", status);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.flag("mine", g.mine || *mine);
            a.csv("tags", tags);
            a.flag("any_tag", *any_tag);
            a.text("project", project);
            a.text("since", since);
            a.text("stale", stale);
            a.flag("available", *available);
            a.flag("ready", *ready);
            a.flag("blocked", *blocked);
            a.text("due_before", due_before);
            a.text("due_after", due_after);
            a.flag("overdue", *overdue);
            a.flag("has_due", *has_due);
            a.text("parent", parent);
            a.text("section", section);
            a.text("sort", sort);
            a.0.insert("limit".into(), Json::from(*limit));
            Some(request("shards_task_list", a, None))
        }
        // Delete moves the file to a Trash this process's environment names (`XDG_DATA_HOME`,
        // `SHARDS_TRASH`), and no MCP tool deletes: linked.
        TaskSub::Delete { .. } => None,
        TaskSub::Block { task_id, on, out } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.0.insert("on".into(), strings(&parse_csv(on)));
            Some(request("shards_task_block", a, Some(Reread::task(task_id))))
        }
        TaskSub::Unblock {
            task_id,
            on,
            all,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("task_id".into(), Json::String(task_id.clone()));
            a.csv("on", on);
            a.flag("all", *all);
            Some(request(
                "shards_task_unblock",
                a,
                Some(Reread::task(task_id)),
            ))
        }
        TaskSub::Next {
            claim,
            strict,
            mine,
            project,
            tags,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.flag("claim", *claim);
            a.flag("strict", *strict);
            a.flag("mine", g.mine || *mine);
            a.text("project", project);
            a.csv("tags", tags);
            Some(request("shards_task_next", a, None))
        }
    }
}

// ---------------------------------------------------------------------------------------
// encode: note, memory, scratch and asset
// ---------------------------------------------------------------------------------------

/// `--agent`, else the identity this process acts as. Resolving it here (rather than letting
/// the core default it) keeps a forwarded scratch verb in the same namespace as the linked one.
fn scratch_agent(ctx: &Ctx, agent: &Option<String>) -> Option<String> {
    agent
        .clone()
        .or_else(|| ctx.actor().map(str::to_string))
        .filter(|agent| !agent.trim().is_empty())
}

/// A blank local `--owner` clears the root identity in the linked path — `normalize` drops it —
/// but [`forward`] still names the root owner as the core's actor, so the core would apply a
/// different identity than the linked verb. That one combination stays linked.
fn clears_owner(local: &Option<String>) -> bool {
    local
        .as_deref()
        .is_some_and(|owner| owner.trim().is_empty())
}

/// The adopt targets as the core must see them. The linked resolver reads a relative path
/// against the notes root, then the vault root, then the cwd; the core has its own cwd, so the
/// third step cannot be reproduced remotely. Resolve that same order here and send an absolute
/// path. `None` keeps the one case the CLI cannot express on the wire (a non-UTF-8 name) linked.
fn adopt_paths(ctx: &Ctx, paths: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let cfg = ctx.cfg().ok()?;
    let notes = cfg.root(crate::spaces::Space::Notes).ok();
    let cwd = std::env::current_dir().ok();
    let mut resolved = Vec::with_capacity(paths.len());
    for path in paths {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            [notes, Some(cfg.vault())]
                .into_iter()
                .flatten()
                .map(|base| base.join(path))
                .find(|joined| joined.is_file())
                .or_else(|| {
                    cwd.as_deref()
                        .map(|cwd| cwd.join(path))
                        .filter(|joined| joined.is_file())
                })
                .unwrap_or_else(|| path.clone())
        };
        path.to_str()?;
        resolved.push(path);
    }
    Some(resolved)
}

fn plan_note(ctx: &Ctx, sub: &NoteSub, machine: impl Fn(&OutFlags) -> bool) -> Option<Request> {
    let g = &ctx.g;
    let mut a = Out::default();
    match sub {
        NoteSub::New {
            title,
            note_type,
            tags,
            owner,
            body,
            out,
            ..
        } => {
            // `--file` (and the tty editor) have no schema argument: only a literal `--body`
            // can be forwarded, because the core may not see this process's files.
            if !machine(out) || body.is_none() || clears_owner(owner) {
                return None;
            }
            a.0.insert("title".into(), Json::String(title.clone()));
            a.0.insert("note_type".into(), Json::String(note_type.clone()));
            a.csv("tags", tags);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.text("body", body);
            Some(request("shards_note_new", a, None))
        }
        NoteSub::Adopt { paths, owner, out } => {
            // The reassignment `--owner`, never the root identity.
            if !machine(out) {
                return None;
            }
            let paths = adopt_paths(ctx, paths)?;
            a.paths("paths", &paths);
            a.text("owner", owner);
            Some(request("shards_note_adopt", a, None))
        }
        NoteSub::Append {
            target,
            text,
            section,
            timestamp,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            a.0.insert("text".into(), Json::String(text.clone()));
            a.text("section", section);
            a.flag("timestamp", *timestamp);
            Some(request("shards_note_append", a, Some(Reread::note(target))))
        }
        NoteSub::Update {
            target,
            tags,
            new_type,
            title,
            owner,
            out,
        } => {
            // The tool carries neither a title rewrite nor an owner reassignment.
            if !machine(out) || title.is_some() || owner.is_some() {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            a.text("tags", tags);
            a.text("new_type", new_type);
            Some(request("shards_note_update", a, Some(Reread::note(target))))
        }
        NoteSub::Get {
            target,
            meta_only,
            related,
            foreign,
            out,
            ..
        } => {
            // `--meta-only` drops the body from the JSON, `--related` changes the payload and
            // `--foreign` falls back to a non-shards file: the tool expresses none of them.
            if !machine(out) || *meta_only || *related || *foreign {
                return None;
            }
            a.0.insert("id".into(), Json::String(target.clone()));
            Some(request("shards_note_get", a, None))
        }
        NoteSub::List {
            tags,
            any_tag,
            owner,
            mine,
            note_type,
            since,
            sort,
            limit,
            foreign,
            out,
        } => {
            // `--mine` means owned *or claimed*, which the tool's owner filter cannot express;
            // `--foreign` also lists non-shards files: both stay linked.
            if !machine(out) || g.mine || *mine || *foreign || clears_owner(owner) {
                return None;
            }
            a.csv("tags", tags);
            a.flag("any_tag", *any_tag);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.text("note_type", note_type);
            a.text("since", since);
            a.0.insert("sort".into(), Json::String(sort.clone()));
            a.0.insert("limit".into(), Json::from(*limit));
            Some(request("shards_note_list", a, None))
        }
        NoteSub::Claim { target, out } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            a.text("claimer", &g.owner);
            Some(request("shards_note_claim", a, Some(Reread::note(target))))
        }
        NoteSub::Release { target, force, out } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            a.text("owner", &g.owner);
            a.flag("force", *force);
            Some(request(
                "shards_note_release",
                a,
                Some(Reread::note(target)),
            ))
        }
        // No MCP tool deletes a note: linked.
        NoteSub::Delete { .. } => None,
    }
}

fn plan_memory(ctx: &Ctx, sub: &MemorySub, machine: impl Fn(&OutFlags) -> bool) -> Option<Request> {
    let g = &ctx.g;
    let mut a = Out::default();
    match sub {
        MemorySub::New {
            title,
            kind,
            scope,
            importance,
            source,
            project,
            expires,
            supersedes,
            tags,
            owner,
            body,
            out,
            ..
        } => {
            // `--file` (and the tty editor) have no schema argument: body must be literal.
            if !machine(out) || body.is_none() || clears_owner(owner) {
                return None;
            }
            a.0.insert("title".into(), Json::String(title.clone()));
            a.0.insert("kind".into(), Json::String(kind.clone()));
            a.0.insert("scope".into(), Json::String(scope.clone()));
            a.0.insert("importance".into(), Json::from(*importance));
            a.text("source", source);
            a.text("project", project);
            a.text("expires", expires);
            a.text("supersedes", supersedes);
            a.csv("tags", tags);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.text("body", body);
            Some(request("shards_memory_new", a, None))
        }
        MemorySub::Append {
            target,
            text,
            section,
            timestamp,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            a.0.insert("text".into(), Json::String(text.clone()));
            a.text("section", section);
            a.flag("timestamp", *timestamp);
            Some(request(
                "shards_memory_append",
                a,
                Some(Reread::memory(target)),
            ))
        }
        MemorySub::Update {
            target,
            tags,
            title,
            kind,
            scope,
            importance,
            source,
            project,
            expires,
            owner,
            out,
        } => {
            // A rename rewrites the title a slug was resolved from, so the single permitted
            // re-read could no longer address it: a slug-addressed rename stays linked. An id
            // survives the rename, so it keeps the timeout guarantee.
            if !machine(out) || (title.is_some() && !target.starts_with("m-")) {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            a.text("tags", tags);
            a.text("title", title);
            a.text("kind", kind);
            a.text("scope", scope);
            a.opt_int("importance", *importance);
            a.text("source", source);
            a.text("project", project);
            a.text("expires", expires);
            // The reassignment `--owner`, never the root identity.
            a.text("owner", owner);
            Some(request(
                "shards_memory_update",
                a,
                Some(Reread::memory(target)),
            ))
        }
        MemorySub::Get {
            target,
            meta_only,
            related,
            out,
            ..
        } => {
            // `--meta-only` and `--related` change the payload; the tool carries neither.
            if !machine(out) || *meta_only || *related {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            Some(request("shards_memory_get", a, None))
        }
        MemorySub::List {
            kind,
            scope,
            tags,
            any_tag,
            owner,
            mine,
            min_importance,
            since,
            include_expired,
            include_superseded,
            sort,
            limit,
            out,
        } => {
            if !machine(out) || clears_owner(owner) {
                return None;
            }
            a.text("kind", kind);
            a.text("scope", scope);
            a.csv("tags", tags);
            a.flag("any_tag", *any_tag);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.flag("mine", g.mine || *mine);
            a.opt_int("min_importance", *min_importance);
            a.text("since", since);
            a.flag("include_expired", *include_expired);
            a.flag("include_superseded", *include_superseded);
            a.0.insert("sort".into(), Json::String(sort.clone()));
            a.0.insert("limit".into(), Json::from(*limit));
            Some(request("shards_memory_list", a, None))
        }
        MemorySub::Recall {
            query,
            kind,
            project,
            tags,
            owner,
            mine,
            min_importance,
            limit,
            threshold,
            no_decay,
            include_expired,
            meta_only,
            full,
            out,
        } => {
            if !machine(out) || clears_owner(owner) {
                return None;
            }
            a.0.insert("query".into(), Json::String(query.clone()));
            a.text("kind", kind);
            a.text("project", project);
            a.csv("tags", tags);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.flag("mine", g.mine || *mine);
            a.opt_int("min_importance", *min_importance);
            a.0.insert("limit".into(), Json::from(*limit));
            a.num("threshold", *threshold);
            a.flag("no_decay", *no_decay);
            a.flag("include_expired", *include_expired);
            a.flag("meta_only", *meta_only);
            a.flag("full", *full);
            Some(request("shards_memory_recall", a, None))
        }
        MemorySub::Forget {
            target,
            force,
            expired,
            out,
        } => {
            // `--force` skips the delete guard and `--expired` is a bulk delete over a set the
            // tool cannot address: both stay linked. An empty target is the linked verb's error.
            if !machine(out) || *force || *expired || target.trim().is_empty() {
                return None;
            }
            a.0.insert("target".into(), Json::String(target.clone()));
            Some(request(
                "shards_memory_forget",
                a,
                Some(Reread::memory(target)),
            ))
        }
    }
}

fn plan_scratch(
    ctx: &Ctx,
    sub: &ScratchSub,
    machine: impl Fn(&OutFlags) -> bool,
) -> Option<Request> {
    let mut a = Out::default();
    match sub {
        ScratchSub::Set {
            name,
            source,
            body,
            agent,
            out,
            ..
        } => {
            // `--file` and the `-` stdin source have no schema argument: only a literal
            // `--body` forwards, and the agent must be known here to address one namespace.
            let agent = scratch_agent(ctx, agent);
            if !machine(out) || body.is_none() || source.is_some() || agent.is_none() {
                return None;
            }
            a.0.insert("name".into(), Json::String(name.clone()));
            a.text("body", body);
            a.text("agent", &agent);
            let reread = agent.as_deref().map(|agent| Reread::scratch(name, agent));
            Some(request("shards_scratch_set", a, reread))
        }
        ScratchSub::Append {
            name,
            text,
            section,
            timestamp,
            agent,
            out,
        } => {
            let agent = scratch_agent(ctx, agent)?;
            if !machine(out) {
                return None;
            }
            a.0.insert("name".into(), Json::String(name.clone()));
            a.0.insert("text".into(), Json::String(text.clone()));
            a.text("section", section);
            a.flag("timestamp", *timestamp);
            a.0.insert("agent".into(), Json::String(agent.clone()));
            Some(request(
                "shards_scratch_append",
                a,
                Some(Reread::scratch(name, &agent)),
            ))
        }
        ScratchSub::Get { name, agent, out } => {
            let agent = scratch_agent(ctx, agent)?;
            if !machine(out) {
                return None;
            }
            a.0.insert("name".into(), Json::String(name.clone()));
            a.0.insert("agent".into(), Json::String(agent));
            Some(request("shards_scratch_get", a, None))
        }
        ScratchSub::List {
            agent,
            all_agents,
            since,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            if !all_agents {
                let agent = scratch_agent(ctx, agent)?;
                a.0.insert("agent".into(), Json::String(agent));
            }
            a.flag("all_agents", *all_agents);
            a.text("since", since);
            Some(request("shards_scratch_list", a, None))
        }
        // No MCP tool clears a scratch file: linked.
        ScratchSub::Clear { .. } => None,
    }
}

fn plan_asset(ctx: &Ctx, sub: &AssetSub, machine: impl Fn(&OutFlags) -> bool) -> Option<Request> {
    let g = &ctx.g;
    let mut a = Out::default();
    match sub {
        AssetSub::Get {
            asset_id,
            meta_only,
            out,
            ..
        } => {
            // `--meta-only` drops the caption from the JSON; `--full` is human-preview only.
            if !machine(out) || *meta_only {
                return None;
            }
            a.0.insert("asset_id".into(), Json::String(asset_id.clone()));
            Some(request("shards_asset_get", a, None))
        }
        AssetSub::List {
            tags,
            any_tag,
            owner,
            mine,
            media_type,
            since,
            sort,
            limit,
            out,
        } => {
            if !machine(out) || clears_owner(owner) {
                return None;
            }
            a.csv("tags", tags);
            a.flag("any_tag", *any_tag);
            a.text("owner", &merged_owner(&g.owner, owner));
            a.flag("mine", g.mine || *mine);
            a.text("media_type", media_type);
            a.text("since", since);
            a.0.insert("sort".into(), Json::String(sort.clone()));
            a.0.insert("limit".into(), Json::from(*limit));
            Some(request("shards_asset_list", a, None))
        }
        AssetSub::Attach {
            asset_id,
            target,
            section,
            out,
        } => {
            if !machine(out) {
                return None;
            }
            a.0.insert("asset_id".into(), Json::String(asset_id.clone()));
            a.0.insert("target".into(), Json::String(target.clone()));
            a.text("section", section);
            Some(request(
                "shards_asset_attach",
                a,
                Some(Reread::asset(asset_id)),
            ))
        }
        // `add` copies a local file in, and `path`/`detach`/`remove`/`gc` have no --json shape
        // worth a core round trip: linked.
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// decode: the tool and its schema arguments → the parsed command, inside the core
// ---------------------------------------------------------------------------------------

/// Schema-named arguments being read back. Every key must be consumed: an argument this side
/// does not understand is refused rather than silently dropped.
struct In<'a> {
    tool: &'a str,
    map: Map<String, Json>,
}

impl<'a> In<'a> {
    fn new(tool: &'a str, args: &Json) -> Result<Self> {
        let map = match args {
            Json::Object(map) => map.clone(),
            Json::Null => Map::new(),
            _ => {
                return Err(ShardsError::Validation(format!(
                    "{tool}: arguments must be a JSON object"
                )))
            }
        };
        Ok(Self { tool, map })
    }

    fn wrong(&self, key: &str, what: &str) -> ShardsError {
        ShardsError::Validation(format!("{}: parameter '{key}' must be {what}", self.tool))
    }

    fn text(&mut self, key: &str) -> Result<Option<String>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::String(value)) => Ok(Some(value)),
            Some(_) => Err(self.wrong(key, "a string")),
        }
    }

    fn req(&mut self, key: &str) -> Result<String> {
        self.text(key)?.ok_or_else(|| {
            ShardsError::Validation(format!("{}: missing parameter '{key}'", self.tool))
        })
    }

    fn flag(&mut self, key: &str) -> Result<bool> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(false),
            Some(Json::Bool(value)) => Ok(value),
            Some(_) => Err(self.wrong(key, "a boolean")),
        }
    }

    /// A string list, rejoined into the comma form the CLI flag takes; `parse_csv` reads it back
    /// to the same list because every element came out of `parse_csv`. An element carrying a
    /// comma cannot round-trip through that form, so it is refused rather than silently split
    /// into two tags.
    fn csv(&mut self, key: &str) -> Result<Option<String>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Array(items)) => {
                let mut out: Vec<String> = Vec::new();
                for item in items {
                    match item {
                        Json::String(value) if value.contains(',') => {
                            return Err(self.wrong(key, "an array of strings without commas"))
                        }
                        Json::String(value) => out.push(value),
                        _ => return Err(self.wrong(key, "an array of strings")),
                    }
                }
                Ok(Some(out.join(",")))
            }
            Some(_) => Err(self.wrong(key, "an array of strings")),
        }
    }

    fn int(&mut self, key: &str, default: i64) -> Result<i64> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(default),
            Some(value) => value.as_i64().ok_or_else(|| self.wrong(key, "an integer")),
        }
    }

    /// An optional integer, absent or null reading as no value.
    fn opt_int(&mut self, key: &str) -> Result<Option<i64>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(value) => value
                .as_i64()
                .map(Some)
                .ok_or_else(|| self.wrong(key, "an integer")),
        }
    }

    /// An optional float (`--threshold`), absent or null reading as no value. JSON cannot carry
    /// `NaN` or an infinity, so the linked `--threshold` guard (`finite_score`) has nothing left
    /// to reject.
    fn num(&mut self, key: &str) -> Result<Option<f64>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(value) => value
                .as_f64()
                .map(Some)
                .ok_or_else(|| self.wrong(key, "a number")),
        }
    }

    /// A required list of strings, kept in schema order.
    fn req_list(&mut self, key: &str) -> Result<Vec<String>> {
        self.list(key)?.ok_or_else(|| {
            ShardsError::Validation(format!("{}: missing parameter '{key}'", self.tool))
        })
    }

    /// An optional list of strings.
    fn list(&mut self, key: &str) -> Result<Option<Vec<String>>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Array(items)) => {
                let mut out: Vec<String> = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Json::String(value) => out.push(value),
                        _ => return Err(self.wrong(key, "an array of strings")),
                    }
                }
                Ok(Some(out))
            }
            Some(_) => Err(self.wrong(key, "an array of strings")),
        }
    }

    /// A number, or the empty string (clear), back into the CLI's `--order` text.
    fn order(&mut self, key: &str) -> Result<Option<String>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::String(value)) if value.is_empty() => Ok(Some(value)),
            Some(Json::Number(n)) => n
                .as_f64()
                .map(|value| Some(value.to_string()))
                .ok_or_else(|| self.wrong(key, "a number")),
            Some(_) => Err(self.wrong(key, "a number or an empty string")),
        }
    }

    fn done(self) -> Result<()> {
        match self.map.keys().next() {
            Some(key) => Err(ShardsError::Validation(format!(
                "{}: unknown parameter '{key}' for the CLI shape",
                self.tool
            ))),
            None => Ok(()),
        }
    }
}

/// Rebuild the parsed command [`plan`] encoded, with the root flags it folded in. The flags are
/// machine output: `--json` on, `--quiet` off.
pub fn decode(tool: &str, args: &Json) -> Result<(GlobalOpts, Command)> {
    let mut a = In::new(tool, args)?;
    let out = OutFlags {
        json: true,
        quiet: false,
    };
    let mut g = GlobalOpts {
        json: true,
        ..GlobalOpts::default()
    };
    let task = |sub: TaskSub| Command::Task(TaskArgs { sub: Some(sub) });
    let note = |sub: NoteSub| Command::Note(NoteArgs { sub: Some(sub) });
    let memory = |sub: MemorySub| Command::Memory(MemoryArgs { sub: Some(sub) });
    let scratch = |sub: ScratchSub| Command::Scratch(ScratchArgs { sub: Some(sub) });
    let asset = |sub: AssetSub| Command::Asset(AssetArgs { sub: Some(sub) });
    let command = match tool {
        "shards_task_new" => {
            let title = a.req("title")?;
            let priority = a.text("priority")?;
            let tags = a.csv("tags")?;
            g.owner = a.text("owner")?;
            task(TaskSub::New {
                title,
                priority,
                tags,
                owner: None,
                body: a.text("body")?,
                project: a.text("project")?,
                blocks: a.csv("blocks")?,
                blocked_by: a.csv("blocked_by")?,
                due: a.text("due")?,
                deadline: a.text("deadline")?,
                recur: a.text("recur")?,
                recur_from: a.text("recur_from")?,
                parent: a.text("parent")?,
                section: a.text("section")?,
                order: a.order("order")?,
                out,
            })
        }
        "shards_task_update" => task(TaskSub::Update {
            task_id: a.req("task_id")?,
            priority: a.text("priority")?,
            tags: a.text("tags")?,
            title: a.text("title")?,
            project: a.text("project")?,
            owner: a.text("owner")?,
            blocks: a.csv("blocks")?,
            blocked_by: a.csv("blocked_by")?,
            status: a.text("status")?,
            due: a.text("due")?,
            deadline: a.text("deadline")?,
            recur: a.text("recur")?,
            recur_from: a.text("recur_from")?,
            parent: a.text("parent")?,
            section: a.text("section")?,
            order: a.order("order")?,
            out,
        }),
        "shards_task_append" => task(TaskSub::Append {
            task_id: a.req("task_id")?,
            text: a.req("text")?,
            section: a.text("section")?,
            timestamp: a.flag("timestamp")?,
            out,
        }),
        "shards_task_claim" => {
            let task_id = a.req("task_id")?;
            g.owner = a.text("claimer")?;
            let strict = a.flag("strict")?;
            task(TaskSub::Claim {
                task_id,
                strict,
                no_strict: !strict,
                takeover: a.flag("takeover")?,
                harness: None,
                session: None,
                label: None,
                out,
            })
        }
        "shards_task_release" => {
            let task_id = a.req("task_id")?;
            g.owner = a.text("owner")?;
            task(TaskSub::Release {
                task_id,
                force: false,
                takeover: a.flag("takeover")?,
                note: None,
                harness: None,
                session: None,
                out,
            })
        }
        "shards_task_finish" => task(TaskSub::Finish {
            task_id: a.req("task_id")?,
            outcome: a.text("outcome")?,
            expected_due: a.text("expected_due")?,
            r#final: a.flag("final")?,
            out,
        }),
        "shards_task_cancel" => task(TaskSub::Cancel {
            task_id: a.req("task_id")?,
            reason: a.text("reason")?,
            out,
        }),
        "shards_task_get" => task(TaskSub::Get {
            task_id: a.req("id")?,
            full: false,
            meta_only: false,
            out,
        }),
        "shards_task_list" => {
            let status = a.text("status")?;
            g.owner = a.text("owner")?;
            g.mine = a.flag("mine")?;
            task(TaskSub::List {
                status,
                owner: None,
                mine: false,
                tags: a.csv("tags")?,
                any_tag: a.flag("any_tag")?,
                project: a.text("project")?,
                since: a.text("since")?,
                stale: a.text("stale")?,
                available: a.flag("available")?,
                ready: a.flag("ready")?,
                blocked: a.flag("blocked")?,
                due_before: a.text("due_before")?,
                due_after: a.text("due_after")?,
                overdue: a.flag("overdue")?,
                has_due: a.flag("has_due")?,
                parent: a.text("parent")?,
                section: a.text("section")?,
                sort: a.text("sort")?,
                limit: a.int("limit", 20)?,
                all: false,
                out,
            })
        }
        "shards_task_block" => task(TaskSub::Block {
            task_id: a.req("task_id")?,
            on: a.csv("on")?.ok_or_else(|| {
                ShardsError::Validation(format!("{tool}: missing parameter 'on'"))
            })?,
            out,
        }),
        "shards_task_unblock" => task(TaskSub::Unblock {
            task_id: a.req("task_id")?,
            on: a.csv("on")?,
            all: a.flag("all")?,
            out,
        }),
        "shards_task_next" => {
            let claim = a.flag("claim")?;
            let strict = a.flag("strict")?;
            g.mine = a.flag("mine")?;
            task(TaskSub::Next {
                claim,
                strict,
                mine: false,
                project: a.text("project")?,
                tags: a.csv("tags")?,
                out,
            })
        }
        "shards_note_new" => {
            let title = a.req("title")?;
            let note_type = a.text("note_type")?.unwrap_or_else(|| "note".to_string());
            let tags = a.csv("tags")?;
            g.owner = a.text("owner")?;
            note(NoteSub::New {
                title,
                note_type,
                tags,
                owner: None,
                body: a.text("body")?,
                file: None,
                out,
            })
        }
        "shards_note_adopt" => {
            let paths = a
                .req_list("paths")?
                .into_iter()
                .map(PathBuf::from)
                .collect();
            note(NoteSub::Adopt {
                paths,
                owner: a.text("owner")?,
                out,
            })
        }
        "shards_note_append" => note(NoteSub::Append {
            target: a.req("target")?,
            text: a.req("text")?,
            section: a.text("section")?,
            timestamp: a.flag("timestamp")?,
            out,
        }),
        "shards_note_update" => note(NoteSub::Update {
            target: a.req("target")?,
            tags: a.text("tags")?,
            new_type: a.text("new_type")?,
            title: None,
            owner: None,
            out,
        }),
        "shards_note_get" => note(NoteSub::Get {
            target: a.req("id")?,
            full: false,
            meta_only: false,
            related: false,
            foreign: false,
            out,
        }),
        "shards_note_list" => {
            let tags = a.csv("tags")?;
            let any_tag = a.flag("any_tag")?;
            g.owner = a.text("owner")?;
            note(NoteSub::List {
                tags,
                any_tag,
                owner: None,
                mine: false,
                note_type: a.text("note_type")?,
                since: a.text("since")?,
                sort: a.text("sort")?.unwrap_or_else(|| "updated".to_string()),
                limit: a.int("limit", 20)?,
                foreign: false,
                out,
            })
        }
        "shards_note_claim" => {
            let target = a.req("target")?;
            g.owner = a.text("claimer")?;
            note(NoteSub::Claim { target, out })
        }
        "shards_note_release" => {
            let target = a.req("target")?;
            g.owner = a.text("owner")?;
            note(NoteSub::Release {
                target,
                force: a.flag("force")?,
                out,
            })
        }
        "shards_memory_new" => {
            let title = a.req("title")?;
            let kind = a.text("kind")?.unwrap_or_else(|| "fact".to_string());
            let scope = a.text("scope")?.unwrap_or_else(|| "shared".to_string());
            let importance = a.opt_int("importance")?.unwrap_or(3);
            let source = a.text("source")?;
            let project = a.text("project")?;
            let expires = a.text("expires")?;
            let supersedes = a.text("supersedes")?;
            let tags = a.csv("tags")?;
            g.owner = a.text("owner")?;
            memory(MemorySub::New {
                title,
                kind,
                scope,
                importance,
                source,
                project,
                expires,
                supersedes,
                tags,
                owner: None,
                body: a.text("body")?,
                file: None,
                out,
            })
        }
        "shards_memory_append" => memory(MemorySub::Append {
            target: a.req("target")?,
            text: a.req("text")?,
            section: a.text("section")?,
            timestamp: a.flag("timestamp")?,
            out,
        }),
        "shards_memory_update" => memory(MemorySub::Update {
            target: a.req("target")?,
            tags: a.text("tags")?,
            title: a.text("title")?,
            kind: a.text("kind")?,
            scope: a.text("scope")?,
            importance: a.opt_int("importance")?,
            source: a.text("source")?,
            project: a.text("project")?,
            expires: a.text("expires")?,
            owner: a.text("owner")?,
            out,
        }),
        "shards_memory_get" => memory(MemorySub::Get {
            target: a.req("target")?,
            full: false,
            meta_only: false,
            related: false,
            out,
        }),
        "shards_memory_list" => {
            let kind = a.text("kind")?;
            let scope = a.text("scope")?;
            let tags = a.csv("tags")?;
            let any_tag = a.flag("any_tag")?;
            g.owner = a.text("owner")?;
            g.mine = a.flag("mine")?;
            memory(MemorySub::List {
                kind,
                scope,
                tags,
                any_tag,
                owner: None,
                mine: false,
                min_importance: a.opt_int("min_importance")?,
                since: a.text("since")?,
                include_expired: a.flag("include_expired")?,
                include_superseded: a.flag("include_superseded")?,
                sort: a.text("sort")?.unwrap_or_else(|| "updated".to_string()),
                limit: a.int("limit", 20)?,
                out,
            })
        }
        "shards_memory_recall" => {
            let query = a.req("query")?;
            let kind = a.text("kind")?;
            let project = a.text("project")?;
            let tags = a.csv("tags")?;
            g.owner = a.text("owner")?;
            g.mine = a.flag("mine")?;
            memory(MemorySub::Recall {
                query,
                kind,
                project,
                tags,
                owner: None,
                mine: false,
                min_importance: a.opt_int("min_importance")?,
                limit: a.int("limit", 10)?,
                threshold: a.num("threshold")?,
                no_decay: a.flag("no_decay")?,
                include_expired: a.flag("include_expired")?,
                meta_only: a.flag("meta_only")?,
                full: a.flag("full")?,
                out,
            })
        }
        "shards_memory_forget" => memory(MemorySub::Forget {
            target: a.req("target")?,
            force: false,
            expired: false,
            out,
        }),
        "shards_scratch_set" => scratch(ScratchSub::Set {
            name: a.req("name")?,
            source: None,
            body: Some(a.req("body")?),
            file: None,
            agent: a.text("agent")?,
            out,
        }),
        "shards_scratch_append" => scratch(ScratchSub::Append {
            name: a.req("name")?,
            text: a.req("text")?,
            section: a.text("section")?,
            timestamp: a.flag("timestamp")?,
            agent: a.text("agent")?,
            out,
        }),
        "shards_scratch_get" => scratch(ScratchSub::Get {
            name: a.req("name")?,
            agent: a.text("agent")?,
            out,
        }),
        "shards_scratch_list" => scratch(ScratchSub::List {
            agent: a.text("agent")?,
            all_agents: a.flag("all_agents")?,
            since: a.text("since")?,
            out,
        }),
        "shards_asset_get" => asset(AssetSub::Get {
            asset_id: a.req("asset_id")?,
            meta_only: false,
            full: false,
            out,
        }),
        "shards_asset_list" => {
            let tags = a.csv("tags")?;
            let any_tag = a.flag("any_tag")?;
            g.owner = a.text("owner")?;
            g.mine = a.flag("mine")?;
            asset(AssetSub::List {
                tags,
                any_tag,
                owner: None,
                mine: false,
                media_type: a.text("media_type")?,
                since: a.text("since")?,
                sort: a.text("sort")?.unwrap_or_else(|| "updated".to_string()),
                limit: a.int("limit", 20)?,
                out,
            })
        }
        "shards_asset_attach" => asset(AssetSub::Attach {
            asset_id: a.req("asset_id")?,
            target: a.req("target")?,
            section: a.text("section")?,
            out,
        }),
        "shards_recent_activity" => {
            let since = a.text("since")?;
            g.owner = a.text("owner")?;
            g.mine = a.flag("mine")?;
            Command::RecentActivity(RecentActivityArgs {
                since,
                owner: None,
                mine: false,
                limit: a.int("limit", 20)?,
                space: None,
                out,
            })
        }
        "shards_search" => {
            let tags = match a.csv("tags")? {
                Some(csv) => vec![csv],
                None => Vec::new(),
            };
            g.owner = a.text("owner")?;
            Command::Search(SearchArgs {
                query: a.text("query")?,
                type_filter: a.text("type_filter")?,
                tags,
                owner: None,
                status: a.text("status")?,
                kind: a.text("kind")?,
                project: a.text("project")?,
                space: a.csv("spaces")?,
                // The CLI default, which is also the schema's documented default for the
                // omitted argument.
                engine: a.text("engine")?.unwrap_or_else(|| "auto".to_string()),
                limit: a.int("limit", 10)?,
                threshold: a.num("threshold")?,
                meta_only: a.flag("meta_only")?,
                full: a.flag("full")?,
                health: false,
                out,
            })
        }
        "shards_build_context" => Command::BuildContext(BuildContextArgs {
            seed_id: a.req("seed_id")?,
            depth: a.int("depth", 1)?,
            space: None,
            out,
        }),
        "shards_graph" => Command::Graph(GraphArgs {
            seed_id: a.req("seed_id")?,
            depth: a.int("depth", 1)?,
            direction: a.text("direction")?.unwrap_or_else(|| "out".to_string()),
            space: None,
            out,
        }),
        "shards_project" => Command::Project(ProjectArgs {
            project_id: a.req("project_id")?,
            space: None,
            out,
        }),
        "shards_session_start" => {
            // `--owner` swaps the effective identity, exactly as `session_start` folds a local
            // value over the root flag.
            g.owner = a.text("owner")?;
            Command::SessionStart(SessionStartArgs {
                owner: None,
                team: a.flag("team")?,
                meta_only: a.flag("meta_only")?,
                no_memories: a.flag("no_memories")?,
                budget: a.int("budget", 0)?,
                space: None,
                out,
            })
        }
        other => {
            return Err(ShardsError::Validation(format!(
                "{other} has no CLI shape; call it without shape=cli"
            )))
        }
    };
    a.done()?;
    Ok((g, command))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use crate::config::test_support::config_for;
    use clap::Parser;

    /// Parse `argv` as `main` does, with a config for `dir`.
    fn parsed(dir: &std::path::Path, argv: &[&str]) -> (Ctx, Command) {
        let cli =
            Cli::try_parse_from(std::iter::once("shards").chain(argv.iter().copied())).unwrap();
        let g = GlobalOpts {
            json: cli.json,
            quiet: cli.quiet,
            owner: cli.owner,
            mine: cli.mine,
            config: cli.config,
            vault: cli.vault,
        };
        (
            Ctx::with_config(g, config_for(dir), false),
            cli.command.unwrap(),
        )
    }

    fn planned(argv: &[&str]) -> Option<Request> {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, command) = parsed(dir.path(), argv);
        plan(&ctx, &command)
    }

    /// Encode, decode inside the "core", and encode again: the request is a fixpoint, so no
    /// flag was lost on the way.
    fn round_trip(argv: &[&str]) -> Request {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, command) = parsed(dir.path(), argv);
        let request = plan(&ctx, &command).unwrap_or_else(|| panic!("{argv:?} forwards"));
        let (g, decoded) = decode(request.tool, &request.args).unwrap();
        let again = Ctx::with_config(g, config_for(dir.path()), false);
        let second = plan(&again, &decoded).unwrap_or_else(|| panic!("{argv:?} re-forwards"));
        assert_eq!(second, request, "{argv:?}");
        request
    }

    #[test]
    fn every_forwarded_verb_survives_the_core_round_trip() {
        for argv in [
            vec!["task", "list", "--json"],
            vec![
                "task",
                "list",
                "--json",
                "--status",
                "open",
                "--tags",
                "a, b",
                "--any-tag",
                "--project",
                "p",
                "--ready",
                "--sort",
                "due",
                "--limit",
                "7",
                "--owner",
                "bob",
            ],
            vec!["--mine", "task", "list", "--json", "--overdue", "--has-due"],
            vec![
                "task",
                "new",
                "T",
                "--json",
                "--priority",
                "high",
                "--tags",
                "x,y",
                "--owner",
                "bob",
                "--blocks",
                "t-1",
                "--due",
                "2026-01-02",
                "--order",
                "3.5",
            ],
            vec!["--owner", "carol", "task", "new", "T", "--json"],
            vec![
                "task",
                "update",
                "t-1",
                "--json",
                "--priority",
                "low",
                "--tags",
                "+a,-b",
                "--owner",
                "bob",
                "--order",
                "",
            ],
            vec!["task", "append", "t-1", "text", "--json", "--timestamp"],
            vec!["task", "claim", "t-1", "--json", "--strict", "--takeover"],
            vec!["task", "claim", "t-1", "--json", "--no-strict"],
            vec!["--owner", "bob", "task", "release", "t-1", "--json"],
            vec![
                "task",
                "finish",
                "t-1",
                "--json",
                "--outcome",
                "done",
                "--final",
            ],
            vec!["task", "cancel", "t-1", "--json", "--reason", "dup"],
            vec!["task", "get", "t-1", "--json"],
            vec!["task", "block", "t-1", "--on", "t-2,t-3", "--json"],
            vec!["task", "unblock", "t-1", "--all", "--json"],
            vec![
                "task",
                "next",
                "--json",
                "--claim",
                "--strict",
                "--project",
                "p",
            ],
            vec![
                "recent-activity",
                "--json",
                "--since",
                "2d",
                "--mine",
                "--limit",
                "3",
            ],
            vec![
                "search",
                "q",
                "--json",
                "--type",
                "note",
                "--tags",
                "a, b",
                "--status",
                "open",
                "--kind",
                "fact",
                "--project",
                "p",
                "--space",
                "notes,tasks",
                "--engine",
                "builtin",
                "--limit",
                "5",
                "--threshold",
                "0.35",
                "--meta-only",
            ],
            vec!["search", "--json"],
            vec!["search", "--json", "--full", "--limit", "-1"],
            vec!["--owner", "bob", "search", "q", "--json"],
            vec!["build-context", "n-1", "--json", "--depth", "2"],
            vec![
                "graph",
                "n-1",
                "--json",
                "--depth",
                "0",
                "--direction",
                "both",
            ],
            vec!["project", "n-1", "--json"],
            vec![
                "session-start",
                "--json",
                "--owner",
                "bob",
                "--team",
                "--meta-only",
                "--no-memories",
                "--budget",
                "400",
            ],
            vec!["--json", "task", "list"],
        ] {
            round_trip(&argv);
        }
    }

    #[test]
    fn the_request_uses_the_schema_argument_names() {
        let request = round_trip(&["task", "list", "--json", "--tags", "a,b", "--owner", "bob"]);
        assert_eq!(request.tool, "shards_task_list");
        assert_eq!(
            request.args,
            serde_json::json!({"owner": "bob", "tags": ["a", "b"], "limit": 20})
        );
        let request = round_trip(&["task", "get", "t-9", "--json"]);
        assert_eq!(request.args, serde_json::json!({"id": "t-9"}));
        assert_eq!(request.reread, None);
        let request = round_trip(&["task", "append", "t-9", "x", "--json"]);
        let reread = request.reread.as_ref().expect("a mutation can be re-read");
        assert_eq!(reread.tool, "shards_task_get");
        assert_eq!(reread.target, "t-9");
        let request = round_trip(&["recent-activity", "--json", "--since", "7d", "--mine"]);
        assert_eq!(
            request.args,
            serde_json::json!({"since": "7d", "mine": true, "limit": 20})
        );
        // Every key the plan writes is a property of the tool's schema.
        for argv in [
            vec![
                "task",
                "list",
                "--json",
                "--stale",
                "3d",
                "--due-before",
                "2026-01-01",
            ],
            vec!["task", "next", "--json", "--claim", "--tags", "a"],
            vec![
                "task",
                "update",
                "t-1",
                "--json",
                "--status",
                "open",
                "--recur",
                "every day",
            ],
        ] {
            let request = round_trip(&argv);
            let def = schema::find(request.tool).unwrap();
            for key in request.args.as_object().unwrap().keys() {
                assert!(
                    def.params.iter().any(|param| param.name == key),
                    "{key} is a parameter of {}",
                    request.tool
                );
            }
        }
    }

    #[test]
    fn search_uses_the_schema_argument_names() {
        let request = round_trip(&[
            "search",
            "--json",
            "--type",
            "note",
            "--tags",
            "a,b",
            "--status",
            "open",
            "--kind",
            "fact",
            "--project",
            "p",
            "--space",
            "notes,tasks",
            "--engine",
            "builtin",
            "--limit",
            "5",
            "--threshold",
            "0.35",
            "--meta-only",
        ]);
        assert_eq!(request.tool, "shards_search");
        assert_eq!(
            request.args,
            serde_json::json!({
                "type_filter": "note",
                "tags": ["a", "b"],
                "status": "open",
                "kind": "fact",
                "project": "p",
                "spaces": ["notes", "tasks"],
                "engine": "builtin",
                "limit": 5,
                "threshold": 0.35,
                "meta_only": true,
            })
        );
        assert_eq!(request.reread, None, "search is a read");
        // Every key the plan writes is a property of the tool's schema.
        for argv in [
            vec!["search", "q", "--json", "--full"],
            vec!["search", "--json"],
        ] {
            let request = round_trip(&argv);
            let def = schema::find(request.tool).unwrap();
            for key in request.args.as_object().unwrap().keys() {
                assert!(
                    def.params.iter().any(|param| param.name == key),
                    "{key} is a parameter of {}",
                    request.tool
                );
            }
        }
    }

    #[test]
    fn the_space_verbs_forward_and_name_only_schema_arguments() {
        for argv in [
            vec!["note", "get", "n-1", "--json"],
            vec![
                "note",
                "list",
                "--json",
                "--tags",
                "a,b",
                "--any-tag",
                "--type",
                "log",
                "--since",
                "7d",
                "--sort",
                "title",
                "--limit",
                "5",
                "--owner",
                "bob",
            ],
            vec![
                "note", "new", "T", "--json", "--type", "log", "--tags", "a", "--body", "b",
            ],
            vec![
                "note",
                "append",
                "n-1",
                "x",
                "--json",
                "--section",
                "s",
                "--timestamp",
            ],
            vec![
                "note", "update", "n-1", "--json", "--tags", "+a", "--type", "decision",
            ],
            vec![
                "note",
                "adopt",
                "notes/a.md",
                "notes/b.md",
                "--json",
                "--owner",
                "bob",
            ],
            vec!["note", "claim", "n-1", "--json"],
            vec!["note", "release", "n-1", "--json", "--force"],
            vec!["memory", "get", "m-1", "--json"],
            vec![
                "memory",
                "list",
                "--json",
                "--kind",
                "fact",
                "--scope",
                "shared",
                "--min-importance",
                "2",
                "--include-expired",
                "--include-superseded",
                "--sort",
                "importance",
                "--limit",
                "4",
                "--mine",
            ],
            vec![
                "memory",
                "recall",
                "q",
                "--json",
                "--threshold",
                "0.25",
                "--no-decay",
                "--meta-only",
                "--full",
                "--project",
                "n-1",
                "--limit",
                "3",
            ],
            vec![
                "memory",
                "new",
                "M",
                "--json",
                "--kind",
                "insight",
                "--scope",
                "private",
                "--importance",
                "4",
                "--source",
                "s",
                "--project",
                "n-1",
                "--expires",
                "7d",
                "--supersedes",
                "m-0",
                "--body",
                "b",
            ],
            vec!["memory", "append", "m-1", "x", "--json"],
            vec![
                "memory",
                "update",
                "m-1",
                "--json",
                "--title",
                "T",
                "--kind",
                "fact",
                "--importance",
                "5",
                "--expires",
                "none",
                "--owner",
                "bob",
            ],
            vec!["memory", "forget", "m-1", "--json"],
            vec![
                "scratch", "set", "pad", "--json", "--body", "b", "--agent", "bob",
            ],
            vec![
                "scratch",
                "append",
                "pad",
                "x",
                "--json",
                "--timestamp",
                "--agent",
                "bob",
            ],
            vec!["scratch", "get", "pad", "--json", "--agent", "bob"],
            vec!["scratch", "list", "--json", "--all-agents", "--since", "7d"],
            vec!["scratch", "list", "--json"],
            vec!["asset", "get", "a-1", "--json"],
            vec![
                "asset",
                "list",
                "--json",
                "--media-type",
                "image/png",
                "--mine",
                "--any-tag",
                "--tags",
                "x",
                "--sort",
                "bytes",
                "--limit",
                "2",
            ],
            vec!["asset", "attach", "a-1", "n-1", "--json", "--section", "s"],
        ] {
            let request = round_trip(&argv);
            let def = schema::find(request.tool).unwrap();
            for key in request.args.as_object().unwrap().keys() {
                assert!(
                    def.params.iter().any(|param| param.name == key),
                    "{}: '{key}' is not a schema parameter",
                    request.tool
                );
            }
        }
    }

    #[test]
    fn lenses_use_the_schema_argument_names() {
        // Every key the plan writes is a property of the tool's schema.
        for argv in [
            vec!["build-context", "n-1", "--json", "--depth", "2"],
            vec!["graph", "n-1", "--json", "--direction", "in"],
            vec!["project", "n-1", "--json"],
            vec!["session-start", "--json", "--team", "--budget", "9"],
        ] {
            let request = round_trip(&argv);
            let def = schema::find(request.tool).unwrap();
            for key in request.args.as_object().unwrap().keys() {
                assert!(
                    def.params.iter().any(|param| param.name == key),
                    "{key} is a parameter of {}",
                    request.tool
                );
            }
        }
        // All four lenses read: none of them addresses a mutation to re-read.
        for argv in [
            vec!["build-context", "n-1", "--json"],
            vec!["graph", "n-1", "--json"],
            vec!["project", "n-1", "--json"],
            vec!["session-start", "--json"],
        ] {
            assert_eq!(round_trip(&argv).reread, None, "{argv:?}");
        }
    }

    #[test]
    fn a_mutation_names_the_re_read_for_its_own_space() {
        let cases = [
            (
                vec!["note", "append", "n-1", "x", "--json"],
                "shards_note_get",
                serde_json::json!({"id": "n-1"}),
            ),
            (
                vec!["memory", "forget", "m-1", "--json"],
                "shards_memory_get",
                serde_json::json!({"target": "m-1"}),
            ),
            (
                vec!["scratch", "append", "pad", "x", "--json", "--agent", "bob"],
                "shards_scratch_get",
                serde_json::json!({"name": "pad", "agent": "bob"}),
            ),
            (
                vec![
                    "scratch", "set", "pad", "--json", "--body", "b", "--agent", "bob",
                ],
                "shards_scratch_get",
                serde_json::json!({"name": "pad", "agent": "bob"}),
            ),
            (
                vec!["asset", "attach", "a-1", "n-1", "--json"],
                "shards_asset_get",
                serde_json::json!({"asset_id": "a-1"}),
            ),
        ];
        for (argv, tool, args) in cases {
            let reread = round_trip(&argv)
                .reread
                .unwrap_or_else(|| panic!("{argv:?} can be re-read"));
            assert_eq!(reread.tool, tool, "{argv:?}");
            assert_eq!(reread.args, args, "{argv:?}");
        }
        // Creation has no id to re-read yet; the envelope names no target.
        assert!(round_trip(&["note", "new", "T", "--json", "--body", "b"])
            .reread
            .is_none());
    }

    #[test]
    fn human_quiet_and_flags_without_an_mcp_spelling_stay_linked() {
        for argv in [
            vec!["task", "list"],
            vec!["task", "list", "--json", "--quiet"],
            vec!["--quiet", "task", "get", "t-1", "--json"],
            vec!["task", "list", "--json", "--all"],
            vec!["task", "get", "t-1", "--json", "--meta-only"],
            vec!["task", "release", "t-1", "--json", "--force"],
            vec!["task", "release", "t-1", "--json", "--note", "why"],
            vec!["task", "delete", "t-1", "--json"],
            vec![
                "task",
                "set-body",
                "t-1",
                "x",
                "--json",
                "--expect-sha256",
                "abc",
            ],
            vec!["recent-activity", "--json", "--space", "notes"],
            // `search` is machine-first, but `--json` is still the trigger: human output, the
            // quiet path, `--health` (a different tool) and a CSV `--status` union (no
            // single-value schema spelling) all stay in-process.
            vec!["search", "q"],
            vec!["--quiet", "search", "q", "--json"],
            vec!["search", "--health", "--json"],
            vec!["search", "--json", "--status", "open,done"],
            // No lens tool takes a space set.
            vec!["build-context", "n-1", "--json", "--space", "notes"],
            vec!["graph", "n-1", "--json", "--space", "notes"],
            vec!["project", "n-1", "--json", "--space", "notes"],
            vec!["session-start", "--json", "--space", "notes"],
            vec!["session-start"],
            vec!["graph", "n-1", "--quiet"],
            vec!["note", "get", "n-1", "--json", "--meta-only"],
            vec!["note", "get", "n-1", "--json", "--related"],
            vec!["note", "get", "loose", "--json", "--foreign"],
            vec!["note", "list", "--json", "--mine"],
            vec!["--mine", "note", "list", "--json"],
            vec!["note", "list", "--json", "--foreign"],
            vec!["--owner", "bob", "note", "list", "--json", "--owner", ""],
            vec!["memory", "update", "old-title", "--json", "--title", "New"],
            vec!["note", "new", "T", "--json"],
            vec!["note", "update", "n-1", "--json", "--title", "New"],
            vec!["note", "delete", "n-1", "--json"],
            vec!["memory", "get", "m-1", "--json", "--meta-only"],
            vec!["memory", "forget", "m-1", "--json", "--force"],
            vec!["memory", "forget", "--json", "--expired"],
            vec!["memory", "new", "M", "--json"],
            vec!["scratch", "set", "pad", "--json", "-"],
            vec!["scratch", "clear", "pad", "--json"],
            vec!["asset", "get", "a-1", "--json", "--meta-only"],
            vec!["init"],
        ] {
            assert_eq!(planned(&argv), None, "{argv:?} must run linked");
        }
    }

    #[test]
    fn decode_refuses_arguments_it_would_otherwise_drop() {
        let err = decode(
            "shards_task_get",
            &serde_json::json!({"id": "t-1", "extra": 1}),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("unknown parameter 'extra'"),
            "{err}"
        );
        let err = decode("shards_task_list", &serde_json::json!({"limit": "ten"})).unwrap_err();
        assert!(
            err.to_string().contains("'limit' must be an integer"),
            "{err}"
        );
        let err = decode("shards_task_get", &serde_json::json!({})).unwrap_err();
        assert!(err.to_string().contains("missing parameter 'id'"), "{err}");
        let err = decode(
            "shards_note_list",
            &serde_json::json!({"tags": ["red,blue"]}),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("without commas"),
            "a comma cannot round-trip a CLI tag list: {err}"
        );
        let err = decode("shards_memory_supersede", &serde_json::json!({})).unwrap_err();
        assert!(err.to_string().contains("no CLI shape"), "{err}");
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn reads_get_five_seconds_and_mutations_thirty_unless_overridden() {
        assert_eq!(deadline("shards_task_list", None), READ_DEADLINE);
        assert_eq!(deadline("shards_task_get", None), Duration::from_secs(5));
        assert_eq!(deadline("shards_task_append", None), WRITE_DEADLINE);
        assert_eq!(deadline("shards_task_claim", None), Duration::from_secs(30));
        assert_eq!(
            deadline("shards_task_claim", Some("250")),
            Duration::from_millis(250)
        );
        assert_eq!(
            deadline("shards_task_get", Some(" 900 ")),
            Duration::from_millis(900)
        );
        // A malformed or zero override is ignored, never a zero deadline.
        assert_eq!(deadline("shards_task_get", Some("soon")), READ_DEADLINE);
        assert_eq!(deadline("shards_task_new", Some("0")), WRITE_DEADLINE);
        assert!(mutating("shards_task_next"), "task next may claim");
        assert!(!mutating("shards_recent_activity"));
    }

    #[test]
    fn a_pinned_endpoint_must_be_loopback_http() {
        assert_eq!(
            parse_url("http://127.0.0.1:7878"),
            Some(("127.0.0.1".to_string(), 7878))
        );
        assert_eq!(
            parse_url(" http://localhost:9/ "),
            Some(("localhost".to_string(), 9))
        );
        assert_eq!(
            parse_url("http://[::1]:8080"),
            Some(("::1".to_string(), 8080))
        );
        for bad in [
            "https://127.0.0.1:7878",
            "http://10.0.0.1:7878",
            "http://example.com:80",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "127.0.0.1:7878",
        ] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_core_envelope_keeps_its_kind_and_exit_status() {
        let cases = [
            ("not_found", None, 3),
            ("claim_conflict", None, 4),
            ("lock_conflict", None, 4),
            ("blocked", None, 5),
            ("core_busy", None, 1),
            ("payload_too_large", Some(2), 2),
            ("validation", Some(2), 2),
        ];
        for (kind, code, exit) in cases {
            let envelope = serde_json::json!({"kind": kind, "message": "m", "next_action": "n"});
            let err = client_error(CoreClientError::Refused {
                status: 422,
                envelope: envelope.clone(),
                code,
            });
            assert_eq!(err.code(), exit, "{kind}");
            assert_eq!(err.kind(), kind);
            assert_eq!(out::error_envelope(&err), envelope, "verbatim envelope");
        }
        let timeout = client_error(CoreClientError::Timeout {
            deadline: Duration::from_millis(10),
        });
        assert_eq!((timeout.kind(), timeout.code()), ("core_timeout", 1));
        let mismatch = client_error(CoreClientError::VersionMismatch {
            core_version: "1.0.0".into(),
            core_protocol: 1,
            client_version: "0.3.0".into(),
            client_protocol: 1,
        });
        assert_eq!(mismatch.code(), 1);
        let gone = client_error(CoreClientError::Protocol("x".into()));
        assert_eq!((gone.kind(), gone.code()), ("core_unavailable", 1));
        let protocol = client_error(CoreClientError::VersionMismatch {
            core_version: "0.3.0".into(),
            core_protocol: 2,
            client_version: "0.3.0".into(),
            client_protocol: 1,
        });
        assert_eq!((protocol.kind(), protocol.code()), ("protocol_mismatch", 1));
        let version = client_error(CoreClientError::VersionMismatch {
            core_version: "1.0.0".into(),
            core_protocol: 1,
            client_version: "0.3.0".into(),
            client_protocol: 1,
        });
        assert_eq!(version.kind(), "core_version_mismatch");
    }

    #[test]
    fn a_spawn_failure_is_core_spawn_unless_the_core_itself_answered() {
        let missing = spawn_error(CoreSpawnError::HostMissing {
            path: PathBuf::from("/nowhere/shards-host"),
        });
        assert_eq!((missing.kind(), missing.code()), ("core_spawn", 1));
        assert!(
            missing.to_string().contains("/nowhere/shards-host"),
            "{missing}"
        );
        let wedged = spawn_error(CoreSpawnError::Timeout {
            vault: PathBuf::from("/v"),
            budget: Duration::from_secs(1),
            log: PathBuf::from("/v.log"),
            pid: Some(7),
        });
        assert_eq!((wedged.kind(), wedged.code()), ("core_spawn", 1));
        let refused = spawn_error(CoreSpawnError::Core(CoreClientError::Refused {
            status: 422,
            envelope: serde_json::json!({"kind": "not_found", "message": "gone"}),
            code: None,
        }));
        assert_eq!((refused.kind(), refused.code()), ("not_found", 3));
    }

    #[test]
    fn no_verb_forwards_without_machine_output() {
        for argv in [
            vec!["task", "new", "T"],
            vec!["task", "update", "t-1", "--priority", "low"],
            vec!["task", "append", "t-1", "x"],
            vec!["task", "claim", "t-1"],
            vec!["task", "release", "t-1"],
            vec!["task", "finish", "t-1"],
            vec!["task", "cancel", "t-1"],
            vec!["task", "get", "t-1"],
            vec!["task", "block", "t-1", "--on", "t-2"],
            vec!["task", "unblock", "t-1", "--all"],
            vec!["task", "next"],
            vec!["recent-activity"],
            vec!["task", "new", "T", "--json", "--quiet"],
            vec!["task", "claim", "t-1", "--json", "--quiet"],
        ] {
            assert_eq!(planned(&argv), None, "{argv:?} must run linked");
        }
        // An order the linked verb would refuse is left to the linked verb's own error.
        assert_eq!(
            planned(&["task", "new", "T", "--json", "--order", "x"]),
            None
        );
        assert_eq!(
            planned(&["task", "update", "t-1", "--json", "--order", "x"]),
            None
        );
    }

    #[test]
    fn decode_refuses_every_argument_of_the_wrong_type() {
        let cases = [
            (
                "shards_task_get",
                serde_json::json!([1]),
                "must be a JSON object",
            ),
            (
                "shards_task_get",
                serde_json::json!({"id": 1}),
                "'id' must be a string",
            ),
            (
                "shards_task_append",
                serde_json::json!({"task_id": "t", "text": "x", "timestamp": "yes"}),
                "'timestamp' must be a boolean",
            ),
            (
                "shards_task_list",
                serde_json::json!({"tags": [1]}),
                "'tags' must be an array of strings",
            ),
            (
                "shards_task_list",
                serde_json::json!({"tags": "a,b"}),
                "'tags' must be an array of strings",
            ),
            (
                "shards_task_new",
                serde_json::json!({"title": "t", "order": true}),
                "'order' must be a number or an empty string",
            ),
            (
                "shards_task_block",
                serde_json::json!({"task_id": "t"}),
                "missing parameter 'on'",
            ),
        ];
        for (tool, args, why) in cases {
            let err = decode(tool, &args).unwrap_err();
            assert_eq!(err.code(), 2, "{tool}: {err}");
            assert!(err.to_string().contains(why), "{tool}: {err}");
        }
    }

    #[test]
    fn decode_fills_the_defaults_the_cli_flags_carry() {
        let (g, command) = decode("shards_task_list", &Json::Null).unwrap();
        assert!(g.json && !g.quiet);
        match command {
            Command::Task(TaskArgs {
                sub: Some(TaskSub::List { limit, out, .. }),
            }) => {
                assert_eq!(limit, 20);
                assert!(out.json && !out.quiet);
            }
            other => panic!("decoded {other:?}"),
        }
        let (_, command) = decode("shards_recent_activity", &serde_json::json!({})).unwrap();
        match command {
            Command::RecentActivity(args) => assert_eq!(args.limit, 20),
            other => panic!("decoded {other:?}"),
        }
    }

    #[test]
    fn the_reconciling_read_uses_the_read_deadline() {
        assert_eq!(deadline_for_read(None), READ_DEADLINE);
        assert_eq!(deadline_for_read(Some("40")), Duration::from_millis(40));
        assert_eq!(deadline_for_read(Some("-1")), READ_DEADLINE);
    }

    /// A loopback client whose port has nothing listening: every call fails before a reply.
    fn unreachable_client() -> CoreClient {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        CoreClient::loopback(
            "127.0.0.1",
            port,
            Some("token".into()),
            PathBuf::from("/nonexistent/token"),
            "0123456789ab".into(),
        )
    }

    fn remote(err: ShardsError) -> (Json, i32) {
        match err {
            ShardsError::Remote { envelope, code, .. } => (envelope, code),
            other => panic!("expected a remote envelope, got {other:?}"),
        }
    }

    #[test]
    fn an_unknown_outcome_names_the_tool_and_never_claims_the_write_failed() {
        let request = Request {
            tool: "shards_task_new",
            args: serde_json::json!({"title": "T"}),
            reread: None,
        };
        let err = outcome_unknown(
            &unreachable_client(),
            &request,
            None,
            Duration::from_millis(30),
        );
        assert_eq!((err.kind(), err.code()), ("outcome_unknown", 1));
        let (envelope, code) = remote(err);
        assert_eq!(code, 1);
        assert_eq!(envelope["tool"], "shards_task_new");
        assert!(envelope.get("target").is_none(), "{envelope}");
        assert!(envelope.get("observed").is_none(), "{envelope}");
        let message = envelope["message"].as_str().unwrap();
        assert!(message.contains("within 30 ms"), "{message}");
        assert!(message.contains("may have landed"), "{message}");
        assert!(envelope["next_action"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn an_unknown_outcome_whose_re_read_fails_reports_that_failure() {
        let request = Request {
            tool: "shards_task_append",
            args: serde_json::json!({"task_id": "t-1", "text": "x"}),
            reread: Some(Reread::task("t-1")),
        };
        let err = outcome_unknown(
            &unreachable_client(),
            &request,
            Some("alice"),
            Duration::from_millis(30),
        );
        let (envelope, code) = remote(err);
        assert_eq!(code, 1);
        assert_eq!(envelope["target"], "t-1");
        assert!(envelope.get("observed").is_none(), "{envelope}");
        assert!(
            envelope["observed_error"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{envelope}"
        );
        assert!(
            envelope["message"]
                .as_str()
                .unwrap()
                .contains("re-read t-1"),
            "{envelope}"
        );
    }
}
