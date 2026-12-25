//! The request contract `services/shards-hub` relies on, run natively.
#![allow(clippy::unwrap_used, clippy::panic)]

use serde_json::{json, Value};

struct Hub(tempfile::TempDir);

impl Hub {
    fn new() -> Hub {
        let dir = tempfile::tempdir().unwrap();
        let config = format!(
            "[core]\nvault_path = {:?}\ntimezone = \"Europe/Berlin\"\n[tasks]\ncollections = [\"owner\", \"claude\", \"codex\"]\n",
            dir.path().join("vault")
        );
        std::fs::write(dir.path().join("config.toml"), config).unwrap();
        Hub(dir)
    }

    fn send(&self, request: &Value) -> Value {
        let out = assert_cmd::Command::cargo_bin("shards-hub")
            .unwrap()
            .env_clear()
            .env("SHARDS_CONFIG_PATH", self.0.path().join("config.toml"))
            .env("SHARDS_TRASH", "vault")
            .write_stdin(request.to_string())
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn call(&self, actor: &str, tool: &str, args: Value) -> Value {
        self.send(&json!({"op":"call","principal":principal(actor),"tool":tool,"args":args}))
    }
}

fn principal(actor: &str) -> Value {
    json!({"actor": actor, "scopes": ["tasks:write"], "members": [
        {"id":"owner","kind":"human","sponsor":null},
        {"id":"claude","kind":"agent","sponsor":"owner"},
        {"id":"codex","kind":"agent","sponsor":"owner"},
    ]})
}

#[test]
fn describe_lists_only_tools_in_scope_and_explains_the_workflow() {
    let reply = Hub::new().send(&json!({"op":"describe","principal":principal("claude")}));
    let names: Vec<&str> = reply["ok"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"shards_task_claim"));
    assert!(!names.contains(&"shards_note_new"));
    assert!(names.iter().all(|n| !n.starts_with("host_")));
    let text = reply["ok"]["instructions"].as_str().unwrap();
    assert!(text.contains("shards_task_claim") && text.contains("'claude'"));
}

#[test]
fn a_second_agent_is_told_who_holds_the_task() {
    let hub = Hub::new();
    let made = hub.call("claude", "shards_task_new", json!({"title":"Ship it"}));
    let id = made["ok"]["structuredContent"]["id"].clone();
    let claim = |actor| hub.call(actor, "shards_task_claim", json!({ "task_id": id }));
    assert!(claim("claude")["ok"].get("isError").is_none());
    let lost = claim("codex");
    assert_eq!(lost["ok"]["isError"], true);
    let text = lost["ok"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("claim_conflict") && text.contains("claude"),
        "{text}"
    );
}

#[test]
fn an_undeclared_actor_or_malformed_request_never_reaches_a_tool() {
    let hub = Hub::new();
    let reply = hub.call("mallory", "shards_task_list", json!({}));
    assert_eq!(reply, json!({"error": "remote access denied"}));
    let reply = hub.send(&json!({"op":"call","tool":"shards_task_list","args":{}}));
    assert!(reply["error"]
        .as_str()
        .unwrap()
        .contains("invalid hub request"));
}

#[test]
fn a_device_syncs_changes_that_an_agent_then_sees() {
    let hub = Hub::new();
    let text =
        "---\nid: t-ABCD1234\ntype: task\ntitle: From the laptop\ncreated: 2026-01-01T00:00:00Z\n\
                updated: 2026-01-01T00:00:00Z\nstatus: open\n---\n\nbody\n";
    let reply = hub.send(&json!({"op":"sync","changes":[
        {"key":"t-ABCD1234","base":null,"text":text,"edited":"2026-01-01T00:00:00Z"},
        {"key":"todoist/x","base":null,"text":"{}","edited":"2026-01-01T00:00:00Z"},
    ]}));
    let results = &reply["ok"]["results"];
    // The hub adds the managed line, so what it keeps is not what was sent.
    assert_eq!(results[0], json!({"key":"t-ABCD1234","status":"merged"}));
    assert_eq!(results[1]["status"], "invalid");
    let got = hub.call("claude", "shards_task_get", json!({"id":"t-ABCD1234"}));
    assert!(
        got["ok"].to_string().contains("From the laptop") && got["ok"].get("isError").is_none(),
        "{got}"
    );
}
