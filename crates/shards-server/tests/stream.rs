#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use shards_server::http::Limits;
use support::{Options, Reply, TestHub, KEY, SECRET};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{client_async, WebSocketStream};

const AWAY: u16 = 1001;
const POLICY: u16 = 1008;

type Socket = WebSocketStream<TcpStream>;

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value) -> Reply {
    let path = format!("/admin/{path}");
    hub.request(method, &path, Some(SECRET), body.to_string().as_bytes())
        .await
}

async fn start_with(options: Options) -> TestHub {
    let hub = TestHub::start_with(options).await;
    let settings = json!({"owner": "me", "timezone": "Europe/Berlin"});
    let reply = admin(&hub, "PUT", "vault", settings).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    hub
}

async fn start() -> TestHub {
    start_with(Options::default()).await
}

/// A new laptop token and its id.
async fn device(hub: &TestHub, name: &str) -> (String, String) {
    let body = json!({"device": name, "days": 1});
    let reply = admin(hub, "POST", "tokens", body).await;
    assert_eq!(reply.status, 201, "{reply:?}");
    let body: Value = serde_json::from_str(&reply.body).unwrap();
    let text = |key: &str| body[key].as_str().unwrap().to_string();
    (text("token"), text("id"))
}

async fn open(hub: &TestHub, token: &str) -> Socket {
    let mut request = format!("ws://{}/sync/stream", hub.addr)
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {token}").parse().unwrap();
    request.headers_mut().insert("authorization", bearer);
    let (socket, _) = client_async(request, hub.connect().await).await.unwrap();
    socket
}

async fn next(socket: &mut Socket) -> Message {
    tokio::time::timeout(Duration::from_secs(10), socket.next())
        .await
        .expect("nothing arrived in 10 s")
        .expect("the stream ended without a close")
        .unwrap()
}

async fn revision(socket: &mut Socket) -> u64 {
    let message = next(socket).await;
    let body: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
    let rev = body["rev"].as_u64().unwrap();
    assert_eq!(body, json!({"rev": rev}));
    rev
}

async fn close_code(socket: &mut Socket) -> u16 {
    match next(socket).await {
        Message::Close(Some(frame)) => frame.code.into(),
        other => panic!("expected a close, got {other:?}"),
    }
}

/// The bytes of a `/sync` request that changes one task.
fn change_request(token: &str, key: &str, base: Option<&str>, text: Option<&str>) -> Vec<u8> {
    let change = json!({"key": key, "base": base, "text": text, "edited": "2026-12-23T10:00:00Z"});
    let body = json!({"since": 0, "epoch": null, "request": format!("{key}-{}", text.is_some()),
        "changes": [change]})
    .to_string();
    let length = format!(
        "content-type: application/json\r\ncontent-length: {}\r\n",
        body.len()
    );
    let mut bytes = support::head("POST", "/sync", Some(token), &length);
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

fn task(id: &str) -> String {
    format!(
        "---\nid: {id}\ntype: task\ntitle: {id}\nstatus: open\npriority: normal\ntags: []\n\
         created: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\n\nText\n"
    )
}

/// Push one change and answer the head after it.
async fn push(
    hub: &TestHub,
    token: &str,
    key: &str,
    base: Option<&str>,
    text: Option<&str>,
) -> Value {
    let reply = hub.send(&change_request(token, key, base, text)).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    serde_json::from_str(&reply.body).unwrap()
}

#[tokio::test]
async fn an_open_stream_gets_the_revision_on_connect_and_after_each_commit() {
    let hub = start().await;
    let mut socket = open(&hub, KEY).await;
    let mut last = revision(&mut socket).await;
    assert_eq!(last, 0);
    for id in ["t-one", "t-two"] {
        let reply = push(&hub, KEY, id, None, Some(&task(id))).await;
        let rev = revision(&mut socket).await;
        assert_eq!(Some(rev), reply["rev"].as_u64());
        assert!(rev > last);
        last = rev;
    }
    let mut late = open(&hub, KEY).await;
    assert_eq!(revision(&mut late).await, last);
}

#[tokio::test]
async fn a_commit_is_announced_when_its_writer_left_before_the_reply() {
    let hub = start().await;
    let mut socket = open(&hub, KEY).await;
    assert_eq!(revision(&mut socket).await, 0);
    let mut writer = hub.connect().await;
    let request = change_request(KEY, "t-left", None, Some(&task("t-left")));
    writer.write_all(&request).await.unwrap();
    drop(writer);
    assert!(revision(&mut socket).await > 0);
}

#[tokio::test]
async fn ping_is_answered_with_pong_and_an_idle_stream_says_nothing_else() {
    let hub = start().await;
    let mut socket = open(&hub, KEY).await;
    revision(&mut socket).await;
    socket.send(Message::text("ping")).await.unwrap();
    assert_eq!(next(&mut socket).await, Message::text("pong"));
    let more = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
    assert!(more.is_err(), "{more:?}");
}

#[tokio::test]
async fn a_request_that_is_no_upgrade_gets_426() {
    let hub = start().await;
    let reply = hub.request("GET", "/sync/stream", Some(KEY), b"").await;
    assert_eq!(reply.status, 426, "{reply:?}");
    assert_eq!(reply.header("upgrade"), Some("websocket"));
}

#[tokio::test]
async fn revoking_a_key_closes_its_open_streams_with_1008() {
    let hub = start_with(Options {
        real_keys: true,
        ..Options::default()
    })
    .await;
    let (token, id) = device(&hub, "laptop").await;
    let (other, _) = device(&hub, "desktop").await;
    let mut socket = open(&hub, &token).await;
    let mut kept = open(&hub, &other).await;
    revision(&mut socket).await;
    revision(&mut kept).await;
    let reply = admin(&hub, "DELETE", &format!("tokens/{id}"), Value::Null).await;
    assert_eq!(reply.status, 204, "{reply:?}");
    assert_eq!(close_code(&mut socket).await, POLICY);
    // Another laptop's stream stays open.
    kept.send(Message::text("ping")).await.unwrap();
    assert_eq!(next(&mut kept).await, Message::text("pong"));
}

#[tokio::test]
async fn an_expired_key_gets_nothing_more_and_its_stream_closes_with_1008() {
    let hub = start_with(Options {
        real_keys: true,
        ..Options::default()
    })
    .await;
    let (token, id) = device(&hub, "laptop").await;
    let mut socket = open(&hub, &token).await;
    revision(&mut socket).await;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let past = i64::try_from(now.as_millis()).unwrap() - 1;
    let db = rusqlite::Connection::open(hub.database()).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "UPDATE tokens SET expires = ?1 WHERE id = ?2",
        rusqlite::params![past, id],
    )
    .unwrap();
    // The next send is where the hub looks, before the 30 s check does.
    socket.send(Message::text("ping")).await.unwrap();
    assert_eq!(close_code(&mut socket).await, POLICY);
}

#[tokio::test]
async fn stopping_the_server_closes_streams_with_1001_and_serve_returns() {
    let mut hub = start().await;
    let mut socket = open(&hub, KEY).await;
    revision(&mut socket).await;
    let client = tokio::spawn(async move {
        let code = close_code(&mut socket).await;
        // Reading on answers the close.
        let _ = socket.next().await;
        code
    });
    tokio::time::timeout(Duration::from_secs(10), hub.stop())
        .await
        .expect("serve did not return");
    assert_eq!(client.await.unwrap(), AWAY);
}

#[tokio::test]
async fn open_streams_take_no_place_in_the_queue() {
    let hub = start().await;
    let mut sockets = Vec::new();
    // More than the 64 calls that may wait for the vault.
    for _ in 0..70 {
        let mut socket = open(&hub, KEY).await;
        revision(&mut socket).await;
        sockets.push(socket);
    }
    let reply = admin(&hub, "GET", "vault", Value::Null).await;
    assert_eq!(reply.status, 200, "{reply:?}");
}

#[tokio::test]
async fn a_client_that_left_frees_its_connection() {
    let hub = TestHub::start_with(Options {
        limits: Limits {
            connections: 1,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    let mut socket = open(&hub, KEY).await;
    revision(&mut socket).await;
    drop(socket);
    let reply = hub.request("GET", "/health", None, b"").await;
    assert_eq!(reply.status, 200, "{reply:?}");
}

/// One connection place, and a silence limit short enough to wait for.
async fn start_impatient(silence: Duration) -> TestHub {
    TestHub::start_with(Options {
        limits: Limits {
            connections: 1,
            silence,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await
}

#[tokio::test]
async fn a_silent_client_is_closed_with_1001_and_frees_its_connection() {
    let hub = start_impatient(Duration::from_millis(300)).await;
    let mut socket = open(&hub, KEY).await;
    revision(&mut socket).await;
    // Still connected, but it says nothing and reads nothing, as a sleeping laptop does.
    let reply = hub.request("GET", "/health", None, b"").await;
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(close_code(&mut socket).await, AWAY);
}

#[tokio::test]
async fn a_client_that_keeps_pinging_stays_connected() {
    let hub = start_impatient(Duration::from_secs(1)).await;
    let mut socket = open(&hub, KEY).await;
    revision(&mut socket).await;
    // Twice the limit, never more than a fifth of it between two messages.
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        socket.send(Message::text("ping")).await.unwrap();
        assert_eq!(next(&mut socket).await, Message::text("pong"));
    }
}

#[tokio::test]
async fn an_open_stream_gets_the_revision_after_a_restore() {
    let hub = start().await;
    let text = task("t-gone");
    let pushed = push(&hub, KEY, "t-gone", None, Some(&text)).await;
    let kept = pushed["records"][0]["text"].as_str().unwrap().to_string();
    push(&hub, KEY, "t-gone", Some(&kept), None).await;
    let mut socket = open(&hub, KEY).await;
    let before = revision(&mut socket).await;
    let body = br#"{"key":"t-gone"}"#;
    let reply = hub.request("POST", "/sync/restore", Some(KEY), body).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let restored: Value = serde_json::from_str(&reply.body).unwrap();
    let rev = revision(&mut socket).await;
    assert_eq!(Some(rev), restored["rev"].as_u64());
    assert!(rev > before);
}
