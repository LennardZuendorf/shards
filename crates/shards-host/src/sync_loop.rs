//! The daemon's half of hub sync: one WebSocket that hears of hub changes, and the passes it,
//! local edits and a slow fallback ask for. The core does the syncing; this only decides when.
//! See the contract, "Streaming".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use shards::sync::pass::{self, Options};
use shards::sync::{link, state};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Notify};
use tokio::time::{sleep, sleep_until, timeout, Instant};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{header, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{connect_async_with_config, MaybeTlsStream, WebSocketStream};

use crate::{Host, VaultChange};

/// Shortens the loop's second, so tests of minute-long waits take seconds. `0` stops the loop, for
/// tests that run each pass themselves.
const UNIT_ENV: &str = "SHARDS_SYNC_UNIT_MS";
/// The hub sends only `{"rev":N}` and `pong`.
const MAX_MESSAGE: usize = 4096;

#[derive(Clone, Copy)]
struct Timing {
    /// How long local edits settle before they are sent.
    debounce: Duration,
    /// A pass runs at least this often.
    fallback: Duration,
    retry_first: Duration,
    retry_max: Duration,
    ping: Duration,
    /// Silence this long means the connection is dead, as after a laptop slept.
    dead: Duration,
}

impl Timing {
    fn from_env() -> Timing {
        let unit = std::env::var(UNIT_ENV)
            .ok()
            .and_then(|ms| ms.parse().ok())
            .map_or(Duration::from_secs(1), Duration::from_millis);
        Timing {
            debounce: unit,
            fallback: unit * 60,
            retry_first: unit,
            retry_max: unit * 60,
            ping: unit * 30,
            dead: unit * 90,
        }
    }
}

enum Event {
    /// The watcher saw a change; `tasks` when task files were among it.
    Changed {
        tasks: bool,
    },
    Connected,
    Rev(u64),
}

/// Tells the loop what the vault watcher saw.
#[derive(Clone)]
pub struct SyncSignal(mpsc::UnboundedSender<Event>);

impl SyncSignal {
    pub fn vault_changed(&self, change: &VaultChange) {
        // A change without paths names every space: the config changed, or a space folder
        // appeared with files the watcher was too late to see. Both are worth a pass.
        let tasks = change.spaces.iter().any(|s| s == "tasks");
        let _ = self.0.send(Event::Changed { tasks });
    }
}

/// Start the loop on the current runtime. `linked` follows the config, and is already right
/// when this returns: a linked daemon must not idle out.
pub fn start(host: Host, linked: Arc<AtomicBool>) -> SyncSignal {
    let (events, inbox) = mpsc::unbounded_channel();
    if Timing::from_env().debounce.is_zero() {
        return SyncSignal(events);
    }
    linked.store(hub_of(&host).flatten().is_some(), Ordering::SeqCst);
    tokio::spawn(run(host, events.clone(), inbox, linked));
    SyncSignal(events)
}

/// The configured hub; `None` when the config cannot be read just now.
fn hub_of(host: &Host) -> Option<Option<String>> {
    host.admitted_config().ok().map(|cfg| cfg.sync.hub)
}

async fn run(
    host: Host,
    events: mpsc::UnboundedSender<Event>,
    mut inbox: mpsc::UnboundedReceiver<Event>,
    linked: Arc<AtomicBool>,
) {
    let timing = Timing::from_env();
    // A local edit ends the socket's wait to reconnect.
    let kick = Arc::new(Notify::new());
    let mut stream: Option<(String, tokio::task::JoinHandle<()>)> = None;
    let mut hub = None;
    let mut due = Instant::now();
    // Zero while the last pass succeeded.
    let mut retry = Duration::ZERO;
    let mut last_error = None;
    let mut config_seen = Instant::now();
    loop {
        if let Some(seen) = hub_of(&host) {
            hub = seen;
            config_seen = Instant::now();
        }
        // An editor may be saving the config. One that stays unreadable is gone, perhaps with its
        // vault, and a daemon for it must idle out like any other.
        let gone = config_seen.elapsed() > timing.dead;
        linked.store(hub.is_some() && !gone, Ordering::SeqCst);
        if stream.as_ref().map(|(hub, _)| hub) != hub.as_ref() {
            if let Some((_, task)) = stream.take() {
                task.abort();
            }
            stream = hub.clone().map(|hub| {
                let task = tokio::spawn(listen(hub.clone(), events.clone(), kick.clone(), timing));
                (hub, task)
            });
            (due, retry) = (Instant::now(), Duration::ZERO);
        }
        if hub.is_none() {
            // The fallback covers a link made while the watcher is not running.
            let _ = timeout(timing.fallback, inbox.recv()).await;
            continue;
        }
        tokio::select! {
            event = inbox.recv() => match event {
                Some(Event::Changed { tasks: true }) => {
                    retry = Duration::ZERO;
                    kick.notify_one();
                    due = due.min(Instant::now() + timing.debounce);
                }
                Some(Event::Changed { tasks: false }) => {}
                Some(Event::Connected) if !retry.is_zero() => {
                    (due, retry) = (Instant::now(), Duration::ZERO);
                }
                Some(Event::Connected) => {}
                Some(Event::Rev(rev)) => {
                    if rev > cursor(&host) {
                        due = Instant::now();
                    }
                }
                None => return,
            },
            () = sleep_until(due) => {
                let error = one_pass(host.clone()).await.err();
                match &error {
                    None => {
                        retry = Duration::ZERO;
                        due = Instant::now() + timing.fallback;
                    }
                    Some(_) => {
                        retry = (retry * 2).clamp(timing.retry_first, timing.retry_max);
                        due = Instant::now() + jittered(retry);
                    }
                }
                if error != last_error {
                    if let Some(error) = &error {
                        eprintln!("sync: {error}");
                    }
                    last_error = error;
                }
            }
        }
    }
}

fn cursor(host: &Host) -> u64 {
    host.admitted_config()
        .ok()
        .and_then(|cfg| state::cursor(cfg.vault()).ok())
        .map_or(0, |cursor| cursor.rev)
}

async fn one_pass(host: Host) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let result = host
            .admitted_config()
            .and_then(|cfg| pass::run(&cfg, &link::client(&cfg)?, Options::default()).map(drop));
        host.observe_created_roots();
        result.map_err(|error| error.to_string())
    })
    .await
    .unwrap_or_else(|_| Err("a pass failed unexpectedly".to_string()))
}

/// Up to a fifth longer, so machines that lost the hub together do not return together.
fn jittered(wait: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    wait + wait / 5 * (nanos % 1000) / 1000
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Keep one socket to `/sync/stream`, reconnecting with growing waits.
async fn listen(
    hub: String,
    events: mpsc::UnboundedSender<Event>,
    kick: Arc<Notify>,
    timing: Timing,
) {
    let mut delay = timing.retry_first;
    // What the last attempt failed with, so a reason is logged once and not on every retry.
    let mut failure = None;
    loop {
        match connect(&hub, timing).await {
            Ok(socket) => {
                if failure.take().is_some() {
                    eprintln!("sync stream: connected again");
                }
                delay = timing.retry_first;
                let _ = events.send(Event::Connected);
                read(socket, &events, timing).await;
            }
            Err(reason) => {
                if failure.as_ref() != Some(&reason) {
                    eprintln!("sync stream: {reason}; hub changes now arrive by polling");
                    failure = Some(reason);
                }
            }
        }
        tokio::select! {
            () = sleep(jittered(delay)) => delay = (delay * 2).min(timing.retry_max),
            () = kick.notified() => delay = timing.retry_first,
        }
    }
}

/// Like the HTTP client, this follows no redirect, so the token goes to the configured hub
/// only. It is read on every attempt, because setup may replace it. A failure is one of a few
/// fixed reasons or an HTTP status: the library's own text may carry the URL or a header.
async fn connect(hub: &str, timing: Timing) -> Result<Socket, String> {
    const BAD_REQUEST: &str = "the hub URL or token cannot be used";
    let owned = hub.to_string();
    let token = tokio::task::spawn_blocking(move || link::token_store(&owned).get())
        .await
        .ok()
        .flatten()
        .ok_or("no device token is stored")?;
    // `http` becomes `ws`, and `https` becomes `wss`.
    let url = format!(
        "ws{}/sync/stream",
        hub.strip_prefix("http").ok_or(BAD_REQUEST)?
    );
    let mut request = url.into_client_request().map_err(|_| BAD_REQUEST)?;
    let mut bearer = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| BAD_REQUEST)?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(header::AUTHORIZATION, bearer);
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let connecting = connect_async_with_config(request, Some(limits), false);
    match timeout(timing.dead, connecting).await {
        Ok(Ok((socket, _))) => Ok(socket),
        Ok(Err(Error::Http(response))) => Err(format!("HTTP {}", response.status().as_u16())),
        Ok(Err(Error::Io(_))) => Err("the connection failed".to_string()),
        Ok(Err(Error::Tls(_))) => Err("TLS failed".to_string()),
        Ok(Err(_)) => Err("the WebSocket handshake failed".to_string()),
        Err(_) => Err("the connection timed out".to_string()),
    }
}

/// Forward revisions until the socket closes, fails or goes silent.
async fn read(mut socket: Socket, events: &mpsc::UnboundedSender<Event>, timing: Timing) {
    let mut ping = tokio::time::interval(timing.ping);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            message = socket.next() => {
                let Some(Ok(message)) = message else { return };
                heard = Instant::now();
                if let Message::Text(text) = message {
                    let rev = serde_json::from_str::<serde_json::Value>(&text)
                        .ok()
                        .and_then(|value| value.get("rev")?.as_u64());
                    if let Some(rev) = rev {
                        let _ = events.send(Event::Rev(rev));
                    }
                }
            }
            _ = ping.tick() => {
                // A full send buffer must not stall the silence check.
                let sent = timeout(timing.ping, socket.send(Message::text("ping"))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return;
                }
            }
            () = sleep_until(heard + timing.dead) => return,
        }
    }
}
