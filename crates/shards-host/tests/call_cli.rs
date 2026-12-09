//! `Host::call_cli`, the `shape=cli` rendering a forwarded CLI verb gets: decode refusals,
//! config failures, domain failures with their exit status, and the captured bytes of a verb
//! that ran as the caller's identity. Vault and config are always explicit.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use serde_json::{json, Value};
use shards_host::{CliFailure, Host};

struct Vault {
    _dir: tempfile::TempDir,
    host: Host,
}

fn vault() -> Vault {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    let cfg = dir.path().join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            "[core]\nvault_path = \"{}\"\nagent = \"spawner\"\nme = \"operator\"\n\n\
             [tasks]\ncollections = []\n",
            root.display()
        ),
    )
    .unwrap();
    let host = Host::new(Some(cfg), Some(root));
    Vault { _dir: dir, host }
}

impl Vault {
    fn ok(&self, tool: &str, args: Value, actor: Option<&str>) -> Value {
        self.host
            .call_cli(tool, &args, actor)
            .unwrap_or_else(|e| panic!("{tool} failed: {e:?}"))
    }

    fn fail(&self, tool: &str, args: Value) -> (Value, i32) {
        match self.host.call_cli(tool, &args, Some("alice")) {
            Err(CliFailure { envelope, code }) => (serde_json::from_str(&envelope).unwrap(), code),
            Ok(v) => panic!("{tool} succeeded: {v}"),
        }
    }
}

#[test]
fn a_verb_answers_the_bytes_the_linked_cli_prints() {
    let v = vault();
    let reply = v.ok("shards_task_list", json!({}), Some("alice"));
    assert_eq!(reply["shape"], "cli");
    assert_eq!(reply["exit"], 0);
    assert_eq!(reply["stdout"], "{\"tasks\":[],\"total\":0}\n");
    assert_eq!(reply["stderr"], "");
    assert_eq!(reply["value"], json!({"tasks": [], "total": 0}));
    assert_eq!(reply["list"], false);
}

#[test]
fn a_write_acts_as_the_actor_and_is_never_annotated() {
    let v = vault();
    let made = v.ok("shards_task_new", json!({"title": "Mine"}), Some("alice"));
    let id = made["value"]["id"].as_str().unwrap();
    let got = v.ok("shards_task_get", json!({"id": id}), None);
    let task = &got["value"];
    assert_eq!(task["owner"], "alice", "{task}");
    assert_eq!(task["created_by"], "alice", "{task}");
    let stdout = got["stdout"].as_str().unwrap();
    for desktop_only in ["\"source\"", "\"sync_state\""] {
        assert!(!stdout.contains(desktop_only), "{stdout}");
    }
    for wrong in ["spawner", "operator"] {
        assert!(!stdout.contains(wrong), "{wrong} acted: {stdout}");
    }
}

#[test]
fn a_domain_failure_keeps_its_envelope_and_exit_status() {
    let v = vault();
    let (envelope, code) = v.fail("shards_task_get", json!({"id": "t-missing"}));
    assert_eq!(code, 3);
    assert_eq!(envelope["kind"], "not_found", "{envelope}");
    assert_eq!(envelope["task_id"], "t-missing");
}

#[test]
fn arguments_the_cli_shape_cannot_express_are_refused_before_dispatch() {
    let v = vault();
    let cases = [
        ("shards_memory_supersede", json!({}), "no CLI shape"),
        ("shards_task_get", json!({}), "missing parameter 'id'"),
        (
            "shards_task_get",
            json!({"id": "t-1", "full": true}),
            "unknown parameter 'full'",
        ),
        (
            "shards_task_list",
            json!({"limit": "ten"}),
            "must be an integer",
        ),
        ("shards_task_list", json!([1]), "must be a JSON object"),
    ];
    for (tool, args, why) in cases {
        let (envelope, code) = v.fail(tool, args);
        assert_eq!(code, 2, "{tool}: {envelope}");
        assert_eq!(envelope["kind"], "validation", "{tool}: {envelope}");
        let message = envelope["message"].as_str().unwrap();
        assert!(message.contains(why), "{tool}: {message}");
    }
}

#[test]
fn a_config_that_does_not_load_is_a_per_call_failure() {
    let dir = tempfile::tempdir().unwrap();
    let missing: PathBuf = dir.path().join("nope.toml");
    let host = Host::new(Some(missing), None);
    match host.call_cli("shards_task_list", &json!({}), Some("alice")) {
        Err(CliFailure { envelope, code }) => {
            let envelope: Value = serde_json::from_str(&envelope).unwrap();
            assert!(envelope["kind"].as_str().is_some(), "{envelope}");
            assert_ne!(code, 0);
        }
        Ok(v) => panic!("a missing config answered {v}"),
    }
}
