//! `GET /sync/stream`: the newest revision, sent to a linked laptop as it changes.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use tokio::sync::watch;
use tokio::time::{interval_at, timeout, Instant};

use crate::hub::{Hub, Kind};

/// How long a send may block before the socket is dropped.
const STALL: Duration = Duration::from_secs(10);

/// How often an idle stream has its key looked up again, for one that expired.
const CHECK: Duration = Duration::from_secs(30);

/// How long a closing socket may take to answer the close.
const GOODBYE: Duration = Duration::from_secs(1);

/// A laptop only says `ping`.
const MAX_MESSAGE_BYTES: usize = 1024;

const AWAY: u16 = 1001;
const POLICY: u16 = 1008;
const ERROR: u16 = 1011;

/// How long a client may send nothing before its socket is dropped. One that sleeps or changes
/// network may never say that it has gone, and would keep its connection place.
#[derive(Clone, Copy)]
pub(crate) struct Silence(pub(crate) Duration);

/// The queue place of the request ends with this call: an open stream holds none.
pub(crate) async fn open(
    State(hub): State<Arc<Hub>>,
    Extension(Silence(silence)): Extension<Silence>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        let upgrade = [(header::UPGRADE, "websocket")];
        return (StatusCode::UPGRADE_REQUIRED, upgrade).into_response();
    };
    // The outer layer has accepted this header. The key is kept to look it up again.
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .map(|(_, key)| key.to_string())
        .unwrap_or_default();
    // Taken before the upgrade, so a server that stops meanwhile waits for this stream too.
    let closing = hub.closing();
    let revocations = hub.revocations();
    upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| stream(socket, hub, key, silence, closing, revocations))
}

/// What woke the stream.
enum Woke {
    Stop,
    Silent,
    Check,
    Ping,
    Revision(u64),
}

async fn stream(
    mut socket: WebSocket,
    hub: Arc<Hub>,
    key: String,
    silence: Duration,
    mut closing: watch::Receiver<bool>,
    mut revocations: watch::Receiver<()>,
) {
    let mut revs = hub.revs();
    // The head goes out on connect.
    revs.mark_changed();
    // A shorter limit than the key check needs the shorter tick to be seen.
    let every = CHECK.min(silence);
    let mut check = interval_at(Instant::now() + every, every);
    let mut heard = Instant::now();
    loop {
        let woke = tokio::select! {
            biased;
            () = async { let _ = closing.wait_for(|stop| *stop).await; } => Woke::Stop,
            changed = revocations.changed() => match changed {
                Ok(()) => Woke::Check,
                Err(_) => Woke::Stop,
            },
            _ = check.tick() => if heard.elapsed() < silence {
                Woke::Check
            } else {
                Woke::Silent
            },
            changed = revs.changed() => match changed {
                Ok(()) => Woke::Revision(*revs.borrow_and_update()),
                Err(_) => Woke::Stop,
            },
            // The server lets a client half-close, so only reading tells that it has gone.
            message = socket.recv() => match message {
                Some(Ok(message)) => {
                    heard = Instant::now();
                    match message {
                        Message::Text(text) if text.as_str() == "ping" => Woke::Ping,
                        _ => continue,
                    }
                }
                Some(Err(_)) | None => return,
            },
        };
        if matches!(woke, Woke::Stop | Woke::Silent) {
            return close(socket, AWAY).await;
        }
        // Before each send: a revoked or expired key gets nothing more.
        match hub.lookup(Kind::Device, &key).await {
            Ok(Some(_)) => {}
            Ok(None) => return close(socket, POLICY).await,
            Err(error) => {
                eprintln!("shards-server: cannot look up a stream's key: {error}");
                return close(socket, ERROR).await;
            }
        }
        let text = match woke {
            Woke::Ping => "pong".to_string(),
            Woke::Revision(rev) => json!({"rev": rev}).to_string(),
            Woke::Check | Woke::Stop | Woke::Silent => continue,
        };
        let sent = timeout(STALL, socket.send(Message::text(text))).await;
        if !matches!(sent, Ok(Ok(()))) {
            return;
        }
    }
}

async fn close(mut socket: WebSocket, code: u16) {
    let frame = CloseFrame {
        code,
        reason: "".into(),
    };
    let goodbye = async {
        if socket.send(Message::Close(Some(frame))).await.is_ok() {
            // Read its answer, so the close is not cut off by a reset.
            while let Some(Ok(_)) = socket.recv().await {}
        }
    };
    // A client that does not answer is dropped.
    let _ = timeout(GOODBYE, goodbye).await;
}
