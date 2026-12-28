#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use shards::sync::client::{Client, SyncRequest};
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
    let agent = json!({"agent": "bot", "spaces": ["tasks"], "access": "write", "days": 1});
    let agent = admin(&hub, "POST", "tokens", agent).await;
    let agent = agent["token"].as_str().unwrap();
    let before = rev(&sync(&hub, &device, 0, &[]).await);

    let params = json!({"name": "shards_task_new", "arguments": {"title": "Ship it"}});
    let rpc = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let reply = exchange(&hub, "POST", "/mcp", agent, rpc.to_string().as_bytes()).await;
    assert_eq!(reply.status, 200, "{reply:?}");

    let pulled = sync(&hub, &device, before, &[]).await;
    assert_eq!(records(&pulled).len(), 1, "{pulled}");
    assert_eq!(rev(&pulled), before + 1);
    assert!(records(&pulled)[0]["text"]
        .as_str()
        .unwrap()
        .contains("Ship it"));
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

    let mut seen: Vec<String> = Vec::new();
    let mut since = 0;
    let mut late = false;
    loop {
        let page = sync(&hub, &device, since, &[]).await;
        seen.extend(
            records(&page)
                .iter()
                .map(|r| r["key"].as_str().unwrap().into()),
        );
        since = rev(&page);
        if !late {
            sync(&hub, &device, since, &[new("t-late", &open("t-late"))]).await;
            late = true;
        }
        if page["more"] == false {
            break;
        }
    }
    let total = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), total);
    assert_eq!(seen.len(), 521);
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
    for body in ["{}", "null", "not json", r#"{"key":1}"#] {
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

    let mine = sync(&hub, &device, 0, &[new("conflict/mine.md", "text")]).await;
    assert_eq!(statuses(&mine), ["invalid"]);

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
        (json!({"files": []}), shape),
        (json!({"files": {}, "more": 1}), shape),
        (json!({"files": {"../x": ""}}), plain),
        (json!({"files": {"a/b": ""}}), plain),
        (json!({"files": {".env": ""}}), plain),
        (json!({"files": {"deleted/.x": ""}}), plain),
        (json!({"files": {"": ""}}), plain),
        (json!({"files": {"good": "", "bad stem": ""}}), plain),
        (json!({"files": {"ok": 1}}), "a file must be text"),
    ] {
        let reply = upload(&hub, &device, &body).await;
        assert_eq!(failed(&reply, 400, None), message, "{body}");
    }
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
    assert!(message.contains("storage limit of 1024 MiB"), "{message}");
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

// --- repeated requests ---

#[tokio::test]
async fn a_repeated_request_is_answered_with_the_stored_verdicts_and_applies_nothing() {
    let (hub, token) = start().await;
    let pushed = sync(&hub, &token, 0, &[new("t-a", &open("t-a"))]).await;
    let base = record(&pushed, "t-a")["text"].as_str().unwrap().to_string();
    let appended = format!("{base}more\n");
    let request = body(0, &[change("t-a", Some(&base), Some(&appended))]);
    let first = parsed(&post(&hub, &token, &request).await);

    // The same device with a new token finds the verdicts.
    let renewed = device(&hub, "laptop").await;
    let again = parsed(&post(&hub, &renewed, &request).await);
    assert_eq!(again["results"], first["results"]);
    assert_eq!(rev(&again), rev(&first));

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
    let request = body(0, &[new("t-a", &open("t-a"))]);
    switch.store(1, Ordering::SeqCst);
    failed(&post(&hub, &device, &request).await, 500, None);
    switch.store(0, Ordering::SeqCst);
    let before = rev(&sync(&hub, &device, 0, &[]).await);

    let reply = post(&hub, &device, &request).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let reply = parsed(&reply);
    assert_eq!(statuses(&reply).len(), 1);
    assert_eq!(rev(&reply), before);
    assert_eq!(records(&reply).len(), 1);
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
