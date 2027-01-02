//! Every `host_*` tool against a throwaway vault. The vault and config are always passed
//! explicitly, so no test can touch a real `~/.shards` vault or follow `$SHARDS_VAULT`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use shards_host::{CallError, Host, HOST_TOOLS};

struct Vault {
    _dir: tempfile::TempDir,
    root: PathBuf,
    cfg: PathBuf,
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
            r##"[core]
vault_path = "{}"
agent = "lennard"
me = "lennard"

[tasks]
collections = ["lennard", "claude-code", "ops-agent", "maya"]

[[members]]
id = "lennard"
kind = "human"
name = "Lennard"
color = "#7c3aed"

[[members]]
id = "claude-code"
kind = "agent"
name = "Claude Code"
"##,
            root.display()
        ),
    )
    .unwrap();
    let host = Host::new(Some(cfg.clone()), Some(root.clone()));
    Vault {
        _dir: dir,
        root,
        cfg,
        host,
    }
}

impl Vault {
    fn ok(&self, tool: &str, args: Value) -> Value {
        match self.host.call(tool, &args) {
            Ok(v) => v,
            Err(e) => panic!("{tool} failed: {e:?}"),
        }
    }

    fn value(&self, tool: &str, args: Value) -> Value {
        self.ok(tool, args)["value"].clone()
    }

    /// The parsed core error envelope of a failing call.
    fn err(&self, tool: &str, args: Value) -> Value {
        match self.host.call(tool, &args) {
            Ok(v) => panic!("{tool} unexpectedly succeeded: {v}"),
            Err(CallError::Domain { message }) => serde_json::from_str(&message).unwrap(),
            Err(other) => panic!("{tool}: unexpected error kind {other:?}"),
        }
    }

    fn task(&self, title: &str, extra: Value) -> String {
        let mut args = json!({ "title": title });
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        self.value("shards_task_new", args)["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn abs(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn every_host_result_is_wrapped_like_the_agent_tools() {
    let v = vault();
    let health = v.ok("shards_health", json!({}));
    assert!(health.get("value").is_some() && health.get("list").is_some());
    let status = v.ok("host_status", json!({}));
    assert_eq!(status["list"], json!(false));
    let members = v.ok("host_members", json!({}));
    assert_eq!(members["list"], json!(true));
    assert!(HOST_TOOLS.contains(&"host_hub_status"));
}

#[test]
fn remote_server_actions_are_scoped_to_the_reviewed_vault_and_target() {
    let v = vault();
    let status = v.value("host_hub_status", json!({}));
    assert_eq!(status["vault"], json!(v.root));
    assert_eq!(status["owner"], "lennard");
    assert_eq!(status["linked"], false);
    assert_eq!(status["todoist_configured"], false);

    let link = json!({
        "vault": v.root, "url": "https://example.invalid", "device": "laptop",
        "expected_owner": "lennard", "admin_secret": "fixture-only", "todoist_configured": true,
    });
    let err = v.err("host_hub_link", link);
    assert!(err["message"]
        .to_string()
        .contains("Todoist settings changed"));

    let mut config = read(&v.cfg);
    config.push_str("\n[sync]\nhub = \"https://example.invalid\"\ndevice = \"laptop\"\n");
    std::fs::write(&v.cfg, config).unwrap();
    assert_eq!(v.value("host_hub_status", json!({}))["linked"], true);
    let err = v.err(
        "host_hub_sync_now",
        json!({
            "vault": v.root.join("different"), "url": "https://example.invalid",
        }),
    );
    assert!(err["message"].to_string().contains("active vault changed"));
    let err = v.err(
        "host_hub_token_revoke",
        json!({
            "vault": v.root, "url": "https://other.invalid", "id": "test",
            "admin_secret": "fixture-only",
        }),
    );
    let message = err.to_string();
    assert!(message.contains("linked server changed"));
    assert!(!message.contains("fixture-only"));
}

#[test]
fn checking_an_unlinked_server_sends_no_authorization_header() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            request.push_str(&line);
        }
        assert!(request.starts_with("GET /health "));
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    let v = vault();
    assert_eq!(
        v.value("host_hub_check", json!({"url": url})),
        json!({"health": "healthy", "authorization": "unknown"})
    );
    server.join().unwrap();
}

fn token_server(
    replies: Vec<(&'static str, u16, &'static str)>,
) -> (String, std::thread::JoinHandle<()>) {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let serve = std::thread::spawn(move || {
        for (request, status, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            assert_eq!(first.trim_end(), format!("{request} HTTP/1.1"));
            let mut size = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        size = value.trim().parse().unwrap();
                    }
                }
            }
            reader.read_exact(&mut vec![0; size]).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} fixture\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (url, serve)
}

#[test]
fn remote_server_uses_the_hubs_creation_time_for_issued_tokens() {
    let (url, server) = token_server(vec![
        (
            "POST /admin/tokens",
            201,
            r#"{"id":"agent-key","token":"fixture-token","created":1798630000000}"#,
        ),
        (
            "POST /admin/tokens",
            201,
            r#"{"id":"old-key","token":"fixture-token"}"#,
        ),
    ]);
    let v = vault();
    let config = format!(
        "{}\n[sync]\nhub = \"{url}\"\ndevice = \"laptop\"\n",
        read(&v.cfg)
    );
    std::fs::write(&v.cfg, config).unwrap();
    let args = json!({
        "vault": v.root, "url": url, "agent": "reader", "days": 90, "admin_secret": "fixture-only",
    });
    let issued = v.value("host_hub_token_create", args.clone());
    assert_eq!(issued["created"], 1_798_630_000_000_i64);
    let older = v.value("host_hub_token_create", args);
    assert_eq!(older["created"], Value::Null);
    server.join().unwrap();
}

#[test]
fn an_incomplete_agent_row_cannot_result_in_a_successful_token_list() {
    let (url, server) = token_server(vec![(
        "GET /admin/tokens",
        200,
        r#"[{"id":"device-key","device":"laptop"},{"agent":"reader","scopes":["tasks:read"]}]"#,
    )]);
    let v = vault();
    std::fs::write(
        &v.cfg,
        format!("{}\n[sync]\nhub = \"{url}\"\n", read(&v.cfg)),
    )
    .unwrap();
    let error = v.err(
        "host_hub_token_list",
        json!({"url":url,"admin_secret":"fixture-only"}),
    );
    assert!(error["message"].to_string().contains("invalid token list"));
    server.join().unwrap();
}

#[test]
fn remote_server_revokes_agent_tokens_only() {
    let list = r#"[{"id":"device-key","device":"laptop"},{"id":"agent-key","agent":"reader"}]"#;
    let (url, server) = token_server(vec![
        ("GET /admin/tokens", 200, list),
        ("GET /admin/tokens", 200, list),
        ("DELETE /admin/tokens/agent-key", 204, ""),
    ]);
    let v = vault();
    let config = format!(
        "{}\n[sync]\nhub = \"{url}\"\ndevice = \"laptop\"\n",
        read(&v.cfg)
    );
    std::fs::write(&v.cfg, config).unwrap();
    let args = |id| {
        json!({
            "vault": v.root, "url": url, "id": id, "admin_secret": "fixture-only",
        })
    };
    let refused = v.err("host_hub_token_revoke", args("device-key"));
    assert!(refused["message"]
        .as_str()
        .unwrap()
        .contains("only revoke an agent token"));
    assert_eq!(
        v.value("host_hub_token_revoke", args("agent-key")),
        json!({"revoked": "agent-key"})
    );
    server.join().unwrap();
}

#[test]
fn uncertain_token_issuance_requires_reconciliation_without_leaking_reply_body() {
    use shards::sync::client::Client;
    use std::time::Duration;

    let (url, server) = token_server(vec![
        (
            "POST /admin/tokens",
            201,
            "malformed fixture-secret response",
        ),
        ("POST /admin/tokens", 201, r#"{"id":"agent-key"}"#),
        ("POST /admin/tokens", 503, r#"{"message":"fixture-secret"}"#),
        ("POST /admin/tokens", 400, r#"{"message":"fixture-secret"}"#),
        (
            "POST /admin/tokens",
            201,
            r#"{"id":"agent-key","token":"fixture-secret"}"#,
        ),
    ]);
    let client = Client::new(&url, "fixture-admin", Duration::from_secs(5));
    let request = json!({"agent": "reader"});
    for expected in [
        "outcome_unknown",
        "outcome_unknown",
        "outcome_unknown",
        "hub_error",
    ] {
        let err = client.create_token(&request).unwrap_err();
        assert_eq!(err.kind(), expected);
        assert_eq!(
            err.code(),
            if expected == "outcome_unknown" { 1 } else { 2 }
        );
        assert!(!err.to_string().contains("fixture-secret"));
        assert!(!err.to_string().contains("fixture-admin"));
    }
    assert_eq!(
        client.create_token(&request).unwrap()["token"],
        "fixture-secret"
    );
    server.join().unwrap();
}

#[test]
fn an_ambiguous_revocation_requires_reconciliation() {
    use shards::sync::client::Client;
    use std::time::Duration;

    let (url, server) = token_server(vec![
        ("DELETE /admin/tokens/agent-key", 502, "fixture-secret"),
        (
            "GET /admin/tokens",
            200,
            r#"[{"id":"agent-key","agent":"reader","revoked":123}]"#,
        ),
    ]);
    let client = Client::new(&url, "fixture-admin", Duration::from_secs(5));
    let error = client.revoke_token("agent-key").unwrap_err();
    assert_eq!((error.kind(), error.code()), ("outcome_unknown", 1));
    assert!(!error.to_string().contains("fixture-secret"));
    assert_eq!(client.list_tokens().unwrap()[0]["revoked"], 123);
    server.join().unwrap();
}

#[test]
fn an_ambiguous_todoist_credential_save_requires_reconciliation() {
    use shards::sync::client::Client;
    use std::time::Duration;

    let (url, server) = token_server(vec![
        (
            "PUT /admin/todoist/credential",
            200,
            "malformed fixture-secret response",
        ),
        (
            "PUT /admin/todoist/credential",
            503,
            r#"{"message":"fixture-secret"}"#,
        ),
        (
            "PUT /admin/todoist/credential",
            422,
            r#"{"message":"fixture-secret"}"#,
        ),
        (
            "GET /admin/todoist/credential",
            200,
            r#"{"present":true,"source":"managed","writable":true}"#,
        ),
    ]);
    let client = Client::new(&url, "fixture-admin", Duration::from_secs(5));
    for (kind, code) in [
        ("outcome_unknown", 1),
        ("outcome_unknown", 1),
        ("hub_error", 2),
    ] {
        let error = client
            .set_todoist_credential("fixture-secret", false)
            .err()
            .unwrap();
        assert_eq!((error.kind(), error.code()), (kind, code));
        assert!(!error.to_string().contains("fixture-secret"));
    }
    assert!(client.todoist_credential().unwrap().present);
    server.join().unwrap();
}

#[test]
fn unknown_host_tool_is_a_domain_error() {
    let v = vault();
    let env = v.err("host_nope", json!({}));
    assert_eq!(env["message"], json!("unknown tool: 'host_nope'"));
}

#[test]
fn task_delete_returns_the_exact_bytes_and_restore_round_trips() {
    let v = vault();
    let id = v.task(
        "Ship it",
        json!({ "body": "see [[nothing]]", "priority": "urgent" }),
    );
    let path = v.abs(&format!("tasks/open/{id}.md"));
    let before = read(&path);

    let del = v.value("host_task_delete", json!({ "id": id }));
    assert_eq!(del["id"], json!(id));
    assert_eq!(del["path"], json!(format!("tasks/open/{id}.md")));
    assert_eq!(del["content"], json!(before));
    assert!(!path.exists());
    assert_eq!(
        v.err("shards_task_get", json!({ "id": id }))["kind"],
        json!("not_found")
    );

    let restored = v.value(
        "host_restore",
        json!({ "path": del["path"], "content": del["content"] }),
    );
    assert_eq!(restored["path"], del["path"]);
    assert_eq!(read(&path), before, "restore writes the same bytes back");
    let got = v.value("shards_task_get", json!({ "id": id }));
    assert_eq!(got["title"], json!("Ship it"));
}

/// desktop-app/31 test scenario 4: Undo restores the bytes and leaves the Trash copy behind;
/// a later restore of that copy from the Trash puts two files with one id in the vault. The
/// next `host_status` names the duplicate id and both files instead of hiding one.
#[test]
fn undo_then_a_restore_from_the_trash_is_reported_as_a_duplicate_id() {
    let v = vault();
    let id = v.task("Ship it", json!({ "body": "recoverable" }));
    let path = format!("tasks/open/{id}.md");

    // Delete to the OS Trash, then Undo: the app restores the exact bytes, and the copy in
    // the Trash is now stale (the delete toast says so).
    let del = v.value("host_task_delete", json!({ "id": id }));
    v.value(
        "host_restore",
        json!({ "path": del["path"], "content": del["content"] }),
    );

    // The operator later puts that stale Trash copy back beside the restored file.
    let stale = format!("tasks/open/{id} (restored from Trash).md");
    std::fs::write(v.abs(&stale), del["content"].as_str().unwrap()).unwrap();

    let status = v.value("host_status", json!({}));
    let duplicates = status["duplicate_ids"]
        .as_array()
        .unwrap_or_else(|| panic!("host_status must report duplicate_ids, got {status}"));
    assert_eq!(
        duplicates.len(),
        1,
        "one id is duplicated, and it is named: {duplicates:?}"
    );
    assert_eq!(duplicates[0]["id"], json!(id));
    let mut paths: Vec<&str> = duplicates[0]["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    paths.sort();
    let mut expected = vec![path.as_str(), stale.as_str()];
    expected.sort();
    assert_eq!(paths, expected, "both files are named, neither is hidden");
}

#[test]
fn note_memory_and_scratch_deletes_round_trip() {
    let v = vault();
    let note = v.value(
        "shards_note_new",
        json!({ "title": "Design doc", "body": "hello" }),
    );
    let nid = note["id"].as_str().unwrap().to_string();
    let del = v.value("host_note_delete", json!({ "id": nid }));
    assert_eq!(del["id"], json!(nid));
    assert!(del["content"].as_str().unwrap().contains("hello"));
    v.value(
        "host_restore",
        json!({ "path": del["path"], "content": del["content"] }),
    );
    assert_eq!(
        v.value("shards_note_get", json!({ "id": nid }))["body"],
        json!("hello")
    );

    let mem = v.value(
        "shards_memory_new",
        json!({ "title": "Prefers dark mode", "body": "always", "owner": "claude-code" }),
    );
    let mid = mem["id"].as_str().unwrap().to_string();
    let del = v.value("host_memory_forget", json!({ "id": mid }));
    assert_eq!(del["id"], json!(mid));
    assert!(del["path"].as_str().unwrap().starts_with("memories/"));
    v.value(
        "host_restore",
        json!({ "path": del["path"], "content": del["content"] }),
    );
    assert_eq!(
        v.value("shards_memory_get", json!({ "target": mid }))["id"],
        json!(mid)
    );

    v.value(
        "shards_scratch_set",
        json!({ "name": "Plan", "body": "step 1", "agent": "ops-agent" }),
    );
    let del = v.value(
        "host_scratch_clear",
        json!({ "name": "Plan", "agent": "ops-agent" }),
    );
    assert_eq!(del["id"], json!("plan"));
    assert_eq!(del["agent"], json!("ops-agent"));
    assert_eq!(del["path"], json!("scratch/ops-agent/plan.md"));
    assert!(!v.abs("scratch/ops-agent/plan.md").exists());
    v.value(
        "host_restore",
        json!({ "path": del["path"], "content": del["content"] }),
    );
    let back = v.value(
        "shards_scratch_get",
        json!({ "name": "plan", "agent": "ops-agent" }),
    );
    assert_eq!(back["body"], json!("step 1"));
}

#[test]
fn scratch_clear_defaults_to_me() {
    let v = vault();
    v.value(
        "shards_scratch_set",
        json!({ "name": "mine", "body": "x", "agent": "lennard" }),
    );
    let del = v.value("host_scratch_clear", json!({ "name": "mine" }));
    assert_eq!(del["agent"], json!("lennard"));
    assert_eq!(del["path"], json!("scratch/lennard/mine.md"));
}

#[test]
fn delete_of_a_missing_entity_is_not_found() {
    let v = vault();
    assert_eq!(
        v.err("host_task_delete", json!({ "id": "t-NOPE" }))["kind"],
        json!("not_found")
    );
    assert_eq!(
        v.err("host_note_delete", json!({ "id": "n-NOPE" }))["kind"],
        json!("not_found")
    );
    assert_eq!(
        v.err("host_task_delete", json!({}))["kind"],
        json!("validation")
    );
}

#[test]
fn restore_refuses_to_overwrite() {
    let v = vault();
    let id = v.task("Keep me", json!({}));
    let rel = format!("tasks/open/{id}.md");
    let before = read(&v.abs(&rel));
    let env = v.err(
        "host_restore",
        json!({ "path": rel, "content": format!("---\nid: {id}\n---\n") }),
    );
    assert_eq!(env["kind"], json!("validation"));
    assert!(env["message"]
        .as_str()
        .unwrap()
        .starts_with("refusing to overwrite"));
    assert_eq!(read(&v.abs(&rel)), before);
}

#[test]
fn restore_refuses_every_path_escape() {
    let v = vault();
    let outside = v.root.parent().unwrap().join("escaped.md");
    for bad in [
        "../escaped.md".to_string(),
        "tasks/../../escaped.md".to_string(),
        outside.display().to_string(),
        "/etc/shards-escape.md".to_string(),
        "tasks/open/.hidden.md".to_string(),
        "tasks/.locks/t-X.md".to_string(),
        "./tasks/open/t-X.md".to_string(),
        "outside-any-space.md".to_string(),
    ] {
        let env = v.err("host_restore", json!({ "path": bad, "content": "x" }));
        assert_eq!(env["kind"], json!("validation"), "{bad}: {env}");
    }
    assert!(!outside.exists());
    let env = v.err(
        "host_restore",
        json!({ "path": "notes/x.txt", "content": "x" }),
    );
    assert!(env["message"].as_str().unwrap().contains("Markdown"));
    assert_eq!(
        v.err("host_restore", json!({ "path": "notes/x.md" }))["kind"],
        json!("validation")
    );
}

#[test]
fn restore_only_accepts_a_path_a_delete_can_return() {
    let v = vault();
    let task = |id: &str| format!("---\nid: {id}\ntype: task\ntitle: Lost\nstatus: open\n---\n");
    let refused = [
        // The tasks root itself: the open/done walk never sees it, so the task would vanish.
        ("tasks/t-LOST.md", task("t-LOST")),
        ("tasks/open/sub/t-DEEP.md", task("t-DEEP")),
        ("tasks/archive/t-ARCH.md", task("t-ARCH")),
        ("tasks/open/notes.md", task("t-NOTE")),
        // The frontmatter id must name the file.
        ("tasks/open/t-AAA.md", task("t-BBB")),
        (
            "tasks/open/t-NOID.md",
            "---\ntitle: no id\n---\n".to_string(),
        ),
        ("memories/readme.md", "---\ntitle: plain\n---\n".to_string()),
        ("memories/m-ONE.md", "---\nid: m-TWO\n---\n".to_string()),
        ("notes/readme.md", "# plain markdown\n".to_string()),
        ("notes/n-ONE.md", "---\nid: n-TWO\n---\n".to_string()),
        ("scratch/loose.md", "x".to_string()),
        ("scratch/ops-agent/deep/plan.md", "x".to_string()),
        ("assets/a-123.md", "x".to_string()),
    ];
    for (path, content) in &refused {
        let env = v.err("host_restore", json!({ "path": path, "content": content }));
        assert_eq!(env["kind"], json!("validation"), "{path}: {env}");
        assert!(!v.abs(path).exists(), "{path} must not be written");
    }

    let accepted = [
        ("tasks/open/t-OK1.md", task("t-OK1")),
        ("tasks/done/t-OK2.md", task("t-OK2")),
        (
            "memories/m-OK3.md",
            "---\nid: m-OK3\ntitle: x\n---\n".to_string(),
        ),
        (
            "notes/projects/foreign-stem.md",
            "---\nid: n-OK4\ntype: note\ntitle: Adopted\n---\n".to_string(),
        ),
        ("notes/n-OK5.md", "---\nid: n-OK5\n---\n".to_string()),
        ("scratch/ops-agent/plan.md", "step 1".to_string()),
    ];
    for (path, content) in &accepted {
        v.value("host_restore", json!({ "path": path, "content": content }));
        assert_eq!(&read(&v.abs(path)), content, "{path}");
    }
}

#[cfg(unix)]
#[test]
fn restore_never_writes_through_a_symlink() {
    let v = vault();
    let outside = v.root.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(v.abs("notes")).unwrap();

    // A symlinked directory inside a space that points out of the vault.
    std::os::unix::fs::symlink(&outside, v.abs("notes/linked")).unwrap();
    let env = v.err(
        "host_restore",
        json!({ "path": "notes/linked/n-SYM.md", "content": "---\nid: n-SYM\n---\n" }),
    );
    assert_eq!(env["kind"], json!("validation"), "{env}");

    // A dangling symlink whose target is outside the vault.
    let target = outside.join("n-DANGLE.md");
    std::os::unix::fs::symlink(&target, v.abs("notes/n-DANGLE.md")).unwrap();
    let env = v.err(
        "host_restore",
        json!({ "path": "notes/n-DANGLE.md", "content": "---\nid: n-DANGLE\n---\n" }),
    );
    assert_eq!(env["kind"], json!("validation"), "{env}");

    // A dangling symlink whose target is inside the vault is refused too: no clobber.
    std::os::unix::fs::symlink(v.abs("notes/n-REAL.md"), v.abs("notes/n-INLINK.md")).unwrap();
    let env = v.err(
        "host_restore",
        json!({ "path": "notes/n-INLINK.md", "content": "---\nid: n-INLINK\n---\n" }),
    );
    assert_eq!(env["kind"], json!("validation"), "{env}");
    assert!(!v.abs("notes/n-REAL.md").exists());

    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing may be written outside the vault"
    );
}

#[test]
fn agent_mcp_never_dispatches_a_host_tool() {
    let v = vault();
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.toml");
    std::fs::write(
        &cfg,
        format!("[core]\nvault_path = \"{}\"\n", v.root.display()),
    )
    .unwrap();
    let server = shards::mcp::tools::Server::new(Some(cfg), Some(v.root.clone()));
    let id = v.task("Do not delete me", json!({}));
    for tool in HOST_TOOLS {
        assert!(
            shards::mcp::schema::find(tool).is_none(),
            "{tool} is in the agent schema"
        );
        let args = json!({
            "id": id, "path": "notes/n-MCP.md", "content": "---\nid: n-MCP\n---\n",
            "name": "x", "body": "x",
        });
        let err = server.call(tool, &args).unwrap_err();
        let env: Value = serde_json::from_str(&shards::mcp::tool_error(&err)).unwrap();
        assert!(
            env["message"].as_str().unwrap().contains("unknown tool"),
            "{tool}: {env}"
        );
    }
    assert!(v.abs(&format!("tasks/open/{id}.md")).exists());
    assert!(!v.abs("notes/n-MCP.md").exists());
}

#[test]
fn restore_accepts_an_absolute_path_inside_a_space() {
    let v = vault();
    let target = v.abs("notes/n-ABS1.md");
    v.value(
        "host_restore",
        json!({ "path": target.display().to_string(), "content": "---\nid: n-ABS1\ntype: note\ntitle: Abs\n---\n" }),
    );
    assert!(target.exists());
}

#[test]
fn set_body_keeps_frontmatter_and_bumps_updated() {
    let v = vault();
    let id = v.task(
        "Body edit",
        json!({ "body": "old", "due": "2026-10-20", "section": "Now", "priority": "high" }),
    );
    let before = v.value("shards_task_get", json!({ "id": id }));
    std::thread::sleep(std::time::Duration::from_millis(5));
    let out = v.value(
        "host_task_set_body",
        json!({ "id": id, "body": "new body\n\n- [ ] step" }),
    );
    assert_eq!(out["id"], json!(id));
    let after = v.value("shards_task_get", json!({ "id": id }));
    assert_eq!(after["body"], json!("new body\n\n- [ ] step"));
    assert_eq!(out["updated"], after["updated"]);
    assert_ne!(after["updated"], before["updated"]);
    for key in [
        "title", "due", "section", "priority", "status", "owner", "created",
    ] {
        assert_eq!(after[key], before[key], "{key} survives a body edit");
    }

    // An identical body is a byte-for-byte no-op.
    let path = v.abs(&format!("tasks/open/{id}.md"));
    let bytes = read(&path);
    v.value(
        "host_task_set_body",
        json!({ "id": id, "body": "new body\n\n- [ ] step" }),
    );
    assert_eq!(read(&path), bytes);

    // Clearing a body is a real edit.
    v.value("host_task_set_body", json!({ "id": id, "body": "" }));
    assert_eq!(
        v.value("shards_task_get", json!({ "id": id }))["body"],
        json!("")
    );
}

#[test]
fn task_set_body_without_a_baseline_overwrites_and_with_a_stale_one_is_refused() {
    let v = vault();
    let id = v.task("Raced body", json!({ "body": "original" }));
    let baseline = v.value("shards_task_get", json!({ "id": id }))["body_sha256"]
        .as_str()
        .unwrap()
        .to_string();

    // Another writer replaces the description after the editor read it.
    v.value(
        "host_task_set_body",
        json!({ "id": id, "body": "theirs, written meanwhile" }),
    );
    let file = v.abs(&format!("tasks/open/{id}.md"));
    let theirs = read(&file);

    // Arg present, stale: refused with the core's conflict envelope, nothing written, the
    // refused draft kept in `tasks/.conflicts/`.
    let refused = v.err(
        "host_task_set_body",
        json!({ "id": id, "body": "my autosaved draft", "expect_sha256": baseline }),
    );
    assert_eq!(refused["kind"], json!("conflict"));
    // The envelope names the description the file holds now, so the app can show what it hit.
    assert_eq!(
        refused["current_sha256"],
        v.value("shards_task_get", json!({ "id": id }))["body_sha256"]
    );
    assert_eq!(
        read(&file),
        theirs,
        "a refused write never touches the task"
    );
    let kept: Vec<PathBuf> = std::fs::read_dir(v.abs("tasks/.conflicts"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1, "exactly one draft is kept: {kept:?}");
    assert!(
        read(&kept[0]).contains("my autosaved draft"),
        "the refused draft survives"
    );

    // Arg absent: no baseline, so the same draft overwrites, exactly as before.
    v.value(
        "host_task_set_body",
        json!({ "id": id, "body": "my autosaved draft" }),
    );
    assert_eq!(
        v.value("shards_task_get", json!({ "id": id }))["body"],
        json!("my autosaved draft")
    );
}

#[test]
fn task_set_body_answers_the_baseline_for_the_next_checked_write() {
    let v = vault();
    let id = v.task("Chained saves", json!({ "body": "first" }));
    let read_sha = |v: &Vault| {
        v.value("shards_task_get", json!({ "id": id }))["body_sha256"]
            .as_str()
            .unwrap()
            .to_string()
    };

    let first = v.value(
        "host_task_set_body",
        json!({ "id": id, "body": "second", "expect_sha256": read_sha(&v) }),
    );
    assert_eq!(
        first["body_sha256"],
        json!(read_sha(&v)),
        "the reply's hash is the one `shards_task_get` reports for what was just written"
    );

    // The reply's hash alone is enough for the next autosave: no re-read in between.
    let next = first["body_sha256"].as_str().unwrap().to_string();
    let second = v.value(
        "host_task_set_body",
        json!({ "id": id, "body": "third", "expect_sha256": next }),
    );
    assert_eq!(second["body_sha256"], json!(read_sha(&v)));
    assert_eq!(
        v.value("shards_task_get", json!({ "id": id }))["body"],
        json!("third")
    );
}

#[test]
fn desktop_autosave_racing_a_cli_body_write_keeps_exactly_one_body() {
    let v = vault();
    let id = v.task(
        "Raced description",
        json!({ "body": "Original description." }),
    );
    // Both writers read the same description before either writes.
    let stale = v.value("shards_task_get", json!({ "id": id }))["body_sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let desktop_body = "The desktop autosaved this description.";
    let cli_body = "The CLI wrote this description.";

    let cfg_path = v.cfg.clone();
    let root = v.root.clone();
    let barrier = std::sync::Barrier::new(2);
    let (hosted, cli) = std::thread::scope(|s| {
        // The desktop autosave: `hostTaskSetBody(id, body, baseline)` (apps/desktop/src/lib/api/host.ts).
        let desktop = s.spawn(|| {
            let host = Host::new(Some(cfg_path.clone()), Some(root.clone()));
            barrier.wait();
            host.call(
                "host_task_set_body",
                &json!({ "id": id, "body": desktop_body, "expect_sha256": stale }),
            )
        });
        // The CLI verb: `shards task set-body --expect-sha256` calls exactly this (src/cli/task.rs:277).
        let cli = s.spawn(|| {
            let cfg = shards::config::load_config(Some(&cfg_path), Some(&root)).unwrap();
            barrier.wait();
            shards::domain::tasks::set_body_checked(&cfg, &id, cli_body, Some(&stale))
        });
        (desktop.join().unwrap(), cli.join().unwrap())
    });

    let desktop_won = hosted.is_ok();
    assert!(
        desktop_won ^ cli.is_ok(),
        "exactly one body is accepted, never both and never neither"
    );
    let (winner, loser) = if desktop_won {
        (desktop_body, cli_body)
    } else {
        (cli_body, desktop_body)
    };

    // The task file holds one body — the winner's, not a merge and not a truncation.
    let text = read(&v.abs(&format!("tasks/open/{id}.md")));
    assert!(
        text.contains(winner),
        "the winner's body is on disk: {text}"
    );
    assert!(
        !text.contains(loser),
        "the loser never reaches the file: {text}"
    );

    // The losing writer is a typed conflict, and its bytes survive under `tasks/.conflicts/`.
    let kept = if desktop_won {
        match cli {
            Err(shards::error::ShardsError::Conflict { kept, .. }) => kept,
            other => panic!("the CLI write must lose with a conflict: {other:?}"),
        }
    } else {
        match hosted {
            Err(CallError::Domain { message }) => {
                let envelope: Value = serde_json::from_str(&message).unwrap();
                assert_eq!(envelope["kind"], json!("conflict"));
                PathBuf::from(envelope["kept"].as_str().unwrap())
            }
            other => panic!("the desktop write must lose with a conflict: {other:?}"),
        }
    };
    assert!(
        read(&kept).contains(loser),
        "the refused draft is the loser's, at {}",
        kept.display()
    );
    let drafts = std::fs::read_dir(v.abs("tasks/.conflicts"))
        .unwrap()
        .count();
    assert_eq!(drafts, 1, "both versions exist: one file, one kept draft");

    // What `get` reports is the winner, and its hash is the next write's baseline.
    let after = v.value("shards_task_get", json!({ "id": id }));
    assert_eq!(after["body"], json!(winner));
    assert!(after["body_sha256"].as_str().is_some_and(|s| s.len() == 64));
}

#[test]
fn note_and_memory_set_body() {
    let v = vault();
    let target = v.value("shards_note_new", json!({ "title": "Target note" }));
    let note = v.value(
        "shards_note_new",
        json!({ "title": "Linker", "body": "x", "tags": ["a"] }),
    );
    let nid = note["id"].as_str().unwrap();
    v.value(
        "host_note_set_body",
        json!({ "id": nid, "body": "links [[Target note]]" }),
    );
    let got = v.value("shards_note_get", json!({ "id": nid }));
    assert_eq!(got["body"], json!("links [[Target note]]"));
    assert_eq!(got["tags"], json!(["a"]));
    assert_eq!(
        got["related"],
        json!([target["id"]]),
        "wikilinks re-resolve"
    );

    let mem = v.value(
        "shards_memory_new",
        json!({ "title": "M", "body": "x", "importance": 5, "kind": "insight" }),
    );
    let mid = mem["id"].as_str().unwrap();
    v.value(
        "host_memory_set_body",
        json!({ "id": mid, "body": "rewritten" }),
    );
    let got = v.value("shards_memory_get", json!({ "target": mid }));
    assert_eq!(got["body"], json!("rewritten"));
    assert_eq!(got["importance"], json!(5));
    assert_eq!(got["kind"], json!("insight"));
    // The DECISIONS.md alias answers too.
    v.value(
        "host_memory_update_body",
        json!({ "id": mid, "body": "again" }),
    );
    assert_eq!(
        v.value("shards_memory_get", json!({ "target": mid }))["body"],
        json!("again")
    );
    assert_eq!(
        v.err("host_memory_set_body", json!({ "id": mid }))["kind"],
        json!("validation")
    );
}

#[test]
fn status_shape() {
    let v = vault();
    v.task("One", json!({}));
    v.value("shards_note_new", json!({ "title": "N" }));
    let s = v.value("host_status", json!({}));
    assert_eq!(s["vault"], json!(v.root.display().to_string()));
    assert_eq!(s["me"], json!("lennard"));
    assert!(s["config_path"].as_str().unwrap().ends_with("config.toml"));
    assert!(s["version"].as_str().is_some());
    assert_eq!(s["counts"]["tasks"], json!(1));
    assert_eq!(s["counts"]["notes"], json!(1));
    assert_eq!(s["counts"]["memories"], json!(0));
    for space in ["notes", "tasks", "memories", "scratch", "assets"] {
        assert!(s["spaces"][space].as_str().is_some(), "{space} root");
    }
}

#[test]
fn status_reports_effective_agents_directory() {
    let v = vault();
    assert_eq!(
        v.value("host_status", json!({}))["agents_dir"],
        json!(v.root.join("agents"))
    );
    let sibling = v.root.parent().unwrap().join("agent homes");
    let original = read(&v.cfg);
    std::fs::write(
        &v.cfg,
        format!(
            "{original}\n[agents]\ndir = {:?}\n",
            sibling.display().to_string()
        ),
    )
    .unwrap();
    assert_eq!(
        v.value("host_status", json!({}))["agents_dir"],
        json!(sibling)
    );
    std::fs::write(&v.cfg, format!("{original}\n[agents]\ndir = false\n")).unwrap();
    assert_eq!(
        v.value("host_status", json!({})).get("agents_dir"),
        Some(&Value::Null)
    );
}

#[test]
fn status_reports_discovered_roles_and_skill_paths() {
    let v = vault();
    let sibling = v.root.parent().unwrap().join("agent homes");
    for path in [
        "zeta/skills/z/SKILL.md",
        "alpha/.claude/skills/c/SKILL.md",
        "alpha/.agents/skills/a/SKILL.md",
        "alpha/skills/b/SKILL.md",
    ] {
        let file = sibling.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "private manifest contents").unwrap();
    }
    std::fs::write(sibling.join("alpha/AGENTS.md"), "role").unwrap();
    std::fs::write(sibling.join("zeta/CLAUDE.md"), "role").unwrap();
    let original = read(&v.cfg);
    std::fs::write(
        &v.cfg,
        format!(
            "{original}\n[agents]\ndir = {:?}\n",
            sibling.display().to_string()
        ),
    )
    .unwrap();
    assert_eq!(
        v.value("host_status", json!({}))["agent_roles"],
        json!([
            {"name": "alpha", "skills": [".agents/skills/a/SKILL.md", ".claude/skills/c/SKILL.md", "skills/b/SKILL.md"]},
            {"name": "zeta", "skills": ["skills/z/SKILL.md"]}
        ])
    );
    std::fs::write(&v.cfg, format!("{original}\n[agents]\ndir = false\n")).unwrap();
    assert_eq!(v.value("host_status", json!({}))["agent_roles"], json!([]));
}

#[test]
fn members_shape_merges_config_roster_and_vault() {
    let v = vault();
    let t = v.task("Agent work", json!({ "owner": "maya" }));
    v.value(
        "shards_task_claim",
        json!({ "task_id": t, "claimer": "ops-agent" }),
    );
    v.value(
        "shards_memory_new",
        json!({ "title": "Learned", "body": "x", "owner": "claude-code" }),
    );
    v.value(
        "shards_scratch_set",
        json!({ "name": "n", "body": "x", "agent": "ops-agent" }),
    );
    let members = v.value("host_members", json!({}));
    let rows = members.as_array().unwrap();
    let ids: Vec<&str> = rows.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["lennard", "claude-code", "ops-agent", "maya"]);
    let by = |id: &str| rows.iter().find(|m| m["id"] == json!(id)).unwrap().clone();
    assert_eq!(
        by("lennard"),
        json!({"id": "lennard", "kind": "human", "name": "Lennard", "color": "#7c3aed"})
    );
    assert_eq!(by("claude-code")["kind"], json!("agent"));
    assert_eq!(by("claude-code")["name"], json!("Claude Code"));
    assert_eq!(by("ops-agent")["kind"], json!("agent"));
    assert_eq!(by("maya")["kind"], json!("human"));
    assert_eq!(by("maya")["color"], json!(null));
}

#[test]
fn members_include_agent_folders_as_agents() {
    let v = vault();
    std::fs::create_dir_all(v.root.join("agents/triage")).unwrap();
    std::fs::write(v.root.join("agents/triage/AGENTS.md"), "x\n").unwrap();
    let members = v.value("host_members", json!({}));
    let row = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!("triage"))
        .cloned()
        .unwrap();
    assert_eq!(row["kind"], json!("agent"));
    v.task("Sort the inbox", json!({ "owner": "triage" }));
}

#[test]
fn projects_shape_counts_and_orders_sections() {
    let v = vault();
    let p = v.value(
        "shards_note_new",
        json!({ "title": "Shards Launch", "note_type": "project" }),
    );
    let pid = p["id"].as_str().unwrap().to_string();
    v.task(
        "a",
        json!({ "project": pid, "section": "Later", "order": 3.0 }),
    );
    v.task(
        "b",
        json!({ "project": pid, "section": "Now", "order": 1.0 }),
    );
    v.task(
        "c",
        json!({ "project": pid, "section": "Next", "order": 2.0 }),
    );
    let done = v.task("d", json!({ "project": pid, "section": "Now" }));
    v.value("shards_task_finish", json!({ "task_id": done }));
    v.task("e", json!({ "project": "n-GHOST" }));
    v.task("inbox", json!({}));

    let projects = v.value("host_projects", json!({}));
    let rows = projects.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        json!({
            "id": pid,
            "title": "Shards Launch",
            "slug": "shards-launch",
            "color": null,
            "icon": null,
            "order": null,
            "from_note": true,
            "sections": ["Now", "Next", "Later"],
            "stored_sections": [],
            "open_count": 3,
            "archived": false,
        })
    );
    assert_eq!(rows[1]["id"], json!("n-GHOST"));
    assert_eq!(rows[1]["title"], json!("n-GHOST"));
    assert_eq!(rows[1]["open_count"], json!(1));
    assert_eq!(rows[1]["sections"], json!([]));
    // The ghost is an id only a task names: no note, so nothing can carry an `order` for it.
    assert_eq!(rows[1]["from_note"], json!(false));
    assert_eq!(rows[1]["order"], json!(null));
}

#[test]
fn dashboard_is_an_object_with_the_four_panes() {
    let v = vault();
    let t = v.task("Ready one", json!({}));
    let d = v.value("host_dashboard", json!({}));
    for key in ["agents", "tasks", "activity", "health"] {
        assert!(d.get(key).is_some(), "{key}");
    }
    let ready: Vec<&str> = d["tasks"]["ready"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert!(ready.contains(&t.as_str()));
}

#[test]
fn a_missing_config_is_a_per_call_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Some(dir.path().join("nope.toml")), None);
    for tool in HOST_TOOLS {
        match host.call(
            tool,
            &json!({ "id": "t-X", "name": "x", "path": "x.md", "content": "", "body": "" }),
        ) {
            Err(CallError::Domain { message }) => {
                let env: Value = serde_json::from_str(&message).unwrap();
                assert!(env["kind"].as_str().is_some(), "{tool}: {env}");
            }
            other => panic!("{tool}: expected a domain error, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------------------
// host_project_update
// ---------------------------------------------------------------------------------------

fn project(v: &Vault, title: &str) -> String {
    v.value(
        "shards_note_new",
        json!({ "title": title, "note_type": "project" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn project_row(v: &Vault, id: &str) -> Value {
    v.value("host_projects", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(id))
        .cloned()
        .unwrap()
}

#[test]
fn project_update_probe_is_a_missing_id_error_and_writes_nothing() {
    let v = vault();
    let pid = project(&v, "P");
    let before = read(&v.root.join(format!("notes/projects/{pid}.md")));
    let env = v.err("host_project_update", json!({}));
    let message = env["message"].as_str().unwrap();
    assert!(message.contains("id"), "{message}");
    assert!(!message.contains("unknown tool"), "{message}");
    assert_eq!(
        read(&v.root.join(format!("notes/projects/{pid}.md"))),
        before
    );
}

#[test]
fn project_update_sets_title_color_archived_and_sections_in_frontmatter() {
    let v = vault();
    let pid = project(&v, "Launch");
    v.task("t", json!({ "project": pid, "section": "Build" }));
    let row = v.value(
        "host_project_update",
        json!({ "id": pid, "title": "Launch 2", "color": "Teal", "archived": true,
                "sections": ["Plan", " Build ", "Plan", "Ship"] }),
    );
    assert_eq!(row["title"], json!("Launch 2"));
    assert_eq!(row["color"], json!("teal"));
    assert_eq!(row["archived"], json!(true));
    assert_eq!(row["sections"], json!(["Plan", "Build", "Ship"]));
    assert_eq!(row["renamed_tasks"], json!([]));
    let text = read(&v.root.join(format!("notes/projects/{pid}.md")));
    assert!(text.contains("title: Launch 2"), "{text}");
    assert!(text.contains("color: teal"), "{text}");
    assert!(text.contains("archived: true"), "{text}");
    assert!(text.contains("sections:"), "{text}");
    // host_projects reads the same back; an empty stored section survives.
    assert_eq!(
        project_row(&v, &pid)["sections"],
        json!(["Plan", "Build", "Ship"])
    );

    // Unarchive and clear the color remove the keys.
    let row = v.value(
        "host_project_update",
        json!({ "id": pid, "archived": false, "color": "" }),
    );
    assert_eq!(row["archived"], json!(false));
    assert_eq!(row["color"], json!(null));
    let text = read(&v.root.join(format!("notes/projects/{pid}.md")));
    assert!(
        !text.contains("archived:") && !text.contains("color:"),
        "{text}"
    );
}

#[test]
fn project_update_order_moves_a_project_and_rejects_a_non_number() {
    let v = vault();
    let a = project(&v, "Alpha");
    let b = project(&v, "Beta");
    let c = project(&v, "Gamma");
    let order = || -> Vec<String> {
        v.value("host_projects", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    };
    // No project carries an `order`: the sidebar falls back to title, A-B-C.
    assert_eq!(order(), vec![a.clone(), b.clone(), c.clone()]);
    assert_eq!(project_row(&v, &a)["order"], json!(null));

    // One ranking write lifts Gamma above the two unranked ones (`cmp_rank`: ranked first).
    v.value("host_project_update", json!({ "id": c, "order": 3072.0 }));
    assert_eq!(order(), vec![c.clone(), a.clone(), b.clone()]);
    assert_eq!(project_row(&v, &c)["order"], json!(3072.0));
    let text = read(&v.root.join(format!("notes/projects/{c}.md")));
    assert!(text.contains("order: 3072"), "{text}");

    // A later drag is a single midpoint write, and the order survives a re-read off disk.
    v.value("host_project_update", json!({ "id": b, "order": 1024.0 }));
    assert_eq!(order(), vec![b.clone(), c.clone(), a.clone()]);
    assert_eq!(project_row(&v, &b)["order"], json!(1024.0));

    // `null` clears the key, so the row and the file go back to unranked.
    v.value("host_project_update", json!({ "id": b, "order": null }));
    assert_eq!(project_row(&v, &b)["order"], json!(null));
    let text = read(&v.root.join(format!("notes/projects/{b}.md")));
    assert!(!text.contains("order:"), "{text}");

    // Anything but a finite number is refused before any write.
    assert_eq!(
        v.err("host_project_update", json!({ "id": b, "order": "x" }))["kind"],
        json!("validation")
    );
    assert_eq!(project_row(&v, &b)["order"], json!(null));
}

#[test]
fn project_update_stored_order_wins_and_task_only_sections_follow() {
    let v = vault();
    let pid = project(&v, "P");
    v.task(
        "a",
        json!({ "project": pid, "section": "Zeta", "order": 1.0 }),
    );
    v.task(
        "b",
        json!({ "project": pid, "section": "Alpha", "order": 2.0 }),
    );
    v.value(
        "host_project_update",
        json!({ "id": pid, "sections": ["Alpha", "Empty"] }),
    );
    assert_eq!(
        project_row(&v, &pid)["sections"],
        json!(["Alpha", "Empty", "Zeta"])
    );
    // The stored part alone, so the app can tell a pinned order from a derived one.
    assert_eq!(
        project_row(&v, &pid)["stored_sections"],
        json!(["Alpha", "Empty"])
    );
}

#[test]
fn project_update_renames_a_section_on_every_task_of_the_project_only() {
    let v = vault();
    let pid = project(&v, "P");
    let other = project(&v, "Other");
    let a = v.task(
        "a",
        json!({ "project": pid, "section": "Doing", "order": 1.0 }),
    );
    let b = v.task(
        "b",
        json!({ "project": pid, "section": "Later", "order": 2.0 }),
    );
    let done = v.task("c", json!({ "project": pid, "section": "Doing" }));
    v.value("shards_task_finish", json!({ "task_id": done }));
    let foreign = v.task("d", json!({ "project": other, "section": "Doing" }));

    let row = v.value(
        "host_project_update",
        json!({ "id": pid, "renames": { "Doing": "In progress" } }),
    );
    let mut renamed: Vec<String> = row["renamed_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    renamed.sort();
    let mut want = vec![a.clone(), done.clone()];
    want.sort();
    assert_eq!(renamed, want);
    // No stored list existed: the current order is stored with the rename applied.
    assert_eq!(row["sections"], json!(["In progress", "Later"]));
    let section = |id: &str| v.value("shards_task_get", json!({ "id": id }))["section"].clone();
    assert_eq!(section(&a), json!("In progress"));
    assert_eq!(section(&done), json!("In progress"));
    assert_eq!(section(&b), json!("Later"));
    assert_eq!(section(&foreign), json!("Doing"));

    // Renaming to "" removes the section: tasks lose it, the stored list drops it.
    let row = v.value(
        "host_project_update",
        json!({ "id": pid, "renames": { "Later": "" } }),
    );
    assert_eq!(row["renamed_tasks"], json!([b]));
    assert_eq!(row["sections"], json!(["In progress"]));
    assert_eq!(section(&b), json!(null));
}

#[test]
fn project_update_validates_everything_before_writing() {
    let v = vault();
    let pid = project(&v, "P");
    let note = v.value("shards_note_new", json!({ "title": "Plain" }))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = v.root.join(format!("notes/projects/{pid}.md"));
    let before = read(&path);
    for bad in [
        json!({ "id": pid, "color": "chartreuse-ish" }),
        json!({ "id": pid, "color": "#12345" }),
        json!({ "id": pid, "title": "   " }),
        json!({ "id": pid, "archived": "yes" }),
        json!({ "id": pid, "sections": "A" }),
        json!({ "id": pid, "sections": ["ok", "bad\nname"] }),
        json!({ "id": pid, "renames": { "A": 1 } }),
        json!({ "id": pid, "title": "New", "color": "nope" }),
    ] {
        v.err("host_project_update", bad);
    }
    assert_eq!(read(&path), before);
    let env = v.err("host_project_update", json!({ "id": note, "title": "X" }));
    assert!(env["message"].as_str().unwrap().contains("not a project"));
    v.err(
        "host_project_update",
        json!({ "id": "n-NOPE", "title": "X" }),
    );
    // Hex colors pass.
    let row = v.value(
        "host_project_update",
        json!({ "id": pid, "color": "#0EA5E9" }),
    );
    assert_eq!(row["color"], json!("#0ea5e9"));
}

#[test]
fn project_icon_writes_validates_reads_back_clears_and_keeps_unknown_keys() {
    let v = vault();
    let pid = project(&v, "Iconic");
    let path = v.root.join(format!("notes/projects/{pid}.md"));
    // Absent by default.
    assert_eq!(project_row(&v, &pid)["icon"], json!(null));
    let row = v.value("host_project_update", json!({ "id": pid, "icon": "facet" }));
    assert_eq!(row["icon"], json!("facet"));
    assert!(read(&path).contains("icon: facet"));
    assert_eq!(project_row(&v, &pid)["icon"], json!("facet"));

    // Invalid is a validation error and writes nothing.
    let before = read(&path);
    for bad in ["Facet", "star", " nope "] {
        v.err("host_project_update", json!({ "id": pid, "icon": bad }));
    }
    v.err("host_project_update", json!({ "id": pid, "icon": 3 }));
    v.err(
        "host_project_update",
        json!({ "id": pid, "title": "X", "icon": "star" }),
    );
    assert_eq!(read(&path), before);

    // A no-op write does not rewrite the file.
    v.value("host_project_update", json!({ "id": pid, "icon": "facet" }));
    assert_eq!(read(&path), before);

    // Unknown frontmatter keys round-trip through an icon change.
    let text = before.replacen("icon: facet", "icon: facet\nx_custom: keep me", 1);
    std::fs::write(&path, text).unwrap();
    v.value("host_project_update", json!({ "id": pid, "icon": "chip" }));
    let after = read(&path);
    assert!(after.contains("x_custom: keep me"), "{after}");
    assert!(after.contains("icon: chip"), "{after}");

    // An unknown stored value reads back as absent.
    std::fs::write(&path, after.replacen("icon: chip", "icon: star", 1)).unwrap();
    assert_eq!(project_row(&v, &pid)["icon"], json!(null));

    // The empty string removes the key.
    v.value("host_project_update", json!({ "id": pid, "icon": "edge" }));
    let row = v.value("host_project_update", json!({ "id": pid, "icon": "" }));
    assert_eq!(row["icon"], json!(null));
    let text = read(&path);
    assert!(!text.contains("icon:"), "{text}");
    assert!(text.contains("x_custom: keep me"), "{text}");
}

// ---------------------------------------------------------------------------------------
// shards_scratch_list scope (regression: `{}` returned [] while the app listed 4 pads)
// ---------------------------------------------------------------------------------------

/// Root cause: `{}` lists only the acting identity's own namespace (`[core].me` in the app,
/// `$SHARDS_AGENT` / `[core].agent` over MCP). The human `lennard` owns no scratch, so `[]`
/// is that namespace, not a lost read; the app lists `all_agents: true`. The tool
/// description now says so; this pins all three scopes.
#[test]
fn scratch_list_defaults_to_the_acting_identity_and_all_agents_lists_every_pad() {
    let v = vault();
    for (agent, name) in [
        ("claude-code", "pr-checklist"),
        ("claude-code", "current-session"),
        ("ops-agent", "key-rotation"),
        ("ops-agent", "scrape-run"),
    ] {
        v.value(
            "shards_scratch_set",
            json!({ "agent": agent, "name": name, "body": "x" }),
        );
    }
    let names = |value: Value| -> Vec<String> {
        let mut out: Vec<String> = value
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                format!(
                    "{}/{}",
                    r["agent"].as_str().unwrap(),
                    r["name"].as_str().unwrap()
                )
            })
            .collect();
        out.sort();
        out
    };
    // The acting identity (lennard) has no pads.
    assert_eq!(
        names(v.value("shards_scratch_list", json!({}))),
        Vec::<String>::new()
    );
    assert_eq!(
        names(v.value("shards_scratch_list", json!({ "agent": "claude-code" }))),
        ["claude-code/current-session", "claude-code/pr-checklist"]
    );
    assert_eq!(
        names(v.value("shards_scratch_list", json!({ "all_agents": true }))).len(),
        4
    );
    // `host_status` counts the same 4 the app shows.
    assert_eq!(
        v.value("host_status", json!({}))["counts"]["scratch"],
        json!(4)
    );
}

// ---------------------------------------------------------------------------------------
// notes browser (desktop-app/32) and Obsidian detection (desktop-app/33)
// ---------------------------------------------------------------------------------------

fn notes_root(v: &Vault) -> PathBuf {
    let s = v.value("host_status", json!({}));
    PathBuf::from(s["spaces"]["notes"].as_str().unwrap())
}

#[test]
fn notes_browse_lists_shards_and_foreign_files_and_skips_other_spaces() {
    let v = vault();
    let note = v.value("shards_note_new", json!({ "title": "Release plan" }));
    let note_id = note["id"].as_str().unwrap().to_string();
    v.task("A task", json!({}));
    let root = notes_root(&v);
    std::fs::create_dir_all(root.join("Daily")).unwrap();
    std::fs::write(
        root.join("Daily/2026-10-14 standup.md"),
        "# Standup\n\nSee [[Release plan]].\n",
    )
    .unwrap();
    std::fs::write(
        root.join("Plain.md"),
        "---\ntitle: Plain title\ntags: [alpha, beta]\n---\n\nBody text\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".obsidian")).unwrap();
    std::fs::write(root.join(".obsidian/hidden.md"), "# hidden\n").unwrap();
    std::fs::create_dir_all(root.join("scripts/node_modules/glob")).unwrap();
    std::fs::write(root.join("scripts/node_modules/glob/README.md"), "# glob\n").unwrap();

    let out = v.ok("host_notes_browse", json!({}));
    assert_eq!(out["list"], json!(true));
    let rows = out["value"].as_array().unwrap();
    let titles: Vec<&str> = rows.iter().map(|r| r["title"].as_str().unwrap()).collect();
    assert_eq!(rows.len(), 3, "titles: {titles:?}");
    assert!(titles.contains(&"Release plan"));
    assert!(
        titles.contains(&"2026-10-14 standup"),
        "a foreign file is titled by its stem"
    );
    assert!(titles.contains(&"Plain title"), "frontmatter title wins");

    let shards = rows.iter().find(|r| r["title"] == "Release plan").unwrap();
    assert_eq!(shards["id"], json!(note_id));
    let daily = rows
        .iter()
        .find(|r| r["title"] == "2026-10-14 standup")
        .unwrap();
    assert_eq!(daily["id"], Value::Null);
    assert_eq!(daily["folder"], json!("Daily"));
    let abs = daily["abs_path"].as_str().unwrap();
    assert!(Path::new(abs).is_absolute() && abs.ends_with("Daily/2026-10-14 standup.md"));
    assert!(daily["modified"].as_str().unwrap().ends_with('Z'));
    let plain = rows.iter().find(|r| r["title"] == "Plain title").unwrap();
    assert_eq!(plain["tags"], json!(["alpha", "beta"]));
    assert_eq!(plain["folder"], json!(""));
}

#[test]
fn notes_browse_is_newest_first() {
    let v = vault();
    let root = notes_root(&v);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("old.md"), "old\n").unwrap();
    std::fs::write(root.join("new.md"), "new\n").unwrap();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(root.join("old.md"))
        .unwrap()
        .set_modified(past)
        .unwrap();
    let rows = v.value("host_notes_browse", json!({}));
    let titles: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["new", "old"]);
}

#[test]
fn note_read_returns_body_for_any_listed_file() {
    let v = vault();
    let root = notes_root(&v);
    std::fs::create_dir_all(root.join("Daily")).unwrap();
    std::fs::write(
        root.join("Daily/log.md"),
        "---\ntags: [x]\n---\n\n# Log\n\nhello\n",
    )
    .unwrap();
    let rows = v.value("host_notes_browse", json!({}));
    let path = rows[0]["path"].as_str().unwrap().to_string();
    let read = v.value("host_note_read", json!({ "path": path }));
    assert_eq!(read["title"], json!("log"));
    assert_eq!(read["tags"], json!(["x"]));
    assert!(read["body"].as_str().unwrap().contains("hello"));
    assert!(!read["body"].as_str().unwrap().contains("tags:"));
    // Absolute form resolves too.
    let abs = rows[0]["abs_path"].as_str().unwrap().to_string();
    assert_eq!(
        v.value("host_note_read", json!({ "path": abs }))["path"],
        json!(path)
    );
}

#[test]
fn note_read_refuses_anything_the_browser_does_not_list() {
    let v = vault();
    let task = v.task("Secret task", json!({}));
    let task_path = v.value("shards_task_get", json!({ "id": task }))["path"]
        .as_str()
        .unwrap()
        .to_string();
    let root = notes_root(&v);
    std::fs::create_dir_all(root.join(".obsidian")).unwrap();
    std::fs::write(root.join(".obsidian/x.md"), "x\n").unwrap();
    std::fs::write(v.root.parent().unwrap().join("outside.md"), "x\n").unwrap();
    for bad in [
        task_path.as_str(),
        ".obsidian/x.md",
        "../outside.md",
        "missing.md",
        "",
    ] {
        let e = v.err("host_note_read", json!({ "path": bad }));
        assert!(
            e["kind"] == "not_found" || e["kind"] == "validation",
            "{bad}: {e}"
        );
    }
}

#[test]
fn status_reports_the_obsidian_vault_at_or_above_the_vault() {
    let v = vault();
    assert_eq!(
        v.value("host_status", json!({}))["obsidian_vault"],
        Value::Null
    );
    let parent = v.root.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(parent.join(".obsidian")).unwrap();
    assert_eq!(
        v.value("host_status", json!({}))["obsidian_vault"],
        json!(parent.display().to_string())
    );
    std::fs::create_dir_all(v.root.join(".obsidian")).unwrap();
    assert_eq!(
        v.value("host_status", json!({}))["obsidian_vault"],
        json!(v.root.display().to_string())
    );
}

// ---- [[members]] avatar -------------------------------------------------------------------

/// A 1x1 PNG: signature plus a few chunk-shaped bytes; the host checks the signature only.
fn tiny_png() -> Vec<u8> {
    let mut b = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    b.extend_from_slice(&[
        0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0,
    ]);
    b
}

fn png_url(bytes: &[u8]) -> String {
    // Independent of the host encoder: shell out is overkill, so use a tiny reference impl.
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::from("data:image/png;base64,");
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for (i, sh) in [18, 12, 6, 0].iter().enumerate() {
            if i <= c.len() {
                s.push(T[((n >> sh) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// A vault whose config has one extra member `pic` with the given avatar value.
fn avatar_vault(avatar: &str) -> Vault {
    let v = vault();
    let mut text = std::fs::read_to_string(&v.cfg).unwrap();
    text.push_str(&format!(
        "\n[[members]]\nid = \"pic\"\nkind = \"agent\"\navatar = '{avatar}'\n"
    ));
    std::fs::write(&v.cfg, text).unwrap();
    v
}

fn pic(v: &Vault) -> Value {
    let members = v.value("host_members", json!({}));
    members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!("pic"))
        .expect("member still listed")
        .clone()
}

fn assert_no_avatar(v: &Vault) {
    let m = pic(v);
    assert!(m.get("avatar").is_none(), "avatar must be dropped: {m}");
    assert_eq!(m["kind"], json!("agent"));
}

#[test]
fn avatar_relative_to_config_dir_is_a_data_url() {
    let v = avatar_vault("pic.png");
    let dir = v.cfg.parent().unwrap();
    std::fs::write(dir.join("pic.png"), tiny_png()).unwrap();
    assert_eq!(pic(&v)["avatar"], json!(png_url(&tiny_png())));
}

#[test]
fn avatar_relative_falls_back_to_vault_and_uppercase_ext() {
    let v = avatar_vault("faces/PIC.PNG");
    std::fs::create_dir_all(v.root.join("faces")).unwrap();
    std::fs::write(v.root.join("faces/PIC.PNG"), tiny_png()).unwrap();
    assert_eq!(pic(&v)["avatar"], json!(png_url(&tiny_png())));
}

#[test]
fn avatar_absolute_inside_vault_is_allowed() {
    let v = avatar_vault("x");
    let p = v.root.join("abs.png");
    std::fs::write(&p, tiny_png()).unwrap();
    let mut text = std::fs::read_to_string(&v.cfg).unwrap();
    text = text.replace("avatar = 'x'", &format!("avatar = '{}'", p.display()));
    std::fs::write(&v.cfg, text).unwrap();
    assert!(pic(&v)["avatar"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
}

#[test]
fn avatar_missing_file_is_dropped() {
    assert_no_avatar(&avatar_vault("nope.png"));
}

#[test]
fn avatar_wrong_extension_is_dropped() {
    let v = avatar_vault("pic.jpg");
    std::fs::write(v.cfg.parent().unwrap().join("pic.jpg"), tiny_png()).unwrap();
    assert_no_avatar(&v);
}

#[test]
fn avatar_non_png_bytes_are_dropped() {
    let v = avatar_vault("pic.png");
    std::fs::write(v.cfg.parent().unwrap().join("pic.png"), b"GIF89a not a png").unwrap();
    assert_no_avatar(&v);
}

#[test]
fn avatar_oversized_is_dropped() {
    let v = avatar_vault("pic.png");
    let mut big = tiny_png();
    big.resize(512 * 1024 + 1, 0);
    std::fs::write(v.cfg.parent().unwrap().join("pic.png"), big).unwrap();
    assert_no_avatar(&v);
    // Exactly at the cap is still accepted.
    let mut ok = tiny_png();
    ok.resize(512 * 1024, 0);
    std::fs::write(v.cfg.parent().unwrap().join("pic.png"), ok).unwrap();
    assert!(pic(&v).get("avatar").is_some());
}

#[test]
fn avatar_dotdot_escape_is_dropped() {
    let v = avatar_vault("../outside.png");
    // config dir is the tempdir; its parent is outside both roots.
    let outside = v
        .cfg
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("outside.png");
    std::fs::write(&outside, tiny_png()).unwrap();
    let res = pic(&v);
    let _ = std::fs::remove_file(&outside);
    assert!(res.get("avatar").is_none(), "{res}");
}

#[cfg(unix)]
#[test]
fn avatar_symlink_escape_is_dropped() {
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("real.png");
    std::fs::write(&target, tiny_png()).unwrap();
    let v = avatar_vault("link.png");
    std::os::unix::fs::symlink(&target, v.cfg.parent().unwrap().join("link.png")).unwrap();
    assert_no_avatar(&v);
}

#[test]
fn avatar_absolute_outside_roots_is_dropped() {
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("real.png");
    std::fs::write(&target, tiny_png()).unwrap();
    assert_no_avatar(&avatar_vault(&target.display().to_string()));
}

#[test]
fn member_without_avatar_has_no_avatar_key() {
    let v = vault();
    let members = v.value("host_members", json!({}));
    for m in members.as_array().unwrap() {
        assert!(m.as_object().unwrap().get("avatar").is_none());
    }
}

#[test]
fn desktop_task_reads_project_full_graph_readiness() {
    let v = vault();
    let blocker = v.task("blocker", json!({}));
    let target = v.task("target", json!({"project": "other"}));
    v.value(
        "shards_task_update",
        json!({"task_id": blocker, "blocks": [target]}),
    );
    let list = v.value("shards_task_list", json!({"project": "other", "limit": -1}));
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == target)
        .unwrap();
    assert_eq!(row["effective_blockers"], json!([blocker]));
    assert_eq!(row["blocked_by_unsatisfied"], json!([blocker]));
    assert_eq!(row["available_ready"], false);
    // Remove only the mirrored half: a hand-edited, one-sided `blocks` edge still blocks.
    let detail = v.value("shards_task_get", json!({"id": target}));
    let path = v.abs(detail["path"].as_str().unwrap());
    let source = read(&path);
    let mirrored = format!("blocked_by:\n  - {blocker}");
    assert!(source.contains(&mirrored), "{source}");
    std::fs::write(&path, source.replace(&mirrored, "blocked_by: []")).unwrap();
    let detail = v.value("shards_task_get", json!({"id": target}));
    assert_eq!(detail["blocked_by_unsatisfied"], json!([blocker]));
    assert_eq!(detail["effective_blockers"], json!([blocker]));

    // Agent MCP responses do not acquire desktop-only fields.
    let agent = v
        .host
        .call_agent(
            "shards_task_get",
            &json!({"id": target}),
            shards::mcp::ToolProfile::All,
            None,
            None,
        )
        .unwrap();
    let agent = &agent["value"];
    assert!(agent.get("effective_blockers").is_none());
    assert!(agent.get("available_ready").is_none());

    v.value("shards_task_finish", json!({"task_id": blocker}));
    let detail = v.value("shards_task_get", json!({"id": target}));
    assert_eq!(detail["blocked_by_unsatisfied"], json!([]));
    assert_eq!(detail["available_ready"], true);

    let resting = v.task(
        "resting",
        json!({"due": "2999-01-01", "recur": "FREQ=DAILY", "blocked_by": ["t-MISSING"]}),
    );
    let detail = v.value("shards_task_get", json!({"id": resting}));
    assert_eq!(detail["effective_blockers"], json!(["t-MISSING"]));
    assert_eq!(detail["blocked_by_unsatisfied"], json!([]));
    assert_eq!(detail["ready"], true);
    assert_eq!(detail["available_ready"], false);
}

#[test]
fn note_and_memory_body_writes_over_a_changed_body_are_refused_and_keep_the_draft() {
    let v = vault();
    for (new, get, set, folder, noun) in [
        (
            "shards_note_new",
            "shards_note_get",
            "host_note_set_body",
            "notes",
            "note",
        ),
        (
            "shards_memory_new",
            "shards_memory_get",
            "host_memory_set_body",
            "memories",
            "memory",
        ),
    ] {
        let id = v.value(new, json!({ "title": "Raced", "body": "original" }))["id"]
            .as_str()
            .unwrap()
            .to_string();
        let key = if folder == "notes" { "id" } else { "target" };
        let read_body = || v.value(get, json!({ key: id }))["body"].clone();
        let baseline = shards::domain::tasks::body_sha256("original");

        // The write whose baseline still holds lands, and answers the next baseline.
        let out = v.value(
            set,
            json!({ "id": id, "body": "theirs  \n\n", "expect_sha256": baseline }),
        );
        let theirs = read_body();
        assert_eq!(
            out["body_sha256"],
            json!(shards::domain::tasks::body_sha256(theirs.as_str().unwrap())),
            "{set}"
        );

        let refused = v.err(
            set,
            json!({ "id": id, "body": "my stale draft", "expect_sha256": baseline }),
        );
        assert_eq!(refused["kind"], json!("conflict"), "{set}");
        assert_eq!(refused["current_sha256"], out["body_sha256"], "{set}");
        let message = refused["message"].as_str().unwrap();
        assert!(message.starts_with(&format!("{noun} {id} ")), "{refused}");
        let advice = refused["next_action"].as_str().unwrap();
        assert!(!advice.contains("task"), "{refused}");
        assert_eq!(
            read_body(),
            theirs,
            "{set}: a refused write changes nothing"
        );
        let kept: Vec<PathBuf> = std::fs::read_dir(v.abs(&format!("{folder}/.conflicts")))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(kept.len(), 1, "{set}");
        assert!(read(&kept[0]).contains("my stale draft"), "{set}");

        // Writing the body the file already holds is not a conflict, and no baseline overwrites.
        v.value(
            set,
            json!({ "id": id, "body": theirs, "expect_sha256": baseline }),
        );
        v.value(set, json!({ "id": id, "body": "overwritten" }));
        assert_eq!(read_body(), json!("overwritten"), "{set}");
    }
}
