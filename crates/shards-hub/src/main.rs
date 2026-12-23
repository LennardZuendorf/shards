//! The hosted hub's core: one JSON request on stdin, one JSON reply on stdout.
//!
//! `services/shards-hub` runs this as a `wasm32-wasip1` module inside a Durable Object, which has
//! already checked the token and supplies the principal. Every rule about tasks, scopes and claims
//! stays in the `shards` library, so the hub and a laptop cannot disagree.

#![forbid(unsafe_code)]

use std::io::Read;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};
use shards::config::load_config;
use shards::ctx::CallCtx;
use shards::mcp::{errors, remote::Principal, tools::Server, ToolProfile};
use shards::sync::{hub, Change};
use shards::Result;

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

fn answer(request: Request) -> Result<Value> {
    match request {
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
