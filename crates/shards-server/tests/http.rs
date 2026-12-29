#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use shards::domain::tasks::{self, NewTask};
use shards_server::http::Limits;
use shards_server::vault::Point;
use support::{fail_at, head, read_reply, Options, TestHub, KEY, SECRET};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MIB: usize = 1024 * 1024;
const TOO_LARGE: &str = r#"{"error":"request body is over 4 MiB"}"#;
const NOT_FOUND: &str = r#"{"error":"not found"}"#;

fn short() -> Limits {
    Limits {
        header: Duration::from_millis(300),
        body: Duration::from_millis(300),
        deadline: Duration::from_millis(300),
        retry: Duration::from_millis(50),
        ..Limits::default()
    }
}

async fn health_becomes(hub: &TestHub, status: u16) {
    let until = Instant::now() + Duration::from_secs(5);
    while hub.request("GET", "/health", None, b"").await.status != status {
        assert!(Instant::now() < until, "health never became {status}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn the_default_limits_are_the_promised_ones() {
    let limits = Limits::default();
    assert_eq!(limits.header, Duration::from_secs(10));
    assert_eq!(limits.body, Duration::from_secs(30));
    assert_eq!(limits.write, Duration::from_secs(30));
    assert_eq!(limits.connections, 256);
    assert_eq!(limits.deadline, Duration::from_secs(30));
    assert_eq!(limits.retry, Duration::from_secs(5));
    assert_eq!(limits.silence, Duration::from_secs(90));
}

#[tokio::test]
async fn a_declared_size_over_4_mib_is_refused_before_auth() {
    let hub = TestHub::start().await;
    for path in ["/sync", "/admin/vault", "/nowhere"] {
        let more = format!("content-length: {}\r\n", 4 * MIB + 1);
        let reply = hub.send(&head("POST", path, None, &more)).await;
        assert_eq!((reply.status, reply.body.as_str()), (413, TOO_LARGE));
    }
}

#[tokio::test]
async fn key_routes_without_a_shards_bearer_answer_401() {
    let hub = TestHub::start().await;
    for path in ["/mcp", "/sync", "/sync/stream", "/sync/todoist/run"] {
        for bearer in [None, Some("nope"), Some(SECRET)] {
            let reply = hub.request("POST", path, bearer, b"").await;
            assert_eq!(reply.status, 401, "{path} {bearer:?}");
            assert_eq!(reply.body, "Unauthorized");
            assert_eq!(
                reply.header("www-authenticate"),
                Some(r#"Bearer realm="shards""#)
            );
        }
    }
}

#[tokio::test]
async fn an_unknown_path_answers_404() {
    let hub = TestHub::start().await;
    for (path, bearer) in [
        ("/", None),
        ("/mcp/x", None),
        ("/admin", None),
        ("/sync/nope", Some(KEY)),
        ("/admin/nope", Some(SECRET)),
    ] {
        let reply = hub.request("GET", path, bearer, b"").await;
        assert_eq!(
            (reply.status, reply.body.as_str()),
            (404, NOT_FOUND),
            "{path}"
        );
    }
}

#[tokio::test]
async fn admin_without_a_usable_secret_answers_503_and_a_wrong_one_401() {
    let off = TestHub::start_with(Options {
        secret: None,
        ..Options::default()
    })
    .await;
    let reply = off.request("GET", "/admin/vault", Some(SECRET), b"").await;
    assert_eq!(reply.status, 503);
    assert_eq!(
        reply.body,
        r#"{"error":"ADMIN_SECRET must be set to 32 to 512 letters, digits and symbols, without spaces"}"#
    );

    let hub = TestHub::start().await;
    for bearer in [None, Some("x"), Some(KEY)] {
        let reply = hub.request("GET", "/admin/vault", bearer, b"").await;
        assert_eq!(reply.status, 401, "{bearer:?}");
        assert_eq!(
            reply.body,
            r#"{"error":"the admin secret is missing or wrong"}"#
        );
    }
}

#[tokio::test]
async fn a_chunked_body_over_4_mib_answers_413() {
    let hub = TestHub::start().await;
    let mut bytes = head(
        "PUT",
        "/admin/vault",
        Some(SECRET),
        "transfer-encoding: chunked\r\n",
    );
    bytes.extend_from_slice(format!("{:x}\r\n", 4 * MIB + 1).as_bytes());
    bytes.resize(bytes.len() + 4 * MIB + 1, b'a');
    let reply = hub.send(&bytes).await;
    assert_eq!((reply.status, reply.body.as_str()), (413, TOO_LARGE));
}

#[tokio::test]
async fn a_3_mib_admin_body_is_read() {
    let hub = TestHub::start().await;
    let body = vec![b'a'; 3 * MIB];
    let reply = hub.request("PUT", "/admin/x", Some(SECRET), &body).await;
    assert_eq!((reply.status, reply.body.as_str()), (404, NOT_FOUND));
}

#[tokio::test]
async fn health_answers_ok() {
    let hub = TestHub::start().await;
    let reply = hub.request("GET", "/health", None, b"").await;
    assert_eq!((reply.status, reply.body.as_str()), (200, "ok"));
}

#[tokio::test]
async fn health_is_unavailable_while_an_apply_fails_and_recovers_without_a_write() {
    let (faults, on) = fail_at(|p| matches!(p, Point::Apply(_)));
    let hub = TestHub::start_with(Options {
        faults,
        limits: short(),
        ..Options::default()
    })
    .await;
    let slot = hub.hub.reserve().unwrap();
    hub.hub
        .call(slot, |vault| {
            vault
                .write(|c| tasks::create(c, "First", NewTask::default()), None)
                .map(|_| ())
        })
        .await
        .unwrap()
        .unwrap();
    let reply = hub.request("GET", "/health", None, b"").await;
    assert_eq!((reply.status, reply.body.as_str()), (503, "unavailable"));

    on.store(false, Ordering::SeqCst);
    health_becomes(&hub, 200).await;
}

#[tokio::test]
async fn health_recovers_after_a_failed_restore() {
    let (faults, on) = fail_at(|p| matches!(p, Point::Restore));
    let hub = TestHub::start_with(Options {
        faults,
        limits: short(),
        ..Options::default()
    })
    .await;
    let slot = hub.hub.reserve().unwrap();
    let failed = hub
        .hub
        .call(slot, |vault| {
            vault
                .write(|c| tasks::create(c, "", NewTask::default()), None)
                .map(|_| ())
        })
        .await
        .unwrap();
    assert!(failed.is_err());
    health_becomes(&hub, 503).await;

    on.store(false, Ordering::SeqCst);
    health_becomes(&hub, 200).await;
}

#[tokio::test]
async fn the_65th_waiting_call_answers_503_with_retry_after() {
    let hub = TestHub::start().await;
    let mut waiting: Vec<_> = (0..64).map(|_| hub.hub.reserve().unwrap()).collect();
    assert!(hub.hub.reserve().is_err());
    let reply = hub.request("GET", "/admin/x", Some(SECRET), b"").await;
    assert_eq!(reply.status, 503);
    assert!(reply.header("retry-after").is_some());

    waiting.pop();
    let reply = hub.request("GET", "/admin/x", Some(SECRET), b"").await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn a_running_call_no_longer_holds_a_queue_place() {
    let hub = TestHub::start().await;
    let _waiting: Vec<_> = (0..63).map(|_| hub.hub.reserve().unwrap()).collect();
    let slot = hub.hub.reserve().unwrap();
    let (started, running) = mpsc::channel();
    let (release, blocked) = mpsc::channel::<()>();
    let shared = hub.hub.clone();
    let call: tokio::task::JoinHandle<_> = tokio::spawn(async move {
        shared
            .call(slot, move |_| {
                started.send(()).unwrap();
                blocked.recv().unwrap();
            })
            .await
    });
    tokio::task::spawn_blocking(move || running.recv().unwrap())
        .await
        .unwrap();
    assert!(hub.hub.reserve().is_ok());
    release.send(()).unwrap();
    call.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_unknown_key_with_an_unsent_body_is_refused_at_once() {
    let hub = TestHub::start().await;
    for path in ["/sync", "/mcp"] {
        let more = "content-length: 1000\r\n";
        let reply = hub
            .send(&head("POST", path, Some("shards_revoked"), more))
            .await;
        assert_eq!(reply.status, 401);
        assert_eq!(reply.body, "Unauthorized");
    }
}

#[tokio::test]
async fn a_stalled_header_upload_is_closed() {
    let hub = TestHub::start_with(Options {
        limits: short(),
        ..Options::default()
    })
    .await;
    let mut stream = hub.connect().await;
    stream.write_all(b"POST /sync HTTP/1.1\r\n").await.unwrap();
    assert_eq!(hub.request("GET", "/health", None, b"").await.status, 200);
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut rest))
        .await
        .expect("still open")
        .unwrap();
}

#[tokio::test]
async fn a_stalled_body_upload_is_closed() {
    let hub = TestHub::start_with(Options {
        limits: short(),
        ..Options::default()
    })
    .await;
    let mut stream = hub.connect().await;
    let more = "content-length: 1000\r\n";
    stream
        .write_all(&head("POST", "/sync", Some(KEY), more))
        .await
        .unwrap();
    assert_eq!(hub.request("GET", "/health", None, b"").await.status, 200);
    assert_eq!(read_reply(&mut stream).await.status, 408);
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut rest))
        .await
        .expect("still open")
        .unwrap();
}

#[tokio::test]
async fn the_257th_connection_waits_for_a_free_place() {
    let hub = TestHub::start().await;
    let mut held = Vec::new();
    for _ in 0..256 {
        held.push(hub.connect().await);
    }
    let mut next = hub.connect().await;
    next.write_all(&head("GET", "/health", None, ""))
        .await
        .unwrap();
    let mut byte = [0; 1];
    let early = tokio::time::timeout(Duration::from_millis(500), next.read(&mut byte)).await;
    assert!(early.is_err(), "answered over the limit");

    held.pop();
    assert_eq!(read_reply(&mut next).await.status, 200);
}

#[tokio::test]
async fn stop_returns_within_the_deadline_with_a_stalled_upload_open() {
    let mut hub = TestHub::start_with(Options {
        limits: Limits {
            deadline: Duration::from_millis(300),
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    let mut stream = hub.connect().await;
    let more = "content-length: 1000\r\n";
    stream
        .write_all(&head("POST", "/sync", Some(KEY), more))
        .await
        .unwrap();
    assert_eq!(hub.request("GET", "/health", None, b"").await.status, 200);
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(5), hub.stop())
        .await
        .expect("stop hangs");
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_waits_for_a_running_core_call() {
    let mut hub = TestHub::start_with(Options {
        limits: short(),
        ..Options::default()
    })
    .await;
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let slot = hub.hub.reserve().unwrap();
    let shared = hub.hub.clone();
    let (started, running) = mpsc::channel();
    tokio::spawn(async move {
        shared
            .call(slot, move |_| {
                started.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(800));
                flag.store(true, Ordering::SeqCst);
            })
            .await
    });
    tokio::task::spawn_blocking(move || running.recv().unwrap())
        .await
        .unwrap();
    hub.stop().await;
    assert!(done.load(Ordering::SeqCst));
}

fn one_place_with_a_short_write_limit() -> Options {
    Options {
        limits: Limits {
            write: Duration::from_millis(300),
            connections: 1,
            ..Limits::default()
        },
        ..Options::default()
    }
}

#[tokio::test]
async fn a_client_that_never_reads_loses_its_connection_place() {
    let hub = TestHub::start_with(one_place_with_a_short_write_limit()).await;
    // A small receive buffer, so the replies back up after little data.
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    let stream = socket.connect(hub.addr).await.unwrap();
    let (_unread, mut write) = stream.into_split();
    let pipeline = head("GET", "/nope", None, "").repeat(200_000);
    let sender = tokio::spawn(async move {
        // It fails when the server closes the connection.
        let _ = write.write_all(&pipeline).await;
        write
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(hub.request("GET", "/health", None, b"").await.status, 200);
    sender.abort();
}

#[tokio::test]
async fn an_idle_connection_outlives_the_write_limit() {
    let hub = TestHub::start_with(one_place_with_a_short_write_limit()).await;
    let mut stream = hub.connect().await;
    for _ in 0..2 {
        stream
            .write_all(&head("GET", "/health", None, ""))
            .await
            .unwrap();
        assert_eq!(read_reply(&mut stream).await.status, 200);
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
}

const TOO_MANY_VALUES: &str = r#"{"error":"request body has too many JSON keys and values"}"#;

/// A JSON array with `count` members.
fn array_of(count: usize, member: &str) -> String {
    format!("[{}]", vec![member; count].join(","))
}

#[tokio::test]
async fn a_body_with_too_many_json_values_answers_413_on_every_key_route() {
    let hub = TestHub::start().await;
    let body = array_of(100_001, "0");
    for (method, path) in [
        ("POST", "/sync"),
        ("POST", "/sync/restore"),
        ("PUT", "/sync/todoist/files"),
        ("POST", "/mcp"),
    ] {
        let reply = hub.request(method, path, Some(KEY), body.as_bytes()).await;
        assert_eq!(
            (reply.status, reply.body.as_str()),
            (413, TOO_MANY_VALUES),
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn object_keys_count_toward_the_value_limit() {
    let hub = TestHub::start().await;
    for (members, refused) in [(50_000, false), (50_001, true)] {
        let fields: Vec<String> = (0..members).map(|n| format!("\"{n}\":0")).collect();
        let body = format!("{{{}}}", fields.join(","));
        let reply = hub
            .request("POST", "/sync", Some(KEY), body.as_bytes())
            .await;
        assert_eq!(reply.body == TOO_MANY_VALUES, refused, "{members} members");
    }
}

#[tokio::test]
async fn punctuation_inside_a_string_is_not_counted_as_a_value() {
    let hub = TestHub::start().await;
    // The escaped quote does not end the string.
    let body = format!(r#"{{"key":"\"{}"}}"#, ",:[{".repeat(50_000));
    let reply = hub
        .request("POST", "/sync", Some(KEY), body.as_bytes())
        .await;
    assert_ne!(reply.status, 413, "{}", reply.body);
}

#[tokio::test]
async fn a_restore_body_over_64_kib_answers_413() {
    let hub = TestHub::start().await;
    let body = format!(r#"{{"key":"{}"}}"#, "a".repeat(64 * 1024));
    let reply = hub
        .request("POST", "/sync/restore", Some(KEY), body.as_bytes())
        .await;
    assert_eq!(
        (reply.status, reply.body.as_str()),
        (413, r#"{"error":"a restore request is at most 64 KiB"}"#)
    );
}
