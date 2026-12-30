#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, io};

use serde_json::{json, Value};
use shards::sync::client::{Client, SyncRequest};
use shards::sync::pass::Report;
use shards::sync::Change;
use shards_server::vault::{Faults, Point};
use support::{Options, Reply, TestHub, SECRET};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const EDITED: &str = "2026-12-23T10:00:00Z";

// --- helpers ---

fn options(faults: Faults) -> Options {
    Options {
        faults,
        real_keys: true,
        ..Options::default()
    }
}

/// One request on its own connection, read to the end.
async fn exchange(hub: &TestHub, method: &str, path: &str, bearer: &str, body: &[u8]) -> Reply {
    let mut bytes = support::head(
        method,
        path,
        Some(bearer),
        &format!(
            "connection: close\r\ncontent-type: application/json\r\n\
             accept: application/json, text/event-stream\r\ncontent-length: {}\r\n",
            body.len()
        ),
    );
    bytes.extend_from_slice(body);
    let mut stream = hub.connect().await;
    stream.write_all(&bytes).await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), stream.read_to_end(&mut got))
        .await
        .expect("no response in 30 s")
        .unwrap();
    let text = String::from_utf8_lossy(&got).into_owned();
    let (headers, body) = text.split_once("\r\n\r\n").unwrap();
    Reply {
        status: headers.split(' ').nth(1).unwrap().parse().unwrap(),
        headers: headers.to_string(),
        body: body.to_string(),
    }
}

fn parsed(reply: &Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap_or_else(|_| panic!("not JSON: {reply:?}"))
}

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value) -> Value {
    let path = format!("/admin/{path}");
    let reply = exchange(hub, method, &path, SECRET, body.to_string().as_bytes()).await;
    assert!(reply.status < 300, "{reply:?}");
    serde_json::from_str(&reply.body).unwrap_or(Value::Null)
}

async fn device(hub: &TestHub, name: &str) -> String {
    let body = json!({"device": name, "days": null});
    admin(hub, "POST", "tokens", body).await["token"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A configured hub and one laptop's token.
async fn start_with(options: Options) -> (TestHub, String) {
    let hub = TestHub::start_with(options).await;
    let settings = json!({"owner": "me", "timezone": "Europe/Berlin"});
    admin(&hub, "PUT", "vault", settings).await;
    let token = device(&hub, "laptop").await;
    (hub, token)
}

async fn start() -> (TestHub, String) {
    start_with(options(Arc::new(|_| Ok(())))).await
}

fn task(id: &str, title: &str, status: &str, body: &str) -> String {
    format!(
        "---\nid: {id}\ntype: task\ntitle: {title}\nstatus: {status}\npriority: normal\n\
         tags: []\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\n\n{body}\n"
    )
}

fn open(id: &str) -> String {
    task(id, id, "open", "Text")
}

fn change(key: &str, base: Option<&str>, text: Option<&str>) -> Value {
    json!({"key": key, "base": base, "text": text, "edited": EDITED})
}

fn new(key: &str, text: &str) -> Value {
    change(key, None, Some(text))
}

fn request_id() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("req-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn body(since: u64, changes: &[Value]) -> Value {
    let request = (!changes.is_empty()).then(request_id);
    json!({"since": since, "epoch": null, "request": request, "changes": changes})
}

async fn post(hub: &TestHub, token: &str, body: &Value) -> Reply {
    exchange(hub, "POST", "/sync", token, body.to_string().as_bytes()).await
}

async fn sync(hub: &TestHub, token: &str, since: u64, changes: &[Value]) -> Value {
    let reply = post(hub, token, &body(since, changes)).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    parsed(&reply)
}

fn statuses(reply: &Value) -> Vec<&str> {
    let results = reply["results"].as_array().unwrap();
    results
        .iter()
        .map(|r| r["status"].as_str().unwrap())
        .collect()
}

fn records(reply: &Value) -> &Vec<Value> {
    reply["records"].as_array().unwrap()
}

fn record<'a>(reply: &'a Value, key: &str) -> &'a Value {
    records(reply)
        .iter()
        .find(|r| r["key"] == key)
        .unwrap_or_else(|| panic!("no record {key}: {reply}"))
}

fn rev(reply: &Value) -> u64 {
    reply["rev"].as_u64().unwrap()
}

fn failed(reply: &Reply, status: u16, kind: Option<&str>) -> String {
    assert_eq!(reply.status, status, "{reply:?}");
    let body = parsed(reply);
    assert_eq!(body["kind"].as_str(), kind, "{body}");
    body["error"].as_str().unwrap().to_string()
}

/// Faults that act only while the switch holds their number.
fn switched(act: fn(u8, Point) -> io::Result<()>) -> (Faults, Arc<AtomicU8>) {
    let switch = Arc::new(AtomicU8::new(0));
    let on = switch.clone();
    (
        Arc::new(move |point| act(on.load(Ordering::SeqCst), point)),
        switch,
    )
}

fn sql(hub: &TestHub, statement: &str) {
    let db = rusqlite::Connection::open(hub.database()).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch(statement).unwrap();
}

async fn restore(hub: &TestHub, token: &str, body: &str) -> Reply {
    exchange(hub, "POST", "/sync/restore", token, body.as_bytes()).await
}

async fn upload(hub: &TestHub, token: &str, body: &Value) -> Reply {
    let body = body.to_string();
    exchange(hub, "PUT", "/sync/todoist/files", token, body.as_bytes()).await
}

/// An agent's key with write access to the tasks.
async fn agent(hub: &TestHub) -> String {
    let body = json!({"agent": "bot", "spaces": ["tasks"], "access": "write", "days": 1});
    let body = admin(hub, "POST", "tokens", body).await;
    body["token"].as_str().unwrap().to_string()
}

/// One MCP tool call that succeeds, and what it answers.
async fn call(hub: &TestHub, agent: &str, name: &str, arguments: Value) -> Value {
    let params = json!({"name": name, "arguments": arguments});
    let rpc = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let reply = exchange(hub, "POST", "/mcp", agent, rpc.to_string().as_bytes()).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let result = &parsed(&reply)["result"];
    assert_ne!(result["isError"], json!(true), "{result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn text<'a>(reply: &'a Value, key: &str) -> &'a str {
    record(reply, key)["text"].as_str().unwrap()
}

/// Every record after `since`, page by page, and the last revision.
async fn pull(hub: &TestHub, token: &str, mut since: u64) -> (Vec<Value>, u64) {
    let mut all = Vec::new();
    loop {
        let page = sync(hub, token, since, &[]).await;
        all.extend(records(&page).iter().cloned());
        since = rev(&page);
        if page["more"] == false {
            return (all, since);
        }
    }
}

/// The folder of the hub's working copy that holds the open task `id`.
fn working_folder(id: &str) -> PathBuf {
    let entries = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten();
    entries(std::env::temp_dir())
        .filter(|entry| {
            let name = entry.file_name();
            name.to_string_lossy().starts_with("shards-hub-work-")
        })
        .flat_map(|entry| entries(entry.path()))
        .map(|entry| entry.path().join("vault/tasks/open"))
        .find(|folder| folder.join(format!("{id}.md")).is_file())
        .unwrap()
}

// --- tokens ---

#[tokio::test]
async fn a_token_of_one_kind_opens_nothing_else() {
    let (hub, device) = start().await;
    let agent = json!({"agent": "bot", "spaces": ["tasks"], "access": "write", "days": 1});
    let agent = admin(&hub, "POST", "tokens", agent).await;
    let agent = agent["token"].as_str().unwrap();
    for (method, path) in [
        ("POST", "/sync"),
        ("POST", "/sync/restore"),
        ("PUT", "/sync/todoist/files"),
    ] {
        for bearer in [agent, SECRET, "shards_wrong"] {
            let reply = exchange(&hub, method, path, bearer, b"{}").await;
            assert_eq!(reply.status, 401, "{path} {bearer}");
        }
    }
    let reply = exchange(&hub, "POST", "/mcp", &device, b"{}").await;
    assert_eq!(reply.status, 401);
    let reply = exchange(&hub, "GET", "/sync/nothing", &device, b"").await;
    assert_eq!(failed(&reply, 404, None), "not found");
    let reply = exchange(&hub, "GET", "/sync", &device, b"").await;
    assert_eq!(failed(&reply, 404, None), "not found");

    sql(&hub, "UPDATE tokens SET revoked = 1 WHERE kind = 'device'");
    assert_eq!(post(&hub, &device, &body(0, &[])).await.status, 401);
}

// --- revisions and pages ---

#[tokio::test]
async fn what_an_agent_does_reaches_the_laptop_as_one_revision_per_change() {
    let (hub, device) = start().await;
    let agent = agent(&hub).await;
    let before = rev(&sync(&hub, &device, 0, &[]).await);

    let made = call(&hub, &agent, "shards_task_new", json!({"title": "Ship it"})).await;
    let id = made["id"].as_str().unwrap();
    let first = sync(&hub, &device, before, &[]).await;
    assert_eq!(records(&first).len(), 1, "{first}");
    assert_eq!((rev(&first), &first["more"]), (before + 1, &json!(false)));
    assert_eq!(record(&first, id)["rev"], before + 1);
    assert!(text(&first, id).contains("title: Ship it"));

    call(&hub, &agent, "shards_task_list", json!({})).await;
    assert_eq!(rev(&sync(&hub, &device, 0, &[]).await), before + 1);

    // Finishing moves the file to another folder: still one record, one revision.
    call(&hub, &agent, "shards_task_claim", json!({"task_id": id})).await;
    assert_eq!(rev(&sync(&hub, &device, 0, &[]).await), before + 2);
    call(&hub, &agent, "shards_task_finish", json!({"task_id": id})).await;
    let done = sync(&hub, &device, before, &[]).await;
    assert_eq!(records(&done).len(), 1, "{done}");
    assert_eq!(
        (rev(&done), &record(&done, id)["rev"]),
        (before + 3, &json!(before + 3))
    );
    assert!(text(&done, id).contains("status: done"));
    let volume = hub.database().parent().unwrap().join("vault");
    assert!(volume.join(format!("tasks/done/{id}.md")).is_file());
    assert!(!volume.join(format!("tasks/open/{id}.md")).exists());
    assert!(records(&sync(&hub, &device, rev(&done), &[]).await).is_empty());
}

#[tokio::test]
async fn paging_returns_every_record_once_while_writes_go_on() {
    let (hub, device) = start().await;
    let ids: Vec<String> = (0..520).map(|i| format!("t-{i:04}")).collect();
    for batch in ids.chunks(200) {
        let changes: Vec<Value> = batch.iter().map(|id| new(id, &open(id))).collect();
        sync(&hub, &device, 0, &changes).await;
    }

    let first = sync(&hub, &device, 0, &[]).await;
    assert_eq!(records(&first).len(), 500);
    assert_eq!(first["more"], true);
    assert_eq!(first["rev"], records(&first)[499]["rev"]);

    let edited = &ids[510];
    assert!(records(&first).iter().all(|r| r["key"] != edited.as_str()));
    let agent = agent(&hub).await;
    let made = call(
        &hub,
        &agent,
        "shards_task_new",
        json!({"title": "Meanwhile"}),
    )
    .await;
    let append = json!({"task_id": edited, "text": "changed between pages"});
    call(&hub, &agent, "shards_task_append", append).await;

    let (rest, last) = pull(&hub, &device, rev(&first)).await;
    let all: Vec<&Value> = records(&first).iter().chain(&rest).collect();
    let seen: BTreeSet<&str> = all.iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(seen.len(), all.len(), "a record came twice");
    let mut expected: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    expected.insert(made["id"].as_str().unwrap());
    assert_eq!(seen, expected);
    let changed = rest.iter().find(|r| r["key"] == edited.as_str()).unwrap();
    assert!(changed["text"]
        .as_str()
        .unwrap()
        .contains("changed between pages"));
    assert!(records(&sync(&hub, &device, last, &[]).await).is_empty());
}

#[tokio::test]
async fn a_page_holds_at_most_two_mib_of_text() {
    let (hub, device) = start().await;
    let big = "x".repeat(600_000);
    let text = |id: &str| task(id, id, "open", &big);
    let three: Vec<Value> = ["t-a", "t-b", "t-c"]
        .iter()
        .map(|id| new(id, &text(id)))
        .collect();
    sync(&hub, &device, 0, &three).await;
    sync(&hub, &device, 0, &[new("t-d", &text("t-d"))]).await;

    let first = sync(&hub, &device, 0, &[]).await;
    assert_eq!(records(&first).len(), 3);
    assert_eq!(first["more"], true);
    let rest = sync(&hub, &device, rev(&first), &[]).await;
    assert_eq!(records(&rest).len(), 1);
    assert_eq!(rest["more"], false);
}

// --- deletes and uploads ---

#[tokio::test]
async fn a_deleted_task_stays_as_a_tombstone_and_can_be_restored_for_30_days() {
    let (hub, device) = start().await;
    let text = open("t-gone");
    let pushed = sync(&hub, &device, 0, &[new("t-gone", &text)]).await;
    let kept = record(&pushed, "t-gone")["text"]
        .as_str()
        .unwrap()
        .to_string();

    let gone = change("t-gone", Some(&kept), None);
    let deleted = sync(&hub, &device, rev(&pushed), &[gone]).await;
    assert_eq!(record(&deleted, "t-gone")["text"], Value::Null);
    let volume = hub.database().parent().unwrap().join("vault");
    assert!(!volume.join("tasks/open/t-gone.md").exists());
    assert!(!volume.join(".shards/trash").exists());

    // A laptop that missed the delete sends the text again: it stays deleted.
    let stale = change("t-gone", Some(&kept), Some(&kept));
    let again = sync(&hub, &device, rev(&deleted), &[stale]).await;
    assert_eq!(statuses(&again), ["merged"]);
    assert!(rev(&again) > rev(&deleted));
    assert_eq!(record(&again, "t-gone")["text"], Value::Null);

    let reply = restore(&hub, &device, r#"{"key":"t-gone"}"#).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let restored = sync(&hub, &device, rev(&again), &[]).await;
    assert_eq!(parsed(&reply), json!({"rev": rev(&restored)}));
    assert_eq!(record(&restored, "t-gone")["text"], kept.as_str());

    let no_record = "no deleted record with this key is kept";
    for body in [r#"{"key":"t-gone"}"#, r#"{"key":"t-never"}"#] {
        let reply = restore(&hub, &device, body).await;
        assert_eq!(failed(&reply, 404, None), no_record);
    }
    let shapes = [
        "{}",
        "null",
        "not json",
        r#"["t-gone"]"#,
        r#"{"key":1}"#,
        r#"{"key":"t-gone","key":"t-never"}"#,
    ];
    for body in shapes.into_iter().chain([r#"{"key":"t-gone","extra":1}"#]) {
        let reply = restore(&hub, &device, body).await;
        assert_eq!(failed(&reply, 400, None), "the body must be {key}");
    }

    let gone = change("t-gone", Some(&kept), None);
    sync(&hub, &device, 0, &[gone]).await;
    let month = 31_i64 * 86_400_000;
    sql(
        &hub,
        &format!("UPDATE records SET deleted_at = deleted_at - {month} WHERE key = 't-gone'"),
    );
    let reply = restore(&hub, &device, r#"{"key":"t-gone"}"#).await;
    assert_eq!(failed(&reply, 404, None), no_record);
}

#[tokio::test]
async fn conflict_copies_and_todoist_files_are_records_and_uploads_stop_once_todoist_is_on() {
    let (hub, device) = start().await;
    let base = open("t-both");
    let pushed = sync(&hub, &device, 0, &[new("t-both", &base)]).await;
    let base = record(&pushed, "t-both")["text"]
        .as_str()
        .unwrap()
        .to_string();
    let edit = |body: &str, edited: &str| {
        let text = base.replace("Text", body);
        json!({"key": "t-both", "base": base, "text": text, "edited": edited})
    };
    sync(&hub, &device, 0, &[edit("first", "2026-12-01T12:00:00Z")]).await;
    let both = sync(&hub, &device, 0, &[edit("second", "2026-12-02T12:00:00Z")]).await;
    assert_eq!(statuses(&both), ["conflict"]);
    let copy = records(&both)
        .iter()
        .map(|r| r["key"].as_str().unwrap())
        .find(|key| key.starts_with("conflict/t-both."))
        .unwrap();
    assert!(copy.ends_with(".md"));
    // The later edit is the task now, and the copy holds the one that lost.
    assert!(text(&both, "t-both").contains("second"));
    assert!(!text(&both, "t-both").contains("first"));
    let lost = text(&both, copy);
    assert!(lost.contains("first") && !lost.contains("second"), "{lost}");

    // A device can only delete a kept version, never write one.
    let mine = sync(&hub, &device, 0, &[new("conflict/mine.md", "text")]).await;
    assert_eq!(statuses(&mine), ["invalid"]);
    assert!(records(&mine)
        .iter()
        .all(|r| r["key"] != "conflict/mine.md"));
    let gone = change(copy, Some(lost), None);
    let dropped = sync(&hub, &device, rev(&both), &[gone]).await;
    assert_eq!(statuses(&dropped), ["accepted"]);
    assert_eq!(records(&dropped).len(), 1, "{dropped}");
    assert_eq!(record(&dropped, copy)["text"], Value::Null);

    let files = json!({"files": {"123": "{\"a\":1}", "status": "{}"}});
    let reply = upload(&hub, &device, &files).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let all = sync(&hub, &device, 0, &[]).await;
    assert_eq!(parsed(&reply), json!({"rev": rev(&all)}));
    assert_eq!(record(&all, "todoist/123")["text"], "{\"a\":1}");
    assert_eq!(record(&all, "todoist/status")["text"], "{}");

    let shape = "the body must be {files: {stem: text}}";
    let plain = "a file stem must be a plain file name";
    for (body, message) in [
        (json!({}), shape),
        (json!([[{}]]), shape),
        (json!({"files": []}), shape),
        (json!({"files": {}, "more": 1}), shape),
        (json!({"files": {"../x": ""}}), plain),
        (json!({"files": {"a/b": ""}}), plain),
        (json!({"files": {".env": ""}}), plain),
        (json!({"files": {"deleted/.x": ""}}), plain),
        (json!({"files": {"": ""}}), plain),
        (json!({"files": {"good": "", "bad stem": ""}}), plain),
        (json!({"files": {"ok": 1}}), "a file must be text"),
        (
            json!({"files": {"ok": {"body": "text"}}}),
            "a file must be text",
        ),
    ] {
        let reply = upload(&hub, &device, &body).await;
        assert_eq!(failed(&reply, 400, None), message, "{body}");
    }
    let duplicate = br#"{"files": {"would-write": "{}"}, "files": {}}"#;
    let reply = exchange(&hub, "PUT", "/sync/todoist/files", &device, duplicate).await;
    assert_eq!(failed(&reply, 400, None), shape);
    assert_eq!(rev(&sync(&hub, &device, 0, &[]).await), rev(&all));

    sql(
        &hub,
        "INSERT OR REPLACE INTO settings (name, value) VALUES ('todoist', \
         '{\"enabled\":true,\"projects\":[],\"interval_secs\":300,\"device\":\"laptop\"}')",
    );
    let reply = upload(&hub, &device, &files).await;
    assert_eq!(
        failed(&reply, 409, None),
        "disable Todoist on the hub before uploading its files"
    );
    let more = json!({"files": {"456": "{}"}});
    failed(&upload(&hub, &device, &more).await, 409, None);
    assert_eq!(rev(&sync(&hub, &device, 0, &[]).await), rev(&all));

    sql(
        &hub,
        "UPDATE settings SET value = replace(value, 'true', 'false') WHERE name = 'todoist'",
    );
    let reply = upload(&hub, &device, &more).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let after = sync(&hub, &device, rev(&all), &[]).await;
    assert_eq!(record(&after, "todoist/456")["text"], "{}");
}

// --- refused requests ---

#[tokio::test]
async fn a_bad_request_or_a_cursor_from_the_future_writes_nothing() {
    let (hub, device) = start().await;
    let shape = "the body must be {since, epoch, request, changes}";
    let good = change("t-a", None, Some("x"));
    let with = |since: Value, epoch: Value, request: Value, changes: Value| {
        json!({"since": since, "epoch": epoch, "request": request, "changes": changes}).to_string()
    };
    let one = |change: Value| with(json!(0), Value::Null, json!("r1"), json!([change]));
    let patched = |name: &str, value: Value| {
        let mut change = good.clone();
        change[name] = value;
        one(change)
    };
    let text = "epoch and request must be text or null";
    let since = "since must be a revision number";
    let list = "changes must be a list of at most 200";
    let id = "request must be an id when there are changes, else null";
    let fields = "a change must be {key, base, text, edited}";
    let values = "key must be text, base and text must be text or null";
    let time = "edited must be an RFC 3339 time";
    let null = Value::Null;
    let cases = [
        ("not json".to_string(), shape),
        ("null".into(), shape),
        ("[]".into(), shape),
        ("{}".into(), shape),
        (
            r#"{"since":0,"epoch":null,"request":null,"changes":[],"x":1}"#.into(),
            shape,
        ),
        (r#"{"since":0,"epoch":null,"request":null}"#.into(), shape),
        (with(json!(0), json!(1), null.clone(), json!([])), text),
        (with(json!(0), null.clone(), json!(1), json!([])), text),
        (
            with(json!(-1), null.clone(), null.clone(), json!([])),
            since,
        ),
        (
            with(json!(1.5), null.clone(), null.clone(), json!([])),
            since,
        ),
        (
            with(json!(1u64 << 53), null.clone(), null.clone(), json!([])),
            since,
        ),
        (with(json!(0), null.clone(), null.clone(), json!({})), list),
        (
            with(
                json!(0),
                null.clone(),
                json!("r1"),
                json!(vec![good.clone(); 201]),
            ),
            list,
        ),
        (with(json!(0), null.clone(), json!("x"), json!([])), id),
        (
            with(json!(0), null.clone(), null.clone(), json!([good])),
            id,
        ),
        (
            with(json!(0), null.clone(), json!("a b"), json!([good])),
            id,
        ),
        (
            with(
                json!(0),
                null.clone(),
                json!("a".repeat(101)),
                json!([good]),
            ),
            id,
        ),
        (
            one(json!({"key": "t-a", "text": "x", "edited": EDITED})),
            fields,
        ),
        (one(json!(1)), fields),
        (patched("deleted", json!("x")), fields),
        (patched("key", json!(1)), values),
        (patched("text", json!(5)), values),
        (patched("base", json!(5)), values),
        (patched("edited", json!("yesterday")), time),
        (patched("edited", json!("2026-12-23 10:00:00Z")), time),
        (patched("edited", json!("2026-13-23T10:00:00Z")), time),
    ];
    for (body, message) in cases {
        let reply = exchange(&hub, "POST", "/sync", &device, body.as_bytes()).await;
        assert_eq!(failed(&reply, 400, None), message, "{body}");
    }
    let huge = one(new("t-a", &"x".repeat(2 << 20)));
    let reply = exchange(&hub, "POST", "/sync", &device, huge.as_bytes()).await;
    assert_eq!(failed(&reply, 413, None), "a sync request is at most 2 MiB");

    let empty = sync(&hub, &device, 0, &[]).await;
    assert!(records(&empty).is_empty(), "{empty}");

    let mut ahead = body(rev(&empty) + 1, &[new("t-a", &open("t-a"))]);
    let reply = post(&hub, &device, &ahead).await;
    assert_eq!(
        failed(&reply, 409, Some("cursor_ahead")),
        "the hub is behind this cursor, so it has lost data"
    );
    ahead["since"] = json!(0);
    ahead["epoch"] = json!("another");
    let reply = post(&hub, &device, &ahead).await;
    assert_eq!(
        failed(&reply, 409, Some("other_hub")),
        "this is not the hub this laptop synced with"
    );
    assert!(records(&sync(&hub, &device, 0, &[]).await).is_empty());
    ahead["epoch"] = empty["epoch"].clone();
    assert_eq!(post(&hub, &device, &ahead).await.status, 200);
}

// --- failures ---

#[tokio::test]
async fn a_change_that_fails_gets_no_revision() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::BeforeCommit) => Err(io::Error::other("broken")),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    let before = rev(&sync(&hub, &device, 0, &[]).await);

    let bad = sync(&hub, &device, 0, &[new("t-bad", "FAIL")]).await;
    assert_eq!(statuses(&bad), ["invalid"]);
    assert_eq!(rev(&bad), before);
    assert!(records(&bad).is_empty());

    switch.store(1, Ordering::SeqCst);
    let request = body(0, &[new("t-a", &open("t-a"))]);
    let reply = post(&hub, &device, &request).await;
    let message = failed(&reply, 500, Some("nothing_stored"));
    assert_eq!(
        message,
        "The hub failed while running this call. Nothing was stored."
    );
    switch.store(0, Ordering::SeqCst);
    let pulled = sync(&hub, &device, 0, &[]).await;
    assert!(records(&pulled).is_empty(), "{pulled}");

    let mixed = [new("t-a", &open("t-a")), new("t-bad", "FAIL")];
    let mixed = sync(&hub, &device, 0, &mixed).await;
    assert_eq!(statuses(&mixed)[1], "invalid");
    assert_eq!(records(&mixed).len(), 1);
    assert_eq!(rev(&mixed), before + 1);
}

#[tokio::test]
async fn a_full_database_returns_507_and_the_same_request_succeeds_after_space_returns() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::BeforeCommit) => Err(io::ErrorKind::StorageFull.into()),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    let request = body(0, &[new("t-a", &open("t-a"))]);
    switch.store(1, Ordering::SeqCst);
    let message = failed(&post(&hub, &device, &request).await, 507, None);
    assert_eq!(message, "the hub's disk is full");
    assert!(records(&sync(&hub, &device, 0, &[]).await).is_empty());

    switch.store(0, Ordering::SeqCst);
    let reply = post(&hub, &device, &request).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(records(&parsed(&reply)).len(), 1);
}

#[tokio::test]
async fn a_full_hub_refuses_growth_but_takes_a_delete() {
    let limit = |bytes| Options {
        max_vault_bytes: Some(bytes),
        ..options(Arc::new(|_| Ok(())))
    };
    let (hub, device) = start_with(limit(1 << 20)).await;
    let big = "x".repeat(600_000);
    let one = new("t-one", &task("t-one", "one", "open", &big));
    let pushed = sync(&hub, &device, 0, &[one]).await;
    let one = record(&pushed, "t-one")["text"]
        .as_str()
        .unwrap()
        .to_string();

    let two = body(0, &[new("t-two", &task("t-two", "two", "open", &big))]);
    let message = failed(&post(&hub, &device, &two).await, 507, None);
    assert_eq!(message, "the hub's storage limit of 1 MiB is reached");
    assert_eq!(records(&sync(&hub, &device, 0, &[]).await).len(), 1);
    sync(&hub, &device, 0, &[new("t-small", &open("t-small"))]).await;

    // Far over a lowered limit, a delete still works and a restore does not.
    let hub = hub.restart(limit(10)).await;
    let gone = change("t-one", Some(&one), None);
    let deleted = sync(&hub, &device, 0, &[gone]).await;
    assert_eq!(record(&deleted, "t-one")["text"], Value::Null);
    let reply = restore(&hub, &device, r#"{"key":"t-one"}"#).await;
    failed(&reply, 507, None);

    let hub = hub.restart(limit(1 << 20)).await;
    let reply = restore(&hub, &device, r#"{"key":"t-one"}"#).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let reply = post(&hub, &device, &two).await;
    failed(&reply, 507, None);
}

#[tokio::test]
async fn a_write_refused_for_a_pending_journal_is_503_and_nothing_stored() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::Apply(_) | Point::AfterCommit) => Err(io::Error::other("volume")),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    switch.store(1, Ordering::SeqCst);
    let first = sync(&hub, &device, 0, &[new("t-a", &open("t-a"))]).await;
    assert_eq!(records(&first).len(), 1);

    let second = body(0, &[new("t-b", &open("t-b"))]);
    let reply = post(&hub, &device, &second).await;
    failed(&reply, 503, Some("nothing_stored"));
    let files = json!({"files": {"1": "{}"}});
    failed(
        &upload(&hub, &device, &files).await,
        503,
        Some("nothing_stored"),
    );
    assert_eq!(records(&sync(&hub, &device, 0, &[]).await).len(), 1);

    switch.store(0, Ordering::SeqCst);
    let reply = post(&hub, &device, &second).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(records(&parsed(&reply)).len(), 2);
}

#[tokio::test]
async fn a_commit_with_an_unknown_outcome_is_not_reported_as_nothing_stored() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::Committed | Point::Reread) => Err(io::Error::other("lost")),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    let request = body(0, &[new("t-a", &open("t-a"))]);
    switch.store(1, Ordering::SeqCst);
    failed(&post(&hub, &device, &request).await, 500, None);
    // While the outcome cannot be read, the retry says nothing about it either.
    failed(&post(&hub, &device, &request).await, 500, None);

    switch.store(0, Ordering::SeqCst);
    let reply = post(&hub, &device, &request).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let reply = parsed(&reply);
    assert_eq!(statuses(&reply).len(), 1);
    assert_eq!(records(&reply).len(), 1);
}

#[tokio::test]
async fn an_unknown_outcome_on_a_full_disk_is_not_a_507() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::Committed) => Err(io::Error::other("lost")),
        (1, Point::Reread) => Err(io::ErrorKind::StorageFull.into()),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    let request = body(0, &[new("t-a", &open("t-a"))]);
    switch.store(1, Ordering::SeqCst);
    // A 507 would tell the laptop that nothing was stored.
    failed(&post(&hub, &device, &request).await, 500, None);
    failed(&post(&hub, &device, &request).await, 500, None);
}

#[tokio::test]
async fn a_cursor_is_compared_with_the_database_not_a_cached_head() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::Committed | Point::Reread) => Err(io::Error::other("lost")),
        (2, Point::Restore) => Err(io::Error::other("stuck")),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    let before = rev(&sync(&hub, &device, 0, &[]).await);
    switch.store(1, Ordering::SeqCst);
    let request = body(before, &[new("t-a", &open("t-a"))]);
    failed(&post(&hub, &device, &request).await, 500, None);

    // The commit landed, and the hub has not read the new head yet.
    switch.store(2, Ordering::SeqCst);
    let reply = post(&hub, &device, &body(before + 1, &[])).await;
    failed(&reply, 500, None);
}

#[tokio::test]
async fn a_delete_marker_uploads_and_is_kept() {
    let (hub, device) = start().await;
    let files = json!({"files": {"deleted/123": "{}"}});
    let reply = upload(&hub, &device, &files).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let kept = hub
        .database()
        .parent()
        .unwrap()
        .join("vault/.shards/todoist/deleted/123.json");
    assert_eq!(fs::read_to_string(kept).unwrap(), "{}");
}

#[tokio::test]
async fn a_failure_inside_the_merge_stores_nothing() {
    let (hub, device) = start().await;
    let mark = format!("t-mark{}", std::process::id());
    let before = rev(&sync(&hub, &device, 0, &[new(&mark, &open(&mark))]).await);
    // A folder in the place of a task file: reading it fails as a broken disk would.
    let stuck = working_folder(&mark).join("t-stuck.md");
    fs::create_dir(&stuck).unwrap();

    let changes = [
        new("t-good", &open("t-good")),
        new("t-stuck", &open("t-stuck")),
    ];
    let reply = post(&hub, &device, &body(0, &changes)).await;
    let message = failed(&reply, 500, Some("nothing_stored"));
    assert_eq!(
        message,
        "The hub failed while running this call. Nothing was stored."
    );
    let pulled = sync(&hub, &device, before, &[]).await;
    assert!(records(&pulled).is_empty(), "{pulled}");
    assert_eq!(rev(&pulled), before);
    let volume = hub.database().parent().unwrap().join("vault");
    assert!(!volume.join("tasks/open/t-good.md").exists());

    fs::remove_dir(&stuck).unwrap();
    let again = sync(&hub, &device, before, &changes).await;
    assert_eq!(records(&again).len(), 2, "{again}");
}

// --- repeated requests ---

#[tokio::test]
async fn a_repeated_request_is_answered_with_the_stored_verdicts_and_applies_nothing() {
    let (hub, token) = start().await;
    let pushed = sync(&hub, &token, 0, &[new("t-a", &open("t-a"))]).await;
    let base = record(&pushed, "t-a")["text"].as_str().unwrap().to_string();
    let appended = format!("{base}more\n");
    let request = body(0, &[change("t-a", Some(&base), Some(&appended))]);
    let first = parsed(&post(&hub, &token, &request).await);

    let agent = agent(&hub).await;
    let update = json!({"task_id": "t-a", "title": "Changed since"});
    call(&hub, &agent, "shards_task_update", update).await;
    let since = rev(&sync(&hub, &token, 0, &[]).await);
    let again = parsed(&post(&hub, &token, &request).await);
    assert_eq!(again["results"], first["results"]);
    assert_eq!(rev(&again), since);
    assert!(text(&again, "t-a").contains("Changed since"));

    // The same device with a new token finds the verdicts.
    let renewed = device(&hub, "laptop").await;
    let again = parsed(&post(&hub, &renewed, &request).await);
    assert_eq!(again["results"], first["results"]);
    assert_eq!(rev(&again), since);

    let other = device(&hub, "desktop").await;
    let reply = post(&hub, &other, &request).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let text = record(&parsed(&reply), "t-a")["text"].clone();
    assert_eq!(text.as_str().unwrap().matches("more").count(), 1);
}

#[tokio::test]
async fn a_repeated_request_after_a_crash_after_the_commit_does_not_apply_twice() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::AfterCommit) => panic!("crash"),
        _ => Ok(()),
    });
    let (hub, device) = start_with(options(faults)).await;
    let pushed = sync(&hub, &device, 0, &[new("t-a", &open("t-a"))]).await;
    let base = text(&pushed, "t-a").to_string();
    let appended = format!("{base}more\n");
    let request = body(0, &[change("t-a", Some(&base), Some(&appended))]);
    switch.store(1, Ordering::SeqCst);
    failed(&post(&hub, &device, &request).await, 500, None);
    switch.store(0, Ordering::SeqCst);
    let before = rev(&sync(&hub, &device, 0, &[]).await);
    assert_eq!(before, rev(&pushed) + 1);

    let reply = post(&hub, &device, &request).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let reply = parsed(&reply);
    assert_eq!(statuses(&reply), ["accepted"]);
    assert_eq!(rev(&reply), before);
    assert_eq!(text(&reply, "t-a").matches("more").count(), 1);
}

#[tokio::test]
async fn a_kept_text_that_differs_from_the_one_sent_gets_a_revision_even_if_no_file_changed() {
    let (hub, device) = start().await;
    let pushed = sync(&hub, &device, 0, &[new("t-a", &open("t-a"))]).await;
    let held = record(&pushed, "t-a")["text"].as_str().unwrap().to_string();

    let older = open("t-a").replace("title: t-a", "title: older");
    let stale = json!({"key": "t-a", "base": older, "text": older, "edited": EDITED});
    let merged = sync(&hub, &device, rev(&pushed), &[stale]).await;
    assert_eq!(statuses(&merged), ["merged"]);
    assert_eq!(rev(&merged), rev(&pushed) + 1);
    assert_eq!(record(&merged, "t-a")["text"], held.as_str());

    let same = change("t-a", Some(&held), Some(&held));
    let accepted = sync(&hub, &device, rev(&merged), &[same]).await;
    assert_eq!(statuses(&accepted), ["accepted"]);
    assert_eq!(rev(&accepted), rev(&merged));
    assert!(records(&accepted).is_empty());

    // A delete of an older text loses against the edit, and writes nothing.
    let agent = agent(&hub).await;
    let update = json!({"task_id": "t-a", "title": "Newer"});
    call(&hub, &agent, "shards_task_update", update).await;
    let newer = sync(&hub, &device, rev(&accepted), &[]).await;
    let stale = change("t-a", Some(&held), None);
    let kept = sync(&hub, &device, rev(&newer), &[stale]).await;
    assert_eq!(statuses(&kept), ["merged"]);
    assert_eq!(rev(&kept), rev(&newer) + 1);
    assert_eq!(text(&kept, "t-a"), text(&newer, "t-a"));

    // The core puts a removed task line back, and the laptop hears it.
    let held = text(&kept, "t-a").to_string();
    let without: Vec<&str> = held.split('\n').filter(|l| !l.starts_with("- [")).collect();
    let without = without.join("\n");
    assert_ne!(without, held);
    let cut = change("t-a", Some(&held), Some(&without));
    let cut = sync(&hub, &device, rev(&kept), &[cut]).await;
    assert_eq!(statuses(&cut), ["merged"]);
    assert_eq!(rev(&cut), rev(&kept) + 1);
    assert_eq!(text(&cut, "t-a"), held);

    // Only the layout differs: `accepted` and no file written, yet the laptop must hear the text.
    let spaced = change("t-a", Some(&held), Some(&format!("{held}\n\n")));
    let spaced = sync(&hub, &device, rev(&cut), &[spaced]).await;
    assert_eq!(statuses(&spaced), ["accepted"]);
    assert_eq!(rev(&spaced), rev(&cut) + 1);
    assert_eq!(text(&spaced, "t-a"), held);
}

#[tokio::test]
async fn revisions_survive_a_restart() {
    let (hub, device) = start().await;
    let pushed = sync(&hub, &device, 0, &[new("t-a", &open("t-a"))]).await;
    let hub = hub.restart(options(Arc::new(|_| Ok(())))).await;
    let again = sync(&hub, &device, 0, &[]).await;
    assert_eq!(rev(&again), rev(&pushed));
    assert_eq!(again["epoch"], pushed["epoch"]);
    assert_eq!(again["records"], pushed["records"]);
    let next = sync(&hub, &device, rev(&again), &[new("t-b", &open("t-b"))]).await;
    assert_eq!(rev(&next), rev(&pushed) + 1);
}

// --- gzip ---

/// Forward one connection to the hub and keep the bytes of both directions.
async fn forward(listener: TcpListener, hub: std::net::SocketAddr, seen: [Arc<Mutex<Vec<u8>>>; 2]) {
    let (client, _) = listener.accept().await.unwrap();
    let server = TcpStream::connect(hub).await.unwrap();
    let (from_client, to_client) = client.into_split();
    let (from_server, to_server) = server.into_split();
    let [up, down] = seen;
    async fn pipe(
        mut from: tokio::net::tcp::OwnedReadHalf,
        mut to: tokio::net::tcp::OwnedWriteHalf,
        seen: Arc<Mutex<Vec<u8>>>,
    ) {
        let mut chunk = [0; 4096];
        while let Ok(n @ 1..) = from.read(&mut chunk).await {
            seen.lock().unwrap().extend_from_slice(&chunk[..n]);
            if to.write_all(&chunk[..n]).await.is_err() {
                break;
            }
        }
    }
    tokio::join!(
        pipe(from_client, to_server, up),
        pipe(from_server, to_client, down)
    );
}

fn head_of(bytes: &[u8]) -> String {
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase()
}

#[tokio::test]
async fn a_gzipped_reply_round_trips_through_the_real_client() {
    let (hub, token) = start().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: [Arc<Mutex<Vec<u8>>>; 2] = Default::default();
    let task = tokio::spawn(forward(listener, hub.addr, seen.clone()));
    let text = self::task("t-a", "Zipped", "open", &"word ".repeat(200));
    let request = SyncRequest {
        since: 0,
        epoch: None,
        request: Some(request_id()),
        changes: vec![Change {
            key: "t-a".into(),
            base: None,
            text: Some(text),
            edited: EDITED.into(),
            deleted: None,
        }],
    };
    let reply = tokio::task::spawn_blocking(move || {
        Client::new(&url, &token, Duration::from_secs(10)).sync(&request)
    })
    .await
    .unwrap()
    .unwrap();
    task.abort();

    assert_eq!(reply.records.len(), 1);
    assert_eq!(reply.records[0].key, "t-a");
    assert!(reply.records[0].text.as_deref().unwrap().contains("Zipped"));
    let sent = head_of(&seen[0].lock().unwrap());
    let got = head_of(&seen[1].lock().unwrap());
    assert!(sent.contains("accept-encoding: gzip"), "{sent}");
    assert!(got.contains("content-encoding: gzip"), "{got}");
}

#[tokio::test]
async fn memory_sync_is_opt_in_separate_replayable_and_visible_to_authorized_mcp() {
    let (hub, legacy) = start().await;
    let token = admin(
        &hub,
        "POST",
        "tokens",
        json!({"device":"trusted","memories":true}),
    )
    .await;
    let trusted = token["token"].as_str().unwrap();
    let route = "/sync/memories";
    for method in ["GET", "POST"] {
        assert_eq!(
            exchange(&hub, method, route, &legacy, b"").await.status,
            403
        );
    }
    assert_eq!(
        parsed(&exchange(&hub, "GET", route, trusted, b"").await)["memory_sync"],
        1
    );
    let doc = "---\nid: m-alpha\ntype: memory\ntitle: First lesson\nowner: bot\nscope: private\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\ncustom: retained\n---\n\n  indented\n\nbody  \n";
    let upload = body(0, &[new("m-alpha", doc)]);
    assert_eq!(post(&hub, &legacy, &upload).await.status, 400);
    let raw = upload.to_string();
    let reply = exchange(&hub, "POST", route, trusted, raw.as_bytes()).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let first = parsed(&reply);
    assert_eq!(statuses(&first), ["accepted"], "{first}");
    assert_eq!(text(&first, "m-alpha"), doc);
    let replay = exchange(&hub, "POST", route, trusted, raw.as_bytes()).await;
    assert_eq!(parsed(&replay), first);
    let agent = admin(
        &hub,
        "POST",
        "tokens",
        json!({"agent":"bot","spaces":["memories"]}),
    )
    .await;
    let agent = agent["token"].as_str().unwrap();
    let read = call(
        &hub,
        agent,
        "shards_memory_get",
        json!({"target":"m-alpha"}),
    )
    .await;
    assert!(read.to_string().contains("indented"));
    call(
        &hub,
        agent,
        "shards_memory_append",
        json!({"target":"m-alpha","text":"from the hub"}),
    )
    .await;
    let pull = body(rev(&first), &[]).to_string();
    let second = parsed(&exchange(&hub, "POST", route, trusted, pull.as_bytes()).await);
    let edited = text(&second, "m-alpha");
    assert!(edited.contains("from the hub"));
    let delete = body(rev(&second), &[change("m-alpha", Some(edited), None)]).to_string();
    let deleted = parsed(&exchange(&hub, "POST", route, trusted, delete.as_bytes()).await);
    assert_eq!(statuses(&deleted), ["accepted"]);
    assert!(record(&deleted, "m-alpha")["text"].is_null());
    let restore = json!({"key":"m-alpha"}).to_string();
    assert_eq!(
        exchange(&hub, "POST", "/sync/restore", &legacy, restore.as_bytes())
            .await
            .status,
        403
    );
    let tasks = sync(&hub, &legacy, 0, &[]).await;
    assert_eq!(rev(&tasks), 0);
    assert!(records(&tasks).is_empty());
}

#[tokio::test]
async fn memory_replicas_backfill_edit_and_delete_across_two_linked_devices() {
    let (hub, _) = start().await;
    let mut credentials = vec![];
    for name in ["west", "east"] {
        let issued = admin(
            &hub,
            "POST",
            "tokens",
            json!({"device":name,"memories":true}),
        )
        .await;
        credentials.push(issued["token"].as_str().unwrap().to_string());
    }
    let url = format!("http://{}", hub.addr);
    tokio::task::spawn_blocking(move || {
        let [west, east] = &credentials[..] else {unreachable!()};
        let replica = |token:&str| {
            let tmp=tempfile::tempdir().unwrap();
            let mut cfg=shards::config::from_table(&toml::Table::new(),Some(tmp.path())).unwrap();
            cfg.sync.hub=Some(url.clone());
            cfg.sync.memories=true;
            let client=Client::new(&url,token,Duration::from_secs(8)).with_memories(true);
            let dir=tmp.path().join("memories");
            fs::create_dir_all(&dir).unwrap();
            let run=move || {
                let report=shards::sync::memory_pass::run(&cfg,&client,Default::default()).unwrap();
                assert!(report.refused.is_empty(),"{:?}",report.refused);
            };
            (tmp,dir.join("m-test.md"),run)
        };
        let (_a,path_a,a)=replica(west);
        let (_b,path_b,b)=replica(east);
        let doc = "---\nid: m-test\ntype: memory\ntitle: First lesson\nowner: bot\nscope: private\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\ncustom: retained\n---\n\n  indented\n\nbody  \n";
        fs::write(&path_a,doc).unwrap();
        a(); b();
        assert_eq!(fs::read_to_string(&path_b).unwrap(),doc);
        let edited = doc.replace("body","body from east");
        fs::write(&path_b,&edited).unwrap();
        b(); a();
        assert_eq!(fs::read_to_string(&path_a).unwrap(),edited);
        fs::remove_file(&path_a).unwrap();
        a(); b(); b(); a();
        assert!(!path_a.exists() && !path_b.exists());
    }).await.unwrap();
}

fn memory(id: &str, body: &str) -> String {
    format!("---\nid: {id}\ntype: memory\ntitle: Lesson\nowner: bot\nscope: private\ncreated: {EDITED}\nupdated: {EDITED}\n---\n\n{body}\n")
}

async fn memory_device(hub: &TestHub, name: &str) -> String {
    admin(
        hub,
        "POST",
        "tokens",
        json!({"device": name, "memories": true}),
    )
    .await["token"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn memory_post(hub: &TestHub, token: &str, request: &Value) -> Reply {
    exchange(
        hub,
        "POST",
        "/sync/memories",
        token,
        request.to_string().as_bytes(),
    )
    .await
}

async fn memory_sync(hub: &TestHub, token: &str, since: u64, changes: &[Value]) -> Value {
    let response = memory_post(hub, token, &body(since, changes)).await;
    assert_eq!(response.status, 200, "{response:?}");
    parsed(&response)
}

async fn replica_pass(hub: &TestHub, token: &str, root: &Path) -> shards::error::Result<Report> {
    let url = format!("http://{}", hub.addr);
    let token = token.to_string();
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut cfg = shards::config::from_table(&toml::Table::new(), Some(&root))?;
        cfg.sync.hub = Some(url.clone());
        cfg.sync.memories = true;
        let client = Client::new(&url, &token, Duration::from_secs(8)).with_memories(true);
        shards::sync::memory_pass::run(&cfg, &client, Default::default())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn memory_replica_keeps_its_request_across_an_interruption_and_lost_acknowledgment() {
    let (faults, switch) = switched(|on, point| match (on, point) {
        (1, Point::BeforeCommit) | (2, Point::AfterCommit) => panic!("interrupted sync"),
        _ => Ok(()),
    });
    let (hub, _) = start_with(options(faults)).await;
    let token = memory_device(&hub, "replica").await;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let folder = root.join("memories");
    fs::create_dir(&folder).unwrap();
    replica_pass(&hub, &token, root).await.unwrap();
    let state = root.join(".shards/sync/memories");
    let pending = state.join("request.json");
    let local = folder.join("m-pending.md");
    let first = memory("m-pending", "First edit");
    fs::write(&local, &first).unwrap();

    switch.store(1, Ordering::SeqCst);
    assert!(replica_pass(&hub, &token, root).await.is_err());
    let saved = fs::read(&pending).unwrap();
    let request: SyncRequest = serde_json::from_slice(&saved).unwrap();
    assert!(request.request.is_some());
    assert_eq!(request.changes[0].text.as_deref(), Some(first.as_str()));
    assert_eq!(rev(&memory_sync(&hub, &token, 0, &[]).await), 0);

    switch.store(2, Ordering::SeqCst);
    assert!(replica_pass(&hub, &token, root).await.is_err());
    assert_eq!(fs::read(&pending).unwrap(), saved);
    let db = rusqlite::Connection::open(hub.database()).unwrap();
    let stored: String = db
        .query_row("SELECT id FROM requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(Some(stored), request.request);
    assert_eq!(shards_server::db::memory_head(&db).unwrap(), 1);

    switch.store(0, Ordering::SeqCst);
    let latest = memory("m-pending", "A local edit after the reply was lost");
    fs::write(&local, &latest).unwrap();
    let report = replica_pass(&hub, &token, root).await.unwrap();
    assert_eq!(report.sent, 2);
    assert_eq!(report.conflicts, 0);
    assert!(!pending.exists());
    assert_eq!(fs::read_to_string(&local).unwrap(), latest);
    let pulled = memory_sync(&hub, &token, 0, &[]).await;
    assert_eq!(rev(&pulled), 2);
    assert_eq!(text(&pulled, "m-pending"), latest);
}

#[tokio::test]
async fn memory_replica_recovers_between_file_base_and_cursor_writes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let folder = root.join("memories");
    fs::create_dir(&folder).unwrap();
    let state = root.join(".shards/sync/memories");
    let base = state.join("base/m-target.json");
    let cursor = state.join("cursor.json");
    let switch = Arc::new(AtomicU8::new(0));
    let faults: Faults = {
        let (switch, base, cursor) = (switch.clone(), base.clone(), cursor.clone());
        Arc::new(move |point| {
            if matches!(point, Point::AfterCommit) {
                let path = match switch.swap(0, Ordering::SeqCst) {
                    1 => &base,
                    2 => &cursor,
                    _ => return Ok(()),
                };
                fs::rename(path, path.with_extension("backup"))?;
                fs::create_dir(path)?;
            }
            Ok(())
        })
    };
    let (hub, _) = start_with(options(faults)).await;
    let token = memory_device(&hub, "replica").await;
    let writer = memory_device(&hub, "writer").await;
    let first = memory("m-target", "First body");
    let second = memory("m-target", "Second body");
    let third = memory("m-target", "Third body");
    let fourth = memory("m-target", "Fourth body");
    let key = "m-target";
    let local = folder.join("m-target.md");
    memory_sync(&hub, &writer, 0, &[new(key, &first)]).await;
    replica_pass(&hub, &token, root).await.unwrap();
    let initial_cursor = fs::read(&cursor).unwrap();
    let initial_base = fs::read(&base).unwrap();

    memory_sync(
        &hub,
        &writer,
        0,
        &[change(key, Some(&first), Some(&second))],
    )
    .await;
    // The local upload commits after the scan but before the pulled revision is applied.
    fs::write(folder.join("m-local.md"), memory("m-local", "Local memory")).unwrap();
    switch.store(1, Ordering::SeqCst);
    assert!(replica_pass(&hub, &token, root).await.is_err());
    assert_eq!(fs::read_to_string(&local).unwrap(), second);
    assert_eq!(fs::read(&cursor).unwrap(), initial_cursor);
    assert_eq!(
        fs::read(base.with_extension("backup")).unwrap(),
        initial_base
    );
    assert!(state.join("applying.json").is_file());
    fs::remove_dir(&base).unwrap();
    fs::rename(base.with_extension("backup"), &base).unwrap();

    let advanced = memory_sync(
        &hub,
        &writer,
        0,
        &[change(key, Some(&second), Some(&third))],
    )
    .await;
    let report = replica_pass(&hub, &token, root).await.unwrap();
    assert_eq!(report.sent, 0);
    assert_eq!(report.conflicts, 0);
    assert_eq!(fs::read_to_string(&local).unwrap(), third);
    assert_eq!(
        rev(&memory_sync(&hub, &writer, 0, &[]).await),
        rev(&advanced)
    );

    memory_sync(
        &hub,
        &writer,
        0,
        &[change(key, Some(&third), Some(&fourth))],
    )
    .await;
    fs::write(
        folder.join("m-local.md"),
        memory("m-local", "Another local edit"),
    )
    .unwrap();
    switch.store(2, Ordering::SeqCst);
    assert!(replica_pass(&hub, &token, root).await.is_err());
    assert_eq!(fs::read_to_string(&local).unwrap(), fourth);
    let fourth_base: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
    assert_eq!(fourth_base["text"], fourth);
    assert!(!state.join("applying.json").exists());
    fs::remove_dir(&cursor).unwrap();
    fs::rename(cursor.with_extension("backup"), &cursor).unwrap();
    let report = replica_pass(&hub, &token, root).await.unwrap();
    assert_eq!((report.sent, report.written, report.unsynced), (0, 0, 0));
    let reached: Value = serde_json::from_slice(&fs::read(&cursor).unwrap()).unwrap();
    assert_eq!(
        reached["rev"],
        rev(&memory_sync(&hub, &writer, 0, &[]).await)
    );
}
#[tokio::test]
async fn memory_journal_restarts_at_each_volume_boundary_with_its_original_verdict() {
    for boundary in 1..=3 {
        let (faults, switch) = switched(|on, point| match (on, point) {
            (1, Point::AfterCommit) | (2, Point::Apply(1)) | (3, Point::BeforeClear) => {
                panic!("interrupted journal")
            }
            _ => Ok(()),
        });
        let (hub, _) = start_with(options(faults)).await;
        let token = memory_device(&hub, "replica").await;
        let original = memory("m-old", "Keep this body only for the restore window");
        let saved = memory("m-new", "New memory");
        let first = memory_sync(&hub, &token, 0, &[new("m-old", &original)]).await;
        let request = body(
            rev(&first),
            &[new("m-new", &saved), change("m-old", Some(&original), None)],
        );
        switch.store(boundary, Ordering::SeqCst);
        failed(&memory_post(&hub, &token, &request).await, 500, None);

        let db_path = hub.database();
        let folder = db_path.parent().unwrap().join("vault/memories");
        let journal_count = || {
            let db = rusqlite::Connection::open(&db_path).unwrap();
            db.query_row("SELECT count(*) FROM journal", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        assert_eq!(journal_count(), 2);
        let volume_changes = usize::from(folder.join("m-new.md").is_file())
            + usize::from(!folder.join("m-old.md").exists());
        assert_eq!(volume_changes, usize::from(boundary - 1));

        let hub = hub.restart(options(Arc::new(|_| Ok(())))).await;
        assert_eq!(journal_count(), 0);
        assert_eq!(fs::read_to_string(folder.join("m-new.md")).unwrap(), saved);
        assert!(!folder.join("m-old.md").exists());
        let replay = memory_post(&hub, &token, &request).await;
        assert_eq!(replay.status, 200, "{replay:?}");
        let replay = parsed(&replay);
        assert_eq!(statuses(&replay), ["accepted", "accepted"]);
        assert_eq!(rev(&replay), rev(&first) + 2);
        assert_eq!(text(&replay, "m-new"), saved);
        assert!(record(&replay, "m-old")["text"].is_null());
    }
}

#[tokio::test]
async fn memory_tombstone_survives_restore_expiry_and_offline_rejoin() {
    let (hub, task_only) = start().await;
    let online = memory_device(&hub, "online").await;
    let offline = memory_device(&hub, "offline").await;
    let key = "m-gone";
    let original = memory(key, "Private text that expires");
    let created = memory_sync(&hub, &online, 0, &[new(key, &original)]).await;
    let deletion = change(key, Some(&original), None);
    let deleted = memory_sync(
        &hub,
        &online,
        rev(&created),
        std::slice::from_ref(&deletion),
    )
    .await;
    assert!(record(&deleted, key)["text"].is_null());

    let restore_request = r#"{"key":"m-gone"}"#;
    assert_eq!(restore(&hub, &task_only, restore_request).await.status, 403);
    assert_eq!(restore(&hub, &online, restore_request).await.status, 200);
    let restored = memory_sync(&hub, &online, rev(&deleted), &[]).await;
    assert_eq!(text(&restored, key), original);
    let deleted = memory_sync(
        &hub,
        &online,
        rev(&restored),
        std::slice::from_ref(&deletion),
    )
    .await;
    assert!(record(&deleted, key)["text"].is_null());
    sql(
        &hub,
        "UPDATE records SET deleted_at = 0 WHERE key = 'm-gone'",
    );
    let hub = hub.restart(options(Arc::new(|_| Ok(())))).await;
    assert_eq!(restore(&hub, &online, restore_request).await.status, 404);

    let stale = change(key, Some(&original), Some(&original));
    let stale = memory_sync(&hub, &offline, rev(&created), &[stale]).await;
    assert_eq!(statuses(&stale), ["merged"]);
    assert!(record(&stale, key)["text"].is_null());
    let db = rusqlite::Connection::open(hub.database()).unwrap();
    let bytes: Option<Vec<u8>> = db
        .query_row("SELECT last FROM records WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(bytes.is_none());
    let changed = memory(key, "Edited offline after the delete");
    let edited = memory_sync(
        &hub,
        &offline,
        rev(&created),
        &[change(key, Some(&original), Some(&changed))],
    )
    .await;
    assert_eq!(statuses(&edited), ["conflict"]);
    assert!(record(&edited, key)["text"].is_null());
    let copy = records(&edited)
        .iter()
        .find(|row| {
            row["key"]
                .as_str()
                .unwrap()
                .starts_with("memory-conflict/m-gone.")
        })
        .unwrap();
    assert_eq!(copy["text"], changed);
    let repeated = memory_sync(&hub, &offline, rev(&edited), &[deletion]).await;
    assert_eq!(rev(&repeated), rev(&edited));
    assert!(records(&repeated).is_empty());
    assert!(records(&sync(&hub, &task_only, 0, &[]).await).is_empty());
}

#[tokio::test]
async fn compact_live_link_is_exclusive_and_never_forwards_a_bearer() {
    let (hub, ordinary) = start().await;
    let device = admin(
        &hub,
        "POST",
        "tokens",
        json!({"device":"live","days":1,"forwarding":true}),
    )
    .await;
    let device = device["token"].as_str().unwrap();
    let key=admin(&hub,"POST","tokens",json!({"agent":"bot","spaces":["tasks","notes"],"access":"write","days":1,"profile":"compact"})).await;
    let key = key["token"].as_str().unwrap();
    let lease = "a".repeat(32);
    let path = "/sync/forward";
    let poll = json!({"op":"poll","lease":lease}).to_string();
    assert_eq!(
        exchange(&hub, "POST", path, &ordinary, poll.as_bytes())
            .await
            .status,
        403
    );
    let rpc = json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"shards_note_query","arguments":{"op":"list"}}});
    let offline = exchange(&hub, "POST", "/mcp", key, rpc.to_string().as_bytes()).await;
    assert!(offline.body.contains("vault_unavailable"), "{offline:?}");
    assert!(offline.body.contains("not_started"));
    let partial = call(&hub, key, "shards_search", json!({"query":"test"})).await;
    assert_eq!(partial["missing_spaces"], json!(["notes"]));
    let ready = exchange(&hub, "POST", path, device, poll.as_bytes()).await;
    assert_eq!(ready.status, 200, "{ready:?}");
    assert_eq!(
        exchange(
            &hub,
            "POST",
            path,
            device,
            poll.replace(&lease, &"b".repeat(32)).as_bytes()
        )
        .await
        .status,
        409
    );
    let emulate = async {
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(15)).await;
            let response = exchange(&hub, "POST", path, device, poll.as_bytes()).await;
            let job = parsed(&response);
            if job["id"].is_null() {
                continue;
            }
            assert_eq!(job["tool"], "shards_note_new");
            assert!(!response.body.contains(key));
            for op in ["start", "complete"] {
                let body = json!({"op":op,"lease":lease,"id":job["id"],"result":shards::mcp::errors::success(&json!([{"id":"n-linked"}]),true)});
                let reply = exchange(&hub, "POST", path, device, body.to_string().as_bytes()).await;
                assert_eq!(parsed(&reply)["ok"], true, "{reply:?}");
            }
            return;
        }
        panic!("no forwarded request")
    };
    let mut write = json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{
        "name":"shards_note_write","arguments":{"op":"create","title":"Test","note_type":"note","body":"body"},
        "_meta":{"shards/requestId":"1234567890abcdef1234567890abcdef"}
    }});
    let body = write.to_string();
    let (result, ()) = tokio::join!(
        exchange(&hub, "POST", "/mcp", key, body.as_bytes()),
        emulate
    );
    assert!(result.body.contains("n-linked"), "{result:?}");
    let duplicate = exchange(&hub, "POST", "/mcp", key, body.as_bytes()).await;
    assert!(
        duplicate.body.contains("already_dispatched"),
        "{duplicate:?}"
    );
    write["params"]["_meta"]["shards/outcome"] = true.into();
    let body = write.to_string();
    let lookup = exchange(&hub, "POST", "/mcp", key, body.as_bytes()).await;
    assert_eq!(
        parsed(&lookup)["result"]["structuredContent"]["outcome"],
        "completed",
        "{lookup:?}"
    );
    let second = admin(
        &hub,
        "POST",
        "tokens",
        json!({"agent":"other","spaces":["notes"],"profile":"compact"}),
    )
    .await;
    let denied = exchange(
        &hub,
        "POST",
        "/mcp",
        second["token"].as_str().unwrap(),
        body.as_bytes(),
    )
    .await;
    assert!(!denied.body.contains("completed"));
    assert_eq!(parsed(&denied)["result"]["isError"], true);
    write["params"]["arguments"]["title"] = "Changed".into();
    let changed = exchange(&hub, "POST", "/mcp", key, write.to_string().as_bytes()).await;
    assert_eq!(parsed(&changed)["result"]["isError"], true);
    assert!(!changed.body.contains("completed"));
}

#[tokio::test]
async fn incomplete_attachment_recovers_after_restart_without_rewriting_the_parent() {
    let (mut hub, _) = start().await;
    let token = admin(
        &hub,
        "POST",
        "tokens",
        json!({"device":"live","forwarding":true}),
    )
    .await;
    let device = token["token"].as_str().unwrap();
    let grant = admin(
        &hub,
        "POST",
        "tokens",
        json!({"agent":"bot","spaces":["tasks","assets"],"profile":"compact"}),
    )
    .await;
    let key = grant["token"].as_str().unwrap();
    let task = call(
        &hub,
        key,
        "shards_task_create",
        json!({"title":"Attach once"}),
    )
    .await;
    let mut rpc = json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{
        "name":"shards_asset_attach","arguments":{"asset_id":"a-123456","target":task["id"]},
        "_meta":{"shards/requestId":"1234567890abcdef1234567890abcdef"}
    }});
    let lease = "c".repeat(32);
    let path = "/sync/forward";
    let poll = json!({"op":"poll","lease":lease}).to_string();
    for recover in [false, true] {
        if recover {
            hub = hub.restart(options(Arc::new(|_| Ok(())))).await;
            rpc["params"]["_meta"]["shards/reconcile"] = true.into();
        }
        let ready = exchange(&hub, "POST", path, device, poll.as_bytes()).await;
        assert_eq!(ready.status, 200);
        let emulate = async {
            for phase in [
                "shards_internal_asset_reserve",
                "shards_internal_asset_finalize",
            ] {
                let mut job = Value::Null;
                for _ in 0..50 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    job = parsed(&exchange(&hub, "POST", path, device, poll.as_bytes()).await);
                    if !job["id"].is_null() {
                        break;
                    }
                }
                assert_eq!(job["tool"], phase, "{job}");
                let result = if phase.ends_with("reserve") {
                    shards::mcp::errors::success(
                        &json!({"asset_id":"a-123456","blob":"a-123456.txt","revision":"a".repeat(64)}),
                        false,
                    )
                } else if recover {
                    shards::mcp::errors::success(
                        &json!({"asset_id":"a-123456","linked":true}),
                        false,
                    )
                } else {
                    shards::mcp::errors::failure_envelope(&json!({"kind":"unavailable"}))
                };
                for op in ["start", "complete"] {
                    let body = json!({"op":op,"lease":lease,"id":job["id"],"result":result});
                    let reply =
                        exchange(&hub, "POST", path, device, body.to_string().as_bytes()).await;
                    assert_eq!(reply.status, 200, "{reply:?}");
                }
            }
        };
        let request = rpc.to_string();
        let (reply, ()) = tokio::join!(
            exchange(&hub, "POST", "/mcp", key, request.as_bytes()),
            emulate
        );
        if recover {
            assert_eq!(
                parsed(&reply)["result"]["structuredContent"]["linked"],
                true,
                "{reply:?}"
            );
        } else {
            assert!(reply.body.contains("partial_attachment"), "{reply:?}");
        }
        let parent = call(
            &hub,
            key,
            "shards_task_query",
            json!({"op":"get","id":task["id"]}),
        )
        .await;
        assert_eq!(
            parent["body"]
                .as_str()
                .unwrap()
                .matches("![[a-123456.txt]]")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn both_streams_reject_ambiguous_envelopes_and_changes_before_writing() {
    let (hub, _) = start().await;
    let device = memory_device(&hub, "typed").await;
    for (route, key, text) in [
        ("/sync", "t-a", open("t-a")),
        ("/sync/memories", "m-a", memory("m-a", "A memory")),
    ] {
        let item = new(key, &text).to_string();
        let body = format!(r#"{{"since":0,"epoch":null,"request":"test","changes":[{item}]}}"#);
        for invalid in [
            body.replacen("\"since\":0", "\"since\":1,\"since\":0", 1),
            body.replacen("\"key\":", "\"key\":null,\"key\":", 1),
            format!(r#"[0,null,"test",[{item}]]"#),
            body.replace(&item, &format!(r#"["{key}",null,null,"{EDITED}"]"#)),
            format!("{body} null"),
        ] {
            let response = exchange(&hub, "POST", route, &device, invalid.as_bytes()).await;
            assert_eq!(response.status, 400, "{route} {response:?}");
        }
        let empty = exchange(
            &hub,
            "POST",
            route,
            &device,
            br#"{"since":0,"epoch":null,"request":null,"changes":[]}"#,
        )
        .await;
        assert_eq!(empty.status, 200);
        assert!(records(&parsed(&empty)).is_empty());
        assert_eq!(
            exchange(&hub, "POST", route, &device, body.as_bytes())
                .await
                .status,
            200
        );
    }
}
