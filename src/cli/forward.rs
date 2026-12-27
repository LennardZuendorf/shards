//! Send local vault operations to the shared daemon; terminal-only commands stay local.

#[cfg(test)]
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Map, Value as Json};

use crate::cli::globals::GlobalOpts;
use crate::cli::{
    out, AssetSub, Command, MemorySub, NoteSub, OutFlags, RecentActivityArgs, ScratchSub, TaskArgs,
    TaskSub,
};
use crate::config::resolve_config_path;
use crate::core_client::{CoreClient, CoreClientError, Shape, OVERLOADED};
use crate::core_connection::{client_error, connect};
#[cfg(test)]
use crate::core_connection::{parse_url, spawn_error};
#[cfg(test)]
use crate::core_spawn::CoreSpawnError;
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};
use crate::mcp::schema::{self, Ann};

pub use crate::core_connection::{
    url, ENV_CORE, ENV_CORE_TOKEN, ENV_CORE_TOKEN_FILE, ENV_TOKEN_FILE, ENV_URL,
};
/// One deadline, in milliseconds, for every forwarded call.
pub const ENV_TIMEOUT_MS: &str = "SHARDS_CORE_TIMEOUT_MS";

/// The pause before a call refused for want of a slot goes out again.
const OVERLOAD_PAUSE: Duration = Duration::from_millis(50);
/// A read waits at most this long for the core.
pub const READ_DEADLINE: Duration = Duration::from_secs(5);
/// A mutation may legitimately wait out the 15 s entity-lock budget inside the core.
pub const WRITE_DEADLINE: Duration = Duration::from_secs(30);

/// The affected record can be read back through the same daemon when a write is uncertain.
struct MutationEffect {
    tool: &'static str,
    target: Option<String>,
    reread: Option<(&'static str, Json)>,
}

fn task_effect(command: &Command) -> Option<MutationEffect> {
    let Command::Task(TaskArgs { sub: Some(sub) }) = command else {
        return None;
    };
    let (tool, target) = match sub {
        TaskSub::New { .. } => ("shards_task_new", None),
        TaskSub::Next { claim: true, .. } => ("shards_task_next", None),
        TaskSub::Update { task_id, .. } => ("shards_task_update", Some(task_id)),
        TaskSub::Append { task_id, .. } => ("shards_task_append", Some(task_id)),
        TaskSub::SetBody { task_id, .. } => ("shards_task_set_body", Some(task_id)),
        TaskSub::Claim { task_id, .. } => ("shards_task_claim", Some(task_id)),
        TaskSub::Release { task_id, .. } => ("shards_task_release", Some(task_id)),
        TaskSub::Finish { task_id, .. } => ("shards_task_finish", Some(task_id)),
        TaskSub::Cancel { task_id, .. } => ("shards_task_cancel", Some(task_id)),
        TaskSub::Block { task_id, .. } => ("shards_task_block", Some(task_id)),
        TaskSub::Unblock { task_id, .. } => ("shards_task_unblock", Some(task_id)),
        TaskSub::Delete { task_id, .. } => ("task delete", Some(task_id)),
        _ => return None,
    };
    Some(MutationEffect {
        tool,
        target: target.cloned(),
        reread: target.map(|id| ("shards_task_get", serde_json::json!({ "id": id }))),
    })
}

fn mutation_effect(command: &Command, actor: Option<&str>) -> Option<MutationEffect> {
    let (tool, target, read_tool, args) = match command {
        Command::Note(args) => {
            let (tool, target) = match args.sub.as_ref()? {
                NoteSub::Append { target, .. } => ("shards_note_append", target),
                NoteSub::Update { target, .. } => ("shards_note_update", target),
                NoteSub::Claim { target, .. } => ("shards_note_claim", target),
                NoteSub::Release { target, .. } => ("shards_note_release", target),
                _ => return None,
            };
            (
                tool,
                target,
                "shards_note_get",
                serde_json::json!({ "id": target }),
            )
        }
        Command::Memory(args) => {
            let (tool, target) = match args.sub.as_ref()? {
                MemorySub::Append { target, .. } => ("shards_memory_append", target),
                MemorySub::Update { target, .. } => ("shards_memory_update", target),
                MemorySub::Forget {
                    target,
                    expired: false,
                    ..
                } => ("shards_memory_forget", target),
                _ => return None,
            };
            (
                tool,
                target,
                "shards_memory_get",
                serde_json::json!({ "target": target }),
            )
        }
        Command::Scratch(args) => {
            let (tool, name, agent) = match args.sub.as_ref()? {
                ScratchSub::Set { name, agent, .. } => ("shards_scratch_set", name, agent),
                ScratchSub::Append { name, agent, .. } => ("shards_scratch_append", name, agent),
                _ => return None,
            };
            let agent = agent.as_deref().or(actor)?;
            (
                tool,
                name,
                "shards_scratch_get",
                serde_json::json!({ "name": name, "agent": agent }),
            )
        }
        Command::Asset(args) => {
            let AssetSub::Attach { asset_id, .. } = args.sub.as_ref()? else {
                return None;
            };
            (
                "shards_asset_attach",
                asset_id,
                "shards_asset_get",
                serde_json::json!({ "asset_id": asset_id }),
            )
        }
        _ => return task_effect(command),
    };
    Some(MutationEffect {
        tool,
        target: Some(target.clone()),
        reread: Some((read_tool, args)),
    })
}

/// Keep the original CLI semantics (including local flags and prompts) across IPC.
pub fn run(ctx: &mut Ctx, command: Command) -> Result<i32> {
    use super::daemon_request::{local, Invocation, CAPABILITY};
    if local(&command) {
        return crate::cli::dispatch(ctx, command);
    }
    if matches!(&command, Command::Config(_)) && crate::core_connection::url().is_none() {
        let config = resolve_config_path(ctx.g.config.as_deref());
        if !config.exists()
            || crate::core_spawn::running_daemon(ctx.cfg()?.vault(), &config)
                .map_err(crate::core_connection::spawn_error)?
                .is_none()
        {
            return crate::cli::dispatch(ctx, command);
        }
    }
    let metadata = mutation_effect(&command, ctx.actor());
    let mut request = Invocation::prepare(ctx, command)?;
    let config = resolve_config_path(ctx.g.config.as_deref());
    let vault = ctx.cfg()?.vault().to_owned();
    let actor = ctx.actor().map(str::to_owned);
    let mut client = connect(&vault, &config)?;
    let mut retry_connection = true;
    let mut queued_since = None;
    loop {
        let mut args = serde_json::to_value(&request)
            .map_err(|e| ShardsError::validation(format!("invalid CLI request: {e}")))?;
        require_cli(&client, &mut args)?;
        let budget = parse_override(timeout_override().as_deref()).unwrap_or_else(|| {
            if request.mutates() {
                WRITE_DEADLINE
            } else {
                READ_DEADLINE
            }
        });
        let result = client.clone().with_deadline(budget).call_shaped(
            CAPABILITY,
            &args,
            Shape::Cli,
            actor.as_deref(),
        );
        match result.and_then(|reply| render_reply(ctx, reply)) {
            Ok(exit) => return Ok(exit),
            Err(ref error) if waits_for_a_slot(error, &mut queued_since, budget) => {
                std::thread::sleep(OVERLOAD_PAUSE);
            }
            Err(error) if retry_connection && error.before_send() => {
                retry_connection = false;
                client = connect(&vault, &config)?;
            }
            Err(CoreClientError::Refused { ref envelope, .. })
                if envelope.get("kind").and_then(Json::as_str) == Some("confirmation_required") =>
            {
                let id = envelope
                    .get("target")
                    .and_then(Json::as_str)
                    .ok_or_else(|| ShardsError::validation("invalid delete confirmation"))?;
                out::delete_guard(ctx, id, false)?;
                request.confirm(id.to_owned());
            }
            Err(error) if request.mutates() && error.uncertain_reply() => {
                if let Some(info) = metadata.as_ref() {
                    return Err(outcome_unknown(&client, info, actor.as_deref(), &error));
                }
                return Err(ShardsError::OutcomeUnknown(
                    "the daemon reply was lost; read the affected record before retrying".into(),
                ));
            }
            Err(error) => return Err(client_error(error)),
        }
    }
}

/// Whether to send the call again: the daemon had no free slot, and this command has not yet
/// waited out its deadline.
fn waits_for_a_slot(
    error: &CoreClientError,
    since: &mut Option<Instant>,
    budget: Duration,
) -> bool {
    let CoreClientError::Refused { envelope, .. } = error else {
        return false;
    };
    envelope.get("message").and_then(Json::as_str) == Some(OVERLOADED)
        && since.get_or_insert_with(Instant::now).elapsed() < budget
}

fn render_reply(
    ctx: &Ctx,
    mut reply: crate::core_client::CallReply,
) -> std::result::Result<i32, CoreClientError> {
    let stdout = reply
        .stdout
        .ok_or_else(|| CoreClientError::Protocol("missing CLI reply".into()))?;
    if let Some(blocks) = reply.value.get_mut("presentation") {
        let presentation: Vec<super::presentation::Block> = serde_json::from_value(blocks.take())
            .map_err(|error| {
            CoreClientError::Protocol(format!("invalid daemon presentation: {error}"))
        })?;
        for block in presentation {
            block.render(ctx);
        }
    }
    out::emit_rendered(&stdout, &reply.stderr);
    Ok(reply.exit)
}

pub(super) fn require_cli(client: &CoreClient, args: &mut Json) -> Result<()> {
    let offered = client.capabilities_for_cli().map_err(client_error)?;
    super::daemon_capabilities::prepare(args, &offered)
}

/// A mutation the core did not answer in time may have landed. Re-read the record it addressed
/// so the caller sees what the vault holds now, and never claim the write did not happen.
fn outcome_unknown(
    client: &CoreClient,
    request: &MutationEffect,
    actor: Option<&str>,
    error: &CoreClientError,
) -> ShardsError {
    let target = request.target.as_deref();
    let reason = match error {
        CoreClientError::Timeout { deadline } => {
            format!("no reply within {} ms", deadline.as_millis())
        }
        other => other.to_string(),
    };
    let message = format!(
        "{}: {reason}; the write may have landed{}",
        request.tool,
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
    if let Some(id) = target {
        envelope.insert("target".into(), Json::String(id.to_string()));
    }
    if let Some((tool, args)) = &request.reread {
        let reread = client
            .clone()
            .with_deadline(deadline_for_read(timeout_override().as_deref()))
            .call_shaped(tool, args, Shape::Cli, actor);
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

/// `SHARDS_CORE_TIMEOUT_MS`, when set.
pub(crate) fn timeout_override() -> Option<String> {
    std::env::var(ENV_TIMEOUT_MS).ok()
}

/// Whether `tool` may write: every tool but the read-only ones.
fn mutating(tool: &str) -> bool {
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
    /// to the same list because every element came out of `parse_csv`.
    fn csv(&mut self, key: &str) -> Result<Option<String>> {
        match self.map.remove(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Array(items)) => {
                let mut out: Vec<String> = Vec::new();
                for item in items {
                    match item {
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
                all: a.flag("all")?,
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
        let err = decode("shards_note_list", &serde_json::json!({})).unwrap_err();
        assert!(err.to_string().contains("no CLI shape"), "{err}");
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn a_call_refused_for_want_of_a_slot_goes_out_again_within_the_deadline() {
        let refused = |message: &str| CoreClientError::Refused {
            envelope: serde_json::json!({"kind": "core_busy", "message": message}),
            code: Some(1),
            status: 503,
        };
        let budget = Duration::from_secs(5);
        let mut since = None;
        assert!(waits_for_a_slot(&refused(OVERLOADED), &mut since, budget));
        assert!(waits_for_a_slot(&refused(OVERLOADED), &mut since, budget));
        assert!(!waits_for_a_slot(
            &refused(OVERLOADED),
            &mut since,
            Duration::ZERO
        ));
        // A daemon that is closing, or busy with calls a stop waits for, is not a free slot.
        assert!(!waits_for_a_slot(
            &refused("daemon is shutting down"),
            &mut None,
            budget
        ));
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
        let request = MutationEffect {
            tool: "shards_task_new",
            target: None,
            reread: None,
        };
        let err = outcome_unknown(
            &unreachable_client(),
            &request,
            None,
            &CoreClientError::Timeout {
                deadline: Duration::from_millis(30),
            },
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
        let request = MutationEffect {
            tool: "shards_task_append",
            target: Some("t-1".into()),
            reread: Some(("shards_task_get", serde_json::json!({ "id": "t-1" }))),
        };
        let err = outcome_unknown(
            &unreachable_client(),
            &request,
            Some("alice"),
            &CoreClientError::Timeout {
                deadline: Duration::from_millis(30),
            },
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
