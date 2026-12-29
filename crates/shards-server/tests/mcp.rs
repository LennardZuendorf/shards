//! `/mcp`: the task tools over Streamable HTTP, as agents reach them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io::{self, Read};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use shards::ctx::CallCtx;
use shards::mcp::{tools::Server, ToolProfile};
use shards_server::hub::principal;
use shards_server::vault::{Faults, Point};
use support::{exchange, message, parsed, text, Options, Raw, TestHub, SECRET};
use tokio::io::AsyncWriteExt;

const ACCEPT: &str = "application/json, text/event-stream";

/// The text agents got from the hub before this one, word for word.
const WORKFLOW: &str = "Shards is the shared task list for this person and all of their agents. \
Before substantive work, look for an existing task with shards_task_list or shards_search, or \
create one with shards_task_new. Claim it with shards_task_claim; claim_conflict means another \
agent has it, so pick different work. Record progress and decisions with shards_task_append. End \
with shards_task_finish, or shards_task_release if you stop early.";

async fn start() -> TestHub {
    start_with(Arc::new(|_| Ok(()))).await
}

/// A configured hub that looks keys up in its database.
async fn start_with(faults: Faults) -> TestHub {
    let hub = TestHub::start_with(Options {
        faults,
        real_keys: true,
        ..Options::default()
    })
    .await;
    let body = json!({"owner": "me", "timezone": "Europe/Berlin"});
    let reply = admin(&hub, "PUT", "vault", body, "").await;
    assert_eq!(reply.status, 200, "{}", text(&reply));
    hub
}

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value, more: &str) -> Raw {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let path = format!("/admin/{path}");
    let bytes = message(method, &path, "hub", SECRET, more, body.as_bytes());
    exchange(hub, &bytes).await
}

async fn key(hub: &TestHub, agent: &str) -> String {
    let body = json!({"agent": agent, "spaces": ["tasks"], "access": "write", "days": 1});
    let reply = admin(hub, "POST", "tokens", body, "").await;
    assert_eq!(reply.status, 201, "{}", text(&reply));
    parsed(&reply)["token"].as_str().unwrap().to_string()
}

fn request(key: &str, more: &str, body: &[u8]) -> Vec<u8> {
    let more = format!("content-type: application/json\r\naccept: {ACCEPT}\r\n{more}");
    message("POST", "/mcp", "hub", key, &more, body)
}

fn rpc(method: &str, params: Value) -> Vec<u8> {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        .to_string()
        .into_bytes()
}

/// The `result` of one JSON-RPC request.
async fn result(hub: &TestHub, key: &str, method: &str, params: Value) -> Value {
    let reply = exchange(hub, &request(key, "", &rpc(method, params))).await;
    assert_eq!(reply.status, 200, "{}", text(&reply));
    let mut reply = parsed(&reply);
    assert!(reply.get("error").is_none(), "{reply}");
    reply["result"].take()
}

async fn call(hub: &TestHub, key: &str, name: &str, arguments: Value) -> Value {
    let params = json!({"name": name, "arguments": arguments});
    result(hub, key, "tools/call", params).await
}

/// What a tool result says, as the JSON in its first text block.
fn said(result: &Value) -> Value {
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn succeeded(result: Value) -> Value {
    assert_ne!(result["isError"], json!(true), "{result}");
    said(&result)
}

fn refused(result: Value) -> Value {
    assert_eq!(result["isError"], json!(true), "{result}");
    said(&result)
}

fn names(tools: &Value) -> Vec<&str> {
    let tools = tools.as_array().unwrap();
    tools.iter().map(|t| t["name"].as_str().unwrap()).collect()
}

/// The tools the core allows a key with these scopes.
fn allowed(hub: &TestHub, actor: &str, scopes: &[&str]) -> Value {
    let connection = rusqlite::Connection::open(hub.database()).unwrap();
    let scopes: Vec<String> = scopes.iter().map(|s| s.to_string()).collect();
    Value::Array(principal(&connection, actor, &scopes).unwrap().tools())
}

async fn listed(hub: &TestHub) -> String {
    let reader = key(hub, "reader").await;
    succeeded(call(hub, &reader, "shards_task_list", json!({})).await).to_string()
}

#[tokio::test]
async fn tools_list_is_what_the_keys_scopes_allow() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;

    let listed = result(&hub, &claude, "tools/list", json!({})).await;
    assert_eq!(listed["tools"], allowed(&hub, "claude", &["tasks:write"]));
    let listed_names = names(&listed["tools"]);
    assert!(listed_names.contains(&"shards_task_claim"));
    for space in [
        "host_",
        "shards_note",
        "shards_memory",
        "shards_scratch",
        "shards_asset",
    ] {
        assert!(
            !listed_names.iter().any(|n| n.starts_with(space)),
            "{space} in {listed_names:?}"
        );
    }
}

/// Run a tool on the volume with no key, and so with no scope.
async fn as_operator(hub: &TestHub, tool: &str, arguments: Value) -> String {
    let slot = hub.hub.reserve().unwrap();
    let config = hub.hub.call(slot, |vault| vault.config()).await;
    let config = config.unwrap().unwrap();
    let server = Server::for_daemon_request(config.clone(), ToolProfile::All, None);
    let ctx = CallCtx {
        cfg: Arc::new(config),
        principal: None,
    };
    let outcome = server.call_in(&ctx, tool, &arguments);
    outcome.unwrap().value.to_string()
}

#[tokio::test]
async fn a_task_key_reaches_tasks_only() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let note = json!({"title": "Zanzibar plan"});
    as_operator(&hub, "shards_note_new", note).await;
    let task = json!({"title": "Zanzibar task"});
    succeeded(call(&hub, &claude, "shards_task_new", task).await);

    let new = json!({"title": "Zanzibar more"});
    refused(call(&hub, &claude, "shards_note_new", new).await);
    let query = json!({"query": "Zanzibar"});
    let found = succeeded(call(&hub, &claude, "shards_search", query).await).to_string();
    assert!(found.contains("Zanzibar task"), "{found}");
    assert!(!found.contains("Zanzibar plan"), "{found}");
    // The note is there to be found.
    let query = json!({"query": "Zanzibar"});
    let found = as_operator(&hub, "shards_search", query).await;
    assert!(found.contains("Zanzibar plan"), "{found}");
}

#[tokio::test]
async fn initialize_and_discover_give_the_workflow_and_the_actor() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let params = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"},
    });
    let initialized = result(&hub, &claude, "initialize", params).await;
    let instructions = initialized["instructions"].as_str().unwrap();
    assert!(instructions.starts_with(WORKFLOW), "{instructions}");
    assert!(instructions.contains("claude"), "{instructions}");
    assert!(initialized["capabilities"]["tools"].is_object());

    let params = json!({"_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    }});
    let headers = "mcp-protocol-version: 2026-07-28\r\nmcp-method: server/discover\r\n";
    let reply = exchange(
        &hub,
        &request(&claude, headers, &rpc("server/discover", params)),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", text(&reply));
    assert_eq!(
        parsed(&reply)["result"]["instructions"],
        initialized["instructions"]
    );
}

#[tokio::test]
async fn of_two_claims_at_once_one_wins() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let codex = key(&hub, "codex").await;
    let new = json!({"title": "Ship it"});
    let task = succeeded(call(&hub, &claude, "shards_task_new", new).await);
    let id = json!({"task_id": task["id"]});

    let (first, second) = tokio::join!(
        call(&hub, &claude, "shards_task_claim", id.clone()),
        call(&hub, &codex, "shards_task_claim", id.clone()),
    );
    let lost = [first, second]
        .into_iter()
        .filter(|r| r["isError"] == json!(true))
        .map(|r| said(&r))
        .collect::<Vec<_>>();
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["kind"], "claim_conflict");
}

#[tokio::test]
async fn a_batch_is_refused_and_only_post_is_served() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;

    for body in ["[]", " \n [{}]"] {
        let reply = exchange(&hub, &request(&claude, "", body.as_bytes())).await;
        assert_eq!(reply.status, 400, "{}", text(&reply));
    }
    for method in ["GET", "DELETE"] {
        let accept = format!("accept: {ACCEPT}\r\n");
        let bytes = message(method, "/mcp", "hub", &claude, &accept, b"");
        assert_eq!(exchange(&hub, &bytes).await.status, 405, "{method}");
    }
}

#[tokio::test]
async fn any_host_name_and_a_large_call_are_accepted() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let more = format!("content-type: application/json\r\naccept: {ACCEPT}\r\n");
    let body = rpc("tools/list", json!({}));
    let bytes = message("POST", "/mcp", "hub.example.com", &claude, &more, &body);
    assert_eq!(exchange(&hub, &bytes).await.status, 200);

    let large = json!({"title": "Big", "body": "word ".repeat(3 * 1024 * 1024 / 5)});
    succeeded(call(&hub, &claude, "shards_task_new", large).await);
}

#[tokio::test]
async fn a_write_is_kept_when_the_client_hangs_up() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let titles: Vec<String> = (0..20).map(|n| format!("Hung up {n:02}")).collect();
    for title in &titles {
        let params = json!({"name": "shards_task_new", "arguments": {"title": title}});
        let mut stream = hub.connect().await;
        stream
            .write_all(&request(&claude, "", &rpc("tools/call", params)))
            .await
            .unwrap();
        drop(stream);
    }

    let mut tasks = String::new();
    for _ in 0..50 {
        tasks = listed(&hub).await;
        if titles.iter().all(|t| tasks.contains(t)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let lost: Vec<_> = titles.iter().filter(|t| !tasks.contains(*t)).collect();
    panic!("lost {lost:?}");
}

#[tokio::test]
async fn a_full_queue_is_503_and_calls_give_their_place_back() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let list = request(&claude, "", &rpc("tools/list", json!({})));

    // Methods that use the vault and one that does not.
    result(&hub, &claude, "tools/list", json!({})).await;
    result(&hub, &claude, "ping", json!({})).await;
    succeeded(call(&hub, &claude, "shards_task_list", json!({})).await);
    let places: Vec<_> = (0..64).map(|_| hub.hub.reserve().unwrap()).collect();

    let reply = exchange(&hub, &list).await;
    assert_eq!(reply.status, 503, "{}", text(&reply));
    assert_eq!(reply.header("retry-after"), Some("1"));
    drop(places);
    assert_eq!(exchange(&hub, &list).await.status, 200);
}

#[tokio::test]
async fn a_write_that_cannot_be_stored_is_a_hub_error_result() {
    const NONE: u8 = 0;
    const FULL: u8 = 1;
    const BROKEN: u8 = 2;
    const VOLUME: u8 = 3;
    let mode = Arc::new(AtomicU8::new(NONE));
    let faults: Faults = {
        let mode = mode.clone();
        Arc::new(move |point| match (mode.load(Ordering::SeqCst), point) {
            (FULL, Point::BeforeCommit) => Err(io::ErrorKind::StorageFull.into()),
            (BROKEN, Point::BeforeCommit) => Err(io::Error::other("broken")),
            (VOLUME, Point::Apply(_)) => Err(io::Error::other("unwritable")),
            _ => Ok(()),
        })
    };
    let hub = start_with(faults).await;
    let claude = key(&hub, "claude").await;
    let new = |title: &str| call(&hub, &claude, "shards_task_new", json!({"title": title}));
    let failed = |result: Value, message: &str| {
        let said = refused(result);
        assert_eq!(said, json!({"kind": "hub_error", "message": message}));
    };

    mode.store(FULL, Ordering::SeqCst);
    failed(new("Full").await, "the hub's disk is full");
    mode.store(BROKEN, Ordering::SeqCst);
    failed(
        new("Broken").await,
        "The hub failed while running this call. Nothing was stored.",
    );
    // This one commits, then cannot reach the volume: the next has to wait for it.
    mode.store(VOLUME, Ordering::SeqCst);
    succeeded(new("Waiting").await);
    failed(
        new("Refused").await,
        "The hub's volume cannot be written. Nothing was stored.",
    );

    mode.store(NONE, Ordering::SeqCst);
    let tasks = listed(&hub).await;
    assert!(tasks.contains("Waiting"), "{tasks}");
    for lost in ["Full", "Broken", "Refused"] {
        assert!(!tasks.contains(lost), "{tasks}");
    }
}

#[tokio::test]
async fn a_commit_with_an_unknown_outcome_is_not_reported_as_nothing_stored() {
    let lost = Arc::new(AtomicU8::new(0));
    let faults: Faults = {
        let lost = lost.clone();
        Arc::new(move |point| match (lost.load(Ordering::SeqCst), point) {
            (1, Point::Committed | Point::Reread) => Err(io::Error::other("lost")),
            _ => Ok(()),
        })
    };
    let hub = start_with(faults).await;
    let claude = key(&hub, "claude").await;

    lost.store(1, Ordering::SeqCst);
    let new = json!({"title": "Landed"});
    let said = refused(call(&hub, &claude, "shards_task_new", new).await);
    let message = "The outcome is unknown; read the task before you try again.";
    assert_eq!(said, json!({"kind": "hub_error", "message": message}));

    lost.store(0, Ordering::SeqCst);
    let tasks = listed(&hub).await;
    assert!(tasks.contains("Landed"), "{tasks}");
}

#[tokio::test]
async fn a_read_only_key_reads_and_cannot_write() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let new = json!({"title": "Only look"});
    let task = succeeded(call(&hub, &claude, "shards_task_new", new).await);
    let body = json!({"agent": "codex", "spaces": ["tasks"], "access": "read", "days": 1});
    let reply = admin(&hub, "POST", "tokens", body, "").await;
    assert_eq!(reply.status, 201, "{}", text(&reply));
    let reader = parsed(&reply)["token"].as_str().unwrap().to_string();

    let list = succeeded(call(&hub, &reader, "shards_task_list", json!({})).await);
    assert!(list.to_string().contains("Only look"), "{list}");
    let id = json!({"task_id": task["id"]});
    refused(call(&hub, &reader, "shards_task_claim", id).await);
    let more = json!({"title": "Sneaked in"});
    refused(call(&hub, &reader, "shards_task_new", more).await);
    let tasks = listed(&hub).await;
    assert!(!tasks.contains("Sneaked in"), "{tasks}");
    assert!(!tasks.contains("codex"), "{tasks}");
}

#[tokio::test]
async fn mcp_is_gzipped_and_admin_is_not() {
    let hub = start().await;
    let claude = key(&hub, "claude").await;
    let gzip = "accept-encoding: gzip\r\n";
    let list = rpc("tools/list", json!({}));

    let plain = exchange(&hub, &request(&claude, "", &list)).await;
    assert_eq!(plain.header("content-encoding"), None);
    let packed = exchange(&hub, &request(&claude, gzip, &list)).await;
    assert_eq!(packed.header("content-encoding"), Some("gzip"));
    assert_eq!(packed.header("vary"), Some("accept-encoding"));
    let mut unpacked = Vec::new();
    flate2::read::GzDecoder::new(packed.bytes.as_slice())
        .read_to_end(&mut unpacked)
        .unwrap();
    let unpacked: Value = serde_json::from_slice(&unpacked).unwrap();
    assert_eq!(unpacked, parsed(&plain));

    let tokens = admin(&hub, "GET", "tokens", Value::Null, gzip).await;
    assert_eq!(tokens.status, 200);
    assert!(tokens.bytes.len() > 32);
    assert_eq!(tokens.header("content-encoding"), None);
}
