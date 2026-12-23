//! The hosted hub's core: one JSON request on stdin, one JSON reply on stdout.
//!
//! `services/shards-hub` runs this as a `wasm32-wasip1` module inside a Durable Object, which has
//! already checked the token and supplies the principal. Every rule about tasks, scopes and claims
//! stays in the `shards` library, so the hub and a laptop cannot disagree.

#![forbid(unsafe_code)]

use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use shards::config::load_config;
use shards::ctx::CallCtx;
use shards::mcp::{errors, remote::Principal, tools::Server, ToolProfile};
use shards::sync::{hub, Change};
use shards::todoist::status::{self, Source};
use shards::todoist::{sync, SyncOptions, SyncOutcome};
use shards::{Result, ShardsError};

/// How an agent works with tasks, for clients that have the connection but not the plugin.
const WORKFLOW: &str = "Shards is the shared task list for this person and all of their agents. \
Before substantive work, look for an existing task with shards_task_list or shards_search, or \
create one with shards_task_new. Claim it with shards_task_claim; claim_conflict means another \
agent has it, so pick different work. Record progress and decisions with shards_task_append. End \
with shards_task_finish, or shards_task_release if you stop early.";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    /// The tools and instructions this principal may see.
    Describe { principal: Value },
    /// One tool call.
    Call {
        principal: Value,
        tool: String,
        args: Value,
    },
    /// A linked laptop's changes. The Worker admits only the device token here, which is the
    /// owner's own machine, so there is no principal to narrow it.
    Sync { changes: Vec<Change> },
    /// One Todoist sync. The host has already decided that a run may start.
    Todoist { next_due: Option<String> },
    /// The laptop switched the hub's Todoist sync off.
    TodoistOff,
    /// Record that a run could not start or ended without its own report.
    TodoistFailed {
        message: String,
        next_due: Option<String>,
    },
}

/// The principal is valid only if every member also passes the vault's own identity rules.
fn context(principal: &Value) -> Result<CallCtx> {
    let cfg = load_config(None, None)?;
    let principal = Principal::from_wire(&principal.to_string())?;
    principal.validate_config(&cfg)?;
    Ok(CallCtx {
        cfg: Arc::new(cfg),
        principal: Some(principal),
    })
}

fn time(raw: Option<&str>) -> Result<Option<DateTime<Utc>>> {
    raw.map(|raw| {
        DateTime::parse_from_rfc3339(raw)
            .map(|at| at.with_timezone(&Utc))
            .map_err(|_| ShardsError::validation("next_due must be an RFC 3339 time"))
    })
    .transpose()
}

/// The hub always knows its schedule, so no next run clears the published one. The core's
/// recorders leave it alone then, which suits a one-shot sync on a laptop.
fn publish_no_repeat(vault: &Path, next_due: Option<DateTime<Utc>>) -> Result<()> {
    match next_due {
        Some(_) => Ok(()),
        None => status::record_next_due(vault, None),
    }
}

/// The laptop's sync, with its HTTP done by the host. `next_due` is the host's next alarm,
/// published together with the outcome.
fn todoist(next_due: Option<DateTime<Utc>>) -> Result<Value> {
    let cfg = load_config(None, None)?;
    let options = SyncOptions::new(Source::Hub, false).deferring_outcome();
    let outcome = sync(&cfg, Path::new(""), options);
    publish_no_repeat(cfg.vault(), next_due)?;
    match outcome {
        Ok(SyncOutcome::Done(report)) => {
            let counts = report.counts();
            status::record_ok(cfg.vault(), Source::Hub, counts.clone(), next_due)?;
            Ok(json!(counts))
        }
        // Unreachable here: the host starts one run at a time and there is no lock file.
        Ok(SyncOutcome::Busy) => Err(ShardsError::validation("todoist: a sync is running")),
        Err(error) => {
            status::record_error(cfg.vault(), Source::Hub, &error.to_string(), next_due)?;
            Err(error)
        }
    }
}

fn answer(request: Request) -> Result<Value> {
    match request {
        Request::Todoist { next_due } => todoist(time(next_due.as_deref())?),
        Request::TodoistFailed { message, next_due } => {
            let cfg = load_config(None, None)?;
            let next_due = time(next_due.as_deref())?;
            status::record_error(cfg.vault(), Source::Hub, &message, next_due)?;
            publish_no_repeat(cfg.vault(), next_due)?;
            Ok(Value::Null)
        }
        Request::TodoistOff => {
            status::record_off(load_config(None, None)?.vault(), Source::Hub)?;
            Ok(Value::Null)
        }
        Request::Describe { principal } => {
            let ctx = context(&principal)?;
            Ok(ctx.principal.map_or(Value::Null, |p| {
                json!({
                    "tools": p.tools(),
                    "instructions": format!("{WORKFLOW}\n\n{}", p.instructions()),
                })
            }))
        }
        Request::Call {
            principal,
            tool,
            args,
        } => {
            let ctx = context(&principal)?;
            let server = Server::for_daemon_request((*ctx.cfg).clone(), ToolProfile::All, None);
            // A domain refusal is a successful call carrying `isError`, as over stdio.
            Ok(match server.call_in(&ctx, &tool, &args) {
                Ok(outcome) => errors::success(&outcome.value, outcome.list),
                Err(error) => errors::failure(&error),
            })
        }
        Request::Sync { changes } => {
            let cfg = load_config(None, None)?;
            Ok(json!({ "results": hub::apply(&cfg, &changes)? }))
        }
    }
}

fn main() {
    let mut text = String::new();
    let reply = match std::io::stdin().read_to_string(&mut text) {
        Ok(_) => match serde_json::from_str(&text) {
            Ok(request) => answer(request).map_err(|e| e.to_string()),
            Err(e) => Err(format!("invalid hub request: {e}")),
        },
        Err(e) => Err(format!("unreadable hub request: {e}")),
    };
    println!(
        "{}",
        match reply {
            Ok(value) => json!({ "ok": value }),
            Err(message) => json!({ "error": message }),
        }
    );
}
