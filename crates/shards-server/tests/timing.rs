//! How long agents wait on a vault of 5,000 tasks. The bound holds for the shipped build, so a
//! debug run skips it; the e2e check runs this with `--release`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io::Read;
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use serde_json::{json, Value};
use support::{exchange, message, parsed, text, Options, TestHub, SECRET};

const TASKS: usize = 5_000;
const BOUND: Duration = Duration::from_secs(2);

fn options() -> Options {
    Options {
        real_keys: true,
        ..Options::default()
    }
}

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value) -> Value {
    let body = body.to_string();
    let path = format!("/admin/{path}");
    let bytes = message(method, &path, "hub", SECRET, "", body.as_bytes());
    let reply = exchange(hub, &bytes).await;
    assert!(reply.status < 300, "{}", text(&reply));
    parsed(&reply)
}

/// Put open tasks on the volume, as a restored backup would. A hub takes them in when it starts.
fn seed(hub: &TestHub) {
    let open = hub.database().with_file_name("vault").join("tasks/open");
    std::fs::create_dir_all(&open).unwrap();
    for i in 0..TASKS {
        let id = format!("t-{}", 100_000 + i);
        let task = format!(
            "---\nid: {id}\ntype: task\ntitle: Seeded {i}\nstatus: open\npriority: normal\n\
             tags: []\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\n\
             Some text about task {i}.\n"
        );
        std::fs::write(open.join(format!("{id}.md")), task).unwrap();
    }
}

/// One tool call that asks for gzip: what the tool said, and how long the agent waited.
async fn call(hub: &TestHub, key: &str, name: &str, arguments: Value) -> (Value, Duration) {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": arguments}})
    .to_string();
    let more = "content-type: application/json\r\n\
                accept: application/json, text/event-stream\r\naccept-encoding: gzip\r\n";
    let request = message("POST", "/mcp", "hub", key, more, body.as_bytes());

    let started = Instant::now();
    let mut reply = exchange(hub, &request).await;
    if reply.header("content-encoding") == Some("gzip") {
        let mut plain = Vec::new();
        GzDecoder::new(reply.bytes.as_slice())
            .read_to_end(&mut plain)
            .unwrap();
        reply.bytes = plain;
    }
    let took = started.elapsed();

    assert_eq!(reply.status, 200, "{name}: {}", text(&reply));
    let result = parsed(&reply)["result"].take();
    assert!(result.is_object(), "{name}: {}", text(&reply));
    assert_ne!(result["isError"], json!(true), "{name}: {result}");
    let said = result["content"][0]["text"].as_str().unwrap();
    (serde_json::from_str(said).unwrap(), took)
}

#[tokio::test]
#[cfg_attr(debug_assertions, ignore = "the bound holds for a release build")]
async fn a_vault_of_5000_tasks_answers_within_two_seconds() {
    let hub = TestHub::start_with(options()).await;
    let settings = json!({"owner": "me", "timezone": "Europe/Berlin"});
    admin(&hub, "PUT", "vault", settings).await;
    let grant = json!({"agent": "claude", "spaces": ["tasks"], "access": "write", "days": 1});
    let key = admin(&hub, "POST", "tokens", grant).await["token"]
        .as_str()
        .unwrap()
        .to_string();
    seed(&hub);
    let hub = hub.restart(options()).await;
    let new = json!({"title": "One more"});
    let (task, _) = call(&hub, &key, "shards_task_new", new).await;

    let calls = [
        ("shards_task_list", json!({"limit": 20})),
        ("shards_task_next", json!({})),
        ("shards_task_get", json!({"id": task["id"]})),
        (
            "shards_task_append",
            json!({"task_id": task["id"], "text": "note"}),
        ),
        ("shards_task_new", json!({"title": "Another"})),
        ("shards_search", json!({"query": "seeded"})),
        ("shards_task_get", json!({"id": "t-104999"})),
    ];
    let mut slow = Vec::new();
    for (name, arguments) in calls {
        let (_, took) = call(&hub, &key, name, arguments).await;
        println!("{name}: {took:?}");
        if took >= BOUND {
            slow.push((name, took));
        }
    }
    assert!(slow.is_empty(), "over {BOUND:?}: {slow:?}");
}
