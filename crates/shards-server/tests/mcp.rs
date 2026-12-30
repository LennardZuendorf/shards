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

#[tokio::test]
async fn catalog_counts_match_the_six_reference_grants() {
    let hub = start().await;
    let all_spaces = json!(["tasks", "memories", "notes", "scratch", "assets"]);
    let all_allowances = json!([
        "notes:adopt",
        "memories:supersede",
        "memories:forget",
        "guide:read"
    ]);
    let canonical = shards::mcp::schema::tools_list(ToolProfile::All);
    let canonical = canonical.as_array().unwrap();
    for (profile, expected) in [
        (ToolProfile::All, 43),
        (ToolProfile::Compact, 25),
        (ToolProfile::Agent, 13),
    ] {
        assert_eq!(
            shards::mcp::catalog::project(profile, canonical, false).len(),
            expected,
            "local {}",
            profile.name()
        );
    }

    for (source, spaces, access, allow, expected) in [
        (
            "linked",
            all_spaces.clone(),
            "write",
            all_allowances,
            [43, 25, 13],
        ),
        ("all-spaces", all_spaces, "write", json!([]), [39, 22, 13]),
        (
            "replicated",
            json!(["tasks", "memories"]),
            "write",
            json!([]),
            [24, 14, 11],
        ),
        (
            "task-writer",
            json!(["tasks"]),
            "write",
            json!([]),
            [18, 11, 9],
        ),
        (
            "task-reader",
            json!(["tasks"]),
            "read",
            json!([]),
            [8, 5, 4],
        ),
    ] {
        for (profile, count) in ["all", "compact", "agent"].into_iter().zip(expected) {
            let reply = admin(
                &hub,
                "POST",
                "tokens",
                json!({
                    "agent":format!("{source}-{profile}"),"profile":profile,"spaces":spaces,
                    "access":access,"allow":allow,
                }),
                "",
            )
            .await;
            assert_eq!(reply.status, 201, "{source} {profile}: {}", text(&reply));
            let key = parsed(&reply);
            let listed = result(
                &hub,
                key["token"].as_str().unwrap(),
                "tools/list",
                json!({}),
            )
            .await;
            let tools = names(&listed["tools"]);
            assert_eq!(tools.len(), count, "{source} {profile}: {tools:?}");
        }
    }
}

#[tokio::test]
async fn key_profiles_survive_reopen_and_gate_discovery_and_dispatch() {
    let hub = start().await;
    let mut keys = Vec::new();
    for profile in ["compact", "agent"] {
        let reply = admin(
            &hub,
            "POST",
            "tokens",
            json!({
                "agent": profile, "profile": profile, "spaces": ["tasks"],
            }),
            "",
        )
        .await;
        assert_eq!(reply.status, 201, "{}", text(&reply));
        let issued = parsed(&reply);
        assert_eq!(issued["profile"], profile);
        keys.push(issued["token"].as_str().unwrap().to_string());
    }
    let hub = hub
        .restart(Options {
            real_keys: true,
            ..Options::default()
        })
        .await;
    let [compact, agent] = keys.as_slice() else {
        unreachable!()
    };
    for (token, count, can_cancel) in [(compact, 11, true), (agent, 9, false)] {
        let listed = result(&hub, token, "tools/list", json!({})).await;
        let tools = names(&listed["tools"]);
        assert_eq!(tools.len(), count, "{tools:?}");
        assert!(tools.contains(&"shards_task_query"));
        assert_eq!(tools.contains(&"shards_task_cancel"), can_cancel);
        assert!(!tools.contains(&"shards_task_get"));
        assert!(!tools.contains(&"shards_memory_write"));
        refused(
            call(
                &hub,
                token,
                "shards_task_new",
                json!({"title":"Omitted legacy name"}),
            )
            .await,
        );
        refused(
            call(
                &hub,
                token,
                "shards_memory_write",
                json!({"op":"create","title":"Out of scope"}),
            )
            .await,
        );
    }

    succeeded(
        call(
            &hub,
            compact,
            "shards_task_create",
            json!({"title":"Projected task"}),
        )
        .await,
    );
    let listed = succeeded(call(&hub, agent, "shards_task_query", json!({"op":"list"})).await);
    assert!(listed.to_string().contains("Projected task"));
    assert!(!listed.to_string().contains("Omitted legacy name"));
    refused(
        call(
            &hub,
            agent,
            "shards_task_query",
            json!({"op":"next","claim":true}),
        )
        .await,
    );
}

#[tokio::test]
async fn compact_auxiliary_surfaces_obey_the_authenticated_catalog() {
    let hub = start().await;
    let reply = admin(&hub, "POST", "tokens", json!({
        "agent": "writer", "profile": "compact", "spaces": ["tasks", "memories"], "allow": ["guide:read"],
    }), "").await;
    assert_eq!(reply.status, 201, "{}", text(&reply));
    let token = parsed(&reply);
    let writer = token["token"].as_str().unwrap();
    let legacy = key(&hub, "legacy").await;
    let initialize = json!({
        "protocolVersion":"2025-06-18", "capabilities":{}, "clientInfo":{"name":"test","version":"1"},
    });
    let active = result(&hub, writer, "initialize", initialize.clone()).await;
    assert!(active["capabilities"]["resources"].is_object());
    assert!(active["capabilities"]["prompts"].is_object());
    let old = result(&hub, &legacy, "initialize", initialize).await;
    assert_eq!(old["capabilities"], json!({"tools":{}}));
    let legacy_guide = admin(
        &hub,
        "POST",
        "tokens",
        json!({
            "agent":"manual","spaces":["tasks"],"access":"read","allow":["guide:read"],
        }),
        "",
    )
    .await;
    assert_eq!(legacy_guide.status, 201);
    let legacy_guide = parsed(&legacy_guide);
    let manual = legacy_guide["token"].as_str().unwrap();
    let guidance = succeeded(
        call(
            &hub,
            manual,
            "shards_guide",
            json!({"topic":"skill:using-shards"}),
        )
        .await,
    );
    assert!(guidance.to_string().contains("shards_task_get"));
    assert!(!guidance.to_string().contains("shards_task_claim"));
    assert!(!guidance.to_string().contains("shards_memory"));
    let visible_tools = result(&hub, manual, "tools/list", json!({})).await;
    assert!(!visible_tools.to_string().contains("workflow|install"));
    let listed = result(&hub, writer, "resources/templates/list", json!({})).await;
    let uris: Vec<_> = listed["resourceTemplates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["uriTemplate"].as_str().unwrap())
        .collect();
    assert_eq!(uris, ["shards://task/{id}", "shards://memory/{id}"]);
    let guide = result(
        &hub,
        writer,
        "resources/read",
        json!({"uri":"shards://guide"}),
    )
    .await;
    assert!(guide.to_string().contains("shards_task_assignment"));
    let prompt = result(
        &hub,
        writer,
        "prompts/get",
        json!({
            "name":"shards_resume_task","arguments":{"task_id":"t-READY"},
        }),
    )
    .await;
    assert!(prompt.to_string().contains("t-READY"));
    assert!(!prompt.to_string().contains("session ID"));

    let memory = succeeded(call(&hub, writer, "shards_memory_write", json!({
        "op":"create", "title":"Private evidence", "scope":"private", "body":"only the author",
    })).await);
    let uri = format!("shards://memory/{}", memory["id"].as_str().unwrap());
    let contents = result(&hub, writer, "resources/read", json!({"uri":uri})).await;
    assert!(contents.to_string().contains("only the author"));

    let other_reply = admin(
        &hub,
        "POST",
        "tokens",
        json!({
            "agent":"reader", "profile":"compact", "spaces":["memories"], "access":"read",
        }),
        "",
    )
    .await;
    assert_eq!(other_reply.status, 201, "{}", text(&other_reply));
    let other = parsed(&other_reply);
    let reader = other["token"].as_str().unwrap();
    let mut errors = Vec::new();
    for uri in [&uri, "shards://memory/m-missing"] {
        let reply = exchange(
            &hub,
            &request(reader, "", &rpc("resources/read", json!({"uri":uri}))),
        )
        .await;
        errors.push(parsed(&reply)["error"].clone());
    }
    assert_eq!(errors[0], errors[1]);
    assert_eq!(errors[0]["data"]["kind"], "resource_unavailable");
}

#[tokio::test]
async fn compact_note_resource_reads_the_authorized_linked_snapshot() {
    let hub = start().await;
    let agent = parsed(
        &admin(
            &hub,
            "POST",
            "tokens",
            json!({
                "agent":"reader","spaces":["notes"],"access":"read","profile":"knowledge",
            }),
            "",
        )
        .await,
    );
    let agent = agent["token"].as_str().unwrap();
    let device = parsed(
        &admin(
            &hub,
            "POST",
            "tokens",
            json!({
                "device":"linked-laptop","forwarding":true,
            }),
            "",
        )
        .await,
    );
    let device = device["token"].as_str().unwrap();
    let lease = "a".repeat(32);
    let poll = json!({"op":"poll","lease":lease}).to_string();
    let path = "/sync/forward";
    let headers = "content-type: application/json\r\n";
    let ready = message("POST", path, "hub", device, headers, poll.as_bytes());
    assert_eq!(exchange(&hub, &ready).await.status, 200);

    let emulate_device = async {
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            let reply = exchange(&hub, &ready).await;
            let job = parsed(&reply);
            if job["id"].is_null() {
                continue;
            }
            assert_eq!(job["tool"], "shards_note_get");
            assert_eq!(job["arguments"], json!({"id":"n-EXACT"}));
            assert!(!text(&reply).contains(agent));
            for op in ["start", "complete"] {
                let result = shards::mcp::errors::success(
                    &json!({
                        "id":"n-EXACT","title":"Linked snapshot","body":"read on the linked vault",
                        "path":"/tmp/linked/notes/n-EXACT.md",
                    }),
                    false,
                );
                let body =
                    json!({"op":op,"lease":lease,"id":job["id"],"result":result}).to_string();
                let call = message("POST", path, "hub", device, headers, body.as_bytes());
                assert_eq!(parsed(&exchange(&hub, &call).await)["ok"], true);
            }
            return;
        }
        panic!("no forwarded note resource read")
    };
    let (resource, ()) = tokio::join!(
        result(
            &hub,
            agent,
            "resources/read",
            json!({"uri":"shards://note/n-EXACT"})
        ),
        emulate_device,
    );
    assert!(resource.to_string().contains("read on the linked vault"));
    assert!(!resource.to_string().contains("/tmp/linked"));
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

#[tokio::test]
async fn memory_scopes_are_explicit_and_private_content_stays_with_its_actor() {
    let hub = start().await;
    let mut keys = Vec::new();
    for (actor, access) in [("alpha", "write"), ("beta", "write"), ("reader", "read")] {
        let reply = admin(
            &hub,
            "POST",
            "tokens",
            json!({"agent":actor,"spaces":["memories"],"access":access}),
            "",
        )
        .await;
        assert_eq!(reply.status, 201, "{}", text(&reply));
        keys.push(parsed(&reply)["token"].as_str().unwrap().to_string());
    }
    let [a, b, reader] = &keys[..] else {
        unreachable!()
    };
    let task_only = key(&hub, "tasker").await;
    for (token, count) in [(a, 6), (reader, 3), (&task_only, 0)] {
        let list = result(&hub, token, "tools/list", json!({})).await;
        assert_eq!(
            names(&list["tools"])
                .iter()
                .filter(|n| n.starts_with("shards_memory_"))
                .count(),
            count
        );
    }
    let private = succeeded(
        call(
            &hub,
            a,
            "shards_memory_new",
            json!({"title":"Private alpha","scope":"private","body":"confidential-token"}),
        )
        .await,
    );
    let id = json!({"target":private["id"]});
    let found = succeeded(call(&hub, a, "shards_memory_get", id.clone()).await);
    assert!(found.to_string().contains("confidential-token"));
    for token in [b, reader, &task_only] {
        let denied = refused(call(&hub, token, "shards_memory_get", id.clone()).await);
        assert!(!denied.to_string().contains("confidential-token"));
    }
    refused(
        call(
            &hub,
            b,
            "shards_memory_new",
            json!({"title":"B","supersedes":private["id"]}),
        )
        .await,
    );
    refused(call(&hub, reader, "shards_memory_new", json!({"title":"Denied"})).await);
    succeeded(
        call(
            &hub,
            a,
            "shards_memory_new",
            json!({"title":"Visible lesson","scope":"shared"}),
        )
        .await,
    );
    let list = succeeded(call(&hub, b, "shards_memory_list", json!({})).await).to_string();
    assert!(list.contains("Visible lesson"));
    assert!(!list.contains("Private alpha"));
}

#[tokio::test]
async fn memory_replacement_records_both_phases_and_never_recreates_on_retry() {
    let hub = start().await;
    let issued=admin(&hub,"POST","tokens",json!({"agent":"bot","spaces":["memories"],"allow":["memories:supersede"],"profile":"compact"}),"").await;
    let secret = parsed(&issued);
    let agent = secret["token"].as_str().unwrap();
    let old = succeeded(
        call(
            &hub,
            agent,
            "shards_memory_write",
            json!({"op":"create","title":"Old process"}),
        )
        .await,
    );
    let mut params = json!({"name":"shards_memory_write","arguments":{"op":"create","title":"New process","supersedes":old["id"]},"_meta":{"shards/requestId":"0123456789abcdef0123456789abcdef"}});
    let new = succeeded(result(&hub, agent, "tools/call", params.clone()).await);
    assert_eq!(new["link_status"], "completed");
    let hub = hub
        .restart(Options {
            real_keys: true,
            ..Options::default()
        })
        .await;
    let duplicate = refused(result(&hub, agent, "tools/call", params.clone()).await);
    assert_eq!(duplicate["kind"], "already_dispatched");
    assert_eq!(duplicate["id"], new["id"]);
    params["_meta"]["shards/outcome"] = true.into();
    let receipt = succeeded(result(&hub, agent, "tools/call", params).await);
    assert_eq!(receipt["outcome"], "completed");
    assert_eq!(receipt["id"], new["id"]);
    let prior = succeeded(
        call(
            &hub,
            agent,
            "shards_memory_query",
            json!({"op":"get","target":old["id"]}),
        )
        .await,
    );
    assert_eq!(prior["superseded_by"], new["id"]);
}

#[tokio::test]
async fn memory_replacement_recovers_the_created_id_after_either_commit() {
    for (interrupt_after, expected) in [(1, "created"), (2, "completed")] {
        let remaining = Arc::new(AtomicU8::new(0));
        let commits = remaining.clone();
        let hub = start_with(Arc::new(move |point| {
            if matches!(point, Point::AfterCommit)
                && commits.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    == Ok(1)
            {
                panic!("interrupted memory replacement");
            }
            Ok(())
        }))
        .await;
        let issued = admin(
            &hub,
            "POST",
            "tokens",
            json!({"agent":"bot","spaces":["memories"],"allow":["memories:supersede"],"profile":"compact"}),
            "",
        ).await;
        let issued = parsed(&issued);
        let token = issued["token"].as_str().unwrap();
        let old = succeeded(
            call(
                &hub,
                token,
                "shards_memory_write",
                json!({"op":"create","title":"Old process"}),
            )
            .await,
        );
        let mut params = json!({
            "name":"shards_memory_write",
            "arguments":{"op":"create","title":"New process","supersedes":old["id"]},
            "_meta":{"shards/requestId":"0123456789abcdef0123456789abcdef"}
        });
        remaining.store(interrupt_after, Ordering::SeqCst);
        let response = exchange(
            &hub,
            &request(token, "", &rpc("tools/call", params.clone())),
        )
        .await;
        let response = parsed(&response);
        assert!(
            response["error"].is_object() || response["result"]["isError"] == true,
            "{response}"
        );

        let hub = hub
            .restart(Options {
                real_keys: true,
                ..Options::default()
            })
            .await;
        let duplicate = refused(result(&hub, token, "tools/call", params.clone()).await);
        assert_eq!(duplicate["kind"], "already_dispatched");
        params["_meta"]["shards/outcome"] = true.into();
        let receipt = succeeded(result(&hub, token, "tools/call", params).await);
        assert_eq!(receipt["outcome"], expected);
        assert_eq!(receipt["id"], duplicate["id"]);
        assert_ne!(receipt["id"], old["id"]);
        let read = |id| {
            call(
                &hub,
                token,
                "shards_memory_query",
                json!({"op":"get","target":id}),
            )
        };
        let replacement = succeeded(read(&receipt["id"]).await);
        assert_eq!(replacement["title"], "New process");
        let prior = succeeded(read(&old["id"]).await);
        if expected == "completed" {
            assert_eq!(prior["superseded_by"], receipt["id"]);
        } else {
            assert!(prior["superseded_by"].is_null());
        }
        let db = rusqlite::Connection::open(hub.database()).unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM records WHERE memory = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 2);
    }
}

async fn memory_sync(hub: &TestHub, device: &str, mut body: Value) -> Value {
    body["epoch"] = Value::Null;
    if body.get("request").is_none() {
        body["request"] = Value::Null;
    }
    let bytes = message(
        "POST",
        "/sync/memories",
        "hub",
        device,
        "content-type: application/json\r\n",
        body.to_string().as_bytes(),
    );
    let reply = exchange(hub, &bytes).await;
    assert_eq!(reply.status, 200, "{}", text(&reply));
    parsed(&reply)
}

#[tokio::test]
async fn memory_forget_commits_its_receipt_and_tombstone_together() {
    let switch = Arc::new(AtomicU8::new(0));
    let phase = switch.clone();
    let hub = start_with(Arc::new(move |point| {
        match (phase.load(Ordering::SeqCst), point) {
            (1, Point::BeforeCommit) => Err(io::Error::other("interrupted before deletion commit")),
            (2, Point::AfterCommit) => panic!("lost deletion acknowledgment"),
            _ => Ok(()),
        }
    }))
    .await;
    let issue = |name| {
        admin(
            &hub,
            "POST",
            "tokens",
            json!({"agent":name,"spaces":["memories"],"allow":["memories:forget"],"profile":"compact"}),
            "",
        )
    };
    let owner = parsed(&issue("bot").await);
    let other = parsed(&issue("reader").await);
    let token = owner["token"].as_str().unwrap();
    let other = other["token"].as_str().unwrap();
    let device = admin(
        &hub,
        "POST",
        "tokens",
        json!({"device":"offline","memories":true}),
        "",
    )
    .await;
    let device = parsed(&device);
    let device = device["token"].as_str().unwrap();
    let created = succeeded(
        call(
            &hub,
            token,
            "shards_memory_write",
            json!({"op":"create","title":"Old lesson","body":"Body to remove"}),
        )
        .await,
    );
    let id = &created["id"];
    let before = memory_sync(&hub, device, json!({"since":0,"changes":[]})).await;
    let revision = before["rev"].as_u64().unwrap();
    let doc = before["records"][0]["text"].clone();

    let reference = "0123456789abcdef0123456789abcdef";
    let params = json!({
        "name":"shards_memory_forget",
        "arguments":{"target":id},
        "_meta":{"shards/requestId":reference}
    });
    let mut lookup = params.clone();
    lookup["_meta"]["shards/outcome"] = true.into();

    refused(result(&hub, other, "tools/call", params.clone()).await);
    switch.store(1, Ordering::SeqCst);
    refused(result(&hub, token, "tools/call", params.clone()).await);
    refused(result(&hub, token, "tools/call", lookup.clone()).await);
    assert_eq!(
        memory_sync(&hub, device, json!({"since":0,"changes":[]})).await,
        before
    );

    switch.store(2, Ordering::SeqCst);
    let response = exchange(
        &hub,
        &request(token, "", &rpc("tools/call", params.clone())),
    )
    .await;
    assert!(parsed(&response)["error"].is_object());
    let hub = hub
        .restart(Options {
            real_keys: true,
            ..Options::default()
        })
        .await;
    let duplicate = refused(result(&hub, token, "tools/call", params).await);
    assert_eq!(duplicate["kind"], "already_dispatched");
    let receipt = result(&hub, token, "tools/call", lookup.clone()).await;
    assert_eq!(
        receipt["structuredContent"],
        json!({"request_id":reference,"outcome":"completed"})
    );
    assert_eq!(
        succeeded(receipt),
        json!({"request_id":reference,"outcome":"completed"})
    );
    refused(result(&hub, other, "tools/call", lookup).await);
    let deleted = memory_sync(&hub, device, json!({"since":revision,"changes":[]})).await;
    assert_eq!(deleted["rev"], revision + 1);
    assert_eq!(
        deleted["records"],
        json!([{"key":id,"text":null,"rev":revision+1}])
    );
    let stale = memory_sync(
        &hub,
        device,
        json!({
            "since":revision,"request":"offline-rejoin",
            "changes":[{"key":id,"base":doc,"text":doc,"edited":"2026-12-23T10:00:00Z"}]
        }),
    )
    .await;
    assert_eq!(stale["results"][0]["status"], "merged");
    assert!(stale["records"][0]["text"].is_null());
    let gone = refused(
        call(
            &hub,
            token,
            "shards_memory_query",
            json!({"op":"get","target":id}),
        )
        .await,
    );
    assert!(!gone.to_string().contains("Body to remove"));

    let created = succeeded(
        call(
            &hub,
            token,
            "shards_memory_write",
            json!({"op":"create","title":"Another lesson"}),
        )
        .await,
    );
    let forgotten = call(
        &hub,
        token,
        "shards_memory_forget",
        json!({"target":created["id"]}),
    )
    .await;
    assert_eq!(
        forgotten["structuredContent"],
        json!({"id":created["id"],"deleted":true})
    );
    assert_eq!(
        forgotten["_meta"]["shards/requestId"]
            .as_str()
            .unwrap()
            .len(),
        32
    );
    assert_eq!(
        succeeded(forgotten),
        json!({"id":created["id"],"deleted":true})
    );
}
