//! The desktop reads tasks through `Host::call("shards_task_list" | "shards_task_get")`. The host
//! adds the derived `source` and `sync_state` fields there; the agent MCP table stays as it is.
//!
//! Vaults are built from files and base snapshots, so no test touches a token, a keychain or
//! the network.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use serde_json::{json, Value};
use shards::config::load_config;
use shards::mcp::tools::Server;
use shards::todoist::store::snapshot_at;
use shards_host::Host;

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
    host: Host,
}

fn fixture(todoist: Option<&str>) -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    let config = dir.path().join("config.toml");
    let mut text = format!(
        "[core]\nvault_path = \"{}\"\nagent = \"lennard\"\n",
        root.display()
    );
    if let Some(body) = todoist {
        text.push_str(&format!("\n[todoist]\n{body}\n"));
    }
    std::fs::write(&config, text).unwrap();
    let host = Host::new(Some(config.clone()), Some(root.clone()));
    Fx {
        _dir: dir,
        root,
        config,
        host,
    }
}

impl Fx {
    fn call(&self, tool: &str, args: Value) -> Value {
        self.host
            .call(tool, &args)
            .unwrap_or_else(|e| panic!("{tool}: {e:?}"))["value"]
            .clone()
    }

    fn new_task(&self, title: &str) -> String {
        self.call("shards_task_new", json!({ "title": title }))["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn file(&self, id: &str) -> PathBuf {
        let path = self.root.join("tasks/open").join(format!("{id}.md"));
        assert!(path.is_file(), "{}", path.display());
        path
    }

    fn link(&self, id: &str, todoist_id: &str, project: &str) {
        let path = self.file(id);
        let text = std::fs::read_to_string(&path).unwrap();
        let (head, rest) = text.split_once("\n---\n").unwrap();
        std::fs::write(
            &path,
            format!(
                "{head}\ntodoist_id: \"{todoist_id}\"\ntodoist_project: \"{project}\"\n---\n{rest}"
            ),
        )
        .unwrap();
    }

    /// Store the base the last sync would have left for the file as it stands now.
    fn settle(&self, id: &str, todoist_id: &str) {
        let cfg = load_config(Some(&self.config), None).unwrap();
        let snapshot = snapshot_at(&cfg, &self.file(id)).unwrap();
        let dir = self.root.join(".shards/todoist");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{todoist_id}.json")),
            json!({"snapshot": snapshot, "recur": null, "remote_updated": null}).to_string(),
        )
        .unwrap();
    }

    fn linked(&self, title: &str, todoist_id: &str, project: &str) -> String {
        let id = self.new_task(title);
        self.link(&id, todoist_id, project);
        self.settle(&id, todoist_id);
        id
    }

    fn list(&self) -> Vec<Value> {
        let out = self
            .host
            .call("shards_task_list", &json!({"limit": -1}))
            .unwrap();
        assert_eq!(out["list"], json!(true));
        out["value"].as_array().unwrap().clone()
    }
}

fn row<'a>(rows: &'a [Value], id: &str) -> &'a Value {
    rows.iter().find(|r| r["id"] == json!(id)).unwrap()
}

#[test]
fn list_marks_a_local_task_local_with_a_null_state() {
    let fx = fixture(Some("projects = [\"Work\"]"));
    let id = fx.new_task("Plain");
    let rows = fx.list();
    assert_eq!(row(&rows, &id)["source"], "local");
    assert_eq!(row(&rows, &id)["sync_state"], Value::Null);
}

#[test]
fn list_marks_every_source_and_sync_state() {
    let fx = fixture(Some("projects = [\"Work\"]"));
    let synced = fx.linked("Synced", "101", "Work");
    let pending = fx.linked("Pending", "102", "Work");
    let readonly = fx.linked("Read only", "103", "Someday");
    let diverged = fx.linked("Diverged", "104", "Someday");
    let conflict = fx.linked("Conflict", "105", "Work");
    fx.call(
        "shards_task_update",
        json!({"task_id": pending, "title": "Pending, edited"}),
    );
    fx.call(
        "shards_task_update",
        json!({"task_id": diverged, "title": "Diverged, edited"}),
    );
    let dir = fx.root.join("tasks/.conflicts");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{conflict}.2026-11-29T10-00-00Z.md")),
        "---\nid: x\n---\n",
    )
    .unwrap();

    let rows = fx.list();
    let pair = |id: &str| {
        (
            row(&rows, id)["source"].clone(),
            row(&rows, id)["sync_state"].clone(),
        )
    };
    assert_eq!(pair(&synced), (json!("todoist"), json!("synced")));
    assert_eq!(pair(&pending), (json!("todoist"), json!("pending")));
    assert_eq!(
        pair(&readonly),
        (json!("todoist_readonly"), json!("synced"))
    );
    assert_eq!(
        pair(&diverged),
        (json!("todoist_readonly"), json!("diverged"))
    );
    assert_eq!(pair(&conflict), (json!("todoist"), json!("conflict")));
}

#[test]
fn get_carries_the_same_two_fields() {
    let fx = fixture(Some("projects = [\"Work\"]"));
    let id = fx.linked("Ship it", "101", "Work");
    let got = fx.call("shards_task_get", json!({"id": id}));
    assert_eq!(got["source"], "todoist");
    assert_eq!(got["sync_state"], "synced");
    fx.call(
        "shards_task_update",
        json!({"task_id": id, "title": "Ship it now"}),
    );
    assert_eq!(
        fx.call("shards_task_get", json!({"id": id}))["sync_state"],
        "pending"
    );
}

#[test]
fn a_broken_base_reads_unknown_and_the_list_still_answers() {
    let fx = fixture(Some("projects = [\"Work\"]"));
    let id = fx.new_task("Linked, never synced");
    fx.link(&id, "106", "Work");
    std::fs::create_dir_all(fx.root.join(".shards/todoist")).unwrap();
    std::fs::write(fx.root.join(".shards/todoist/106.json"), "{ truncated").unwrap();
    let plain = fx.new_task("Plain");
    let rows = fx.list();
    assert_eq!(row(&rows, &id)["sync_state"], "unknown");
    assert_eq!(row(&rows, &plain)["source"], "local");
}

#[test]
fn a_vault_with_no_todoist_section_lists_linked_tasks_as_read_only() {
    let fx = fixture(None);
    let id = fx.linked("Ship it", "101", "Work");
    let rows = fx.list();
    assert_eq!(row(&rows, &id)["source"], "todoist_readonly");
}

#[test]
fn the_agent_tool_surface_does_not_carry_the_fields() {
    let fx = fixture(Some("projects = [\"Work\"]"));
    let id = fx.linked("Ship it", "101", "Work");
    let server = Server::new(Some(fx.config.clone()), None);
    let list = server
        .call("shards_task_list", &json!({"limit": -1}))
        .unwrap();
    let rows = list.value.as_array().unwrap();
    assert!(rows
        .iter()
        .all(|r| r.get("source").is_none() && r.get("sync_state").is_none()));
    let got = server.call("shards_task_get", &json!({"id": id})).unwrap();
    assert!(got.value.get("source").is_none() && got.value.get("sync_state").is_none());
}
