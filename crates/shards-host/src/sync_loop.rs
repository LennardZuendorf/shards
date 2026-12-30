//! The daemon's half of hub sync: one WebSocket that hears of hub changes, and the passes it,
//! local edits and a slow fallback ask for. The core does the syncing; this only decides when.
//! See the contract, "Streaming".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use shards::spaces::Space;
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

#[path = "forwarding.rs"]
mod forwarding;

/// Shortens the loop's second, so tests of minute-long waits take seconds. `0` stops the loop, for
/// tests that run each pass themselves.
const UNIT_ENV: &str = "SHARDS_SYNC_UNIT_MS";
/// The hub sends only `{"rev":N}` and `pong`.
const MAX_MESSAGE: usize = 4096;

#[derive(Clone, Copy)]
struct Timing {
    /// How long local edits settle before they are sent.
    debounce: Duration,
    /// The short time between passes. Ten times this while all is well.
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
        Timing::new(unit)
    }

    /// The time from a successful pass to the next one.
    fn interval(&self, up: bool, settled: bool, watching: bool) -> Duration {
        if up && settled && watching {
            self.fallback * 10
        } else {
            self.fallback
        }
    }

    fn new(unit: Duration) -> Timing {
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
    /// The watcher saw files in one or both replica spaces.
    Changed {
        tasks: bool,
        memories: bool,
    },
    /// A stream event carries the generation of the connection that saw it.
    Connected(u64),
    Disconnected(u64),
    Rev(u64, u64),
    /// The watcher no longer sees every change.
    Unwatched,
}

/// Tells the loop what the vault watcher saw.
#[derive(Clone)]
pub struct SyncSignal(mpsc::UnboundedSender<Event>);

impl SyncSignal {
    pub fn vault_changed(&self, change: &VaultChange) {
        // A change without paths names every space: the config changed, or a space folder
        // appeared with files the watcher was too late to see. Both are worth a pass.
        let tasks = change.spaces.iter().any(|s| s == "tasks");
        let memories = change.spaces.iter().any(|s| s == "memories");
        let _ = self.0.send(Event::Changed { tasks, memories });
    }

    /// The watcher did not start, or could not watch a folder again.
    pub fn unwatched(&self) {
        let _ = self.0.send(Event::Unwatched);
    }
}

/// Start the loop on the current runtime. `linked` follows the config, and is already right
/// when this returns: a linked daemon must not idle out.
pub fn start(host: Host, linked: Arc<AtomicBool>) -> SyncSignal {
    let (events, inbox) = mpsc::unbounded_channel();
    if Timing::from_env().debounce.is_zero() {
        return SyncSignal(events);
    }
    linked.store(
        settings_of(&host).is_some_and(|(hub, _, _)| hub.is_some()),
        Ordering::SeqCst,
    );
    tokio::spawn(run(host, events.clone(), inbox, linked));
    SyncSignal(events)
}

/// The configured hub and memory opt-in; `None` while the config cannot be read.
fn settings_of(host: &Host) -> Option<(Option<String>, bool, bool)> {
    host.admitted_config()
        .ok()
        .map(|cfg| (cfg.sync.hub, cfg.sync.memories, cfg.sync.forwarding))
}

/// The watcher ignores dot folders, so a kept version that is dropped there is seen only by this.
fn conflicts_changed_at(host: &Host, memories: bool) -> (Option<SystemTime>, Option<SystemTime>) {
    let Ok(cfg) = host.admitted_config() else {
        return (None, None);
    };
    let mtime = |space| {
        let dir = cfg.root(space).ok()?.join(".conflicts");
        std::fs::metadata(dir).ok()?.modified().ok()
    };
    (
        mtime(Space::Tasks),
        memories.then(|| mtime(Space::Memories)).flatten(),
    )
}

/// What decides when the next pass is due.
struct Schedule {
    /// The connection whose events count.
    generation: u64,
    up: bool,
    /// The last pass had no change refused or marked invalid, which only a later pass sends again.
    settled: bool,
    watching: bool,
    last_pass: Instant,
    due: Instant,
    /// Zero while the last pass succeeded.
    retry: Duration,
}

impl Schedule {
    fn new() -> Self {
        let now = Instant::now();
        Schedule {
            generation: 0,
            up: false,
            settled: false,
            watching: true,
            last_pass: now,
            due: now,
            retry: Duration::ZERO,
        }
    }

    fn pass_now(&mut self) {
        (self.due, self.retry) = (Instant::now(), Duration::ZERO);
    }

    /// Events of the connection that is replaced may still be queued.
    fn replace_stream(&mut self) {
        self.generation += 1;
        self.up = false;
    }

    fn event(
        &mut self,
        event: Event,
        timing: &Timing,
        kick: &Notify,
        cursor: impl FnOnce() -> u64,
    ) {
        match event {
            Event::Changed { tasks: true, .. } | Event::Changed { memories: true, .. } => {
                self.retry = Duration::ZERO;
                kick.notify_one();
                self.due = self.due.min(Instant::now() + timing.debounce);
            }
            Event::Changed { .. } => {}
            Event::Connected(generation) if generation == self.generation => {
                self.up = true;
                if !self.retry.is_zero() {
                    self.pass_now();
                }
            }
            Event::Disconnected(generation) if generation == self.generation => {
                self.up = false;
                self.shorten(timing);
            }
            Event::Rev(generation, rev) if generation == self.generation => {
                if rev > cursor() {
                    self.due = Instant::now();
                }
            }
            Event::Connected(_) | Event::Disconnected(_) | Event::Rev(..) => {}
            Event::Unwatched => {
                self.watching = false;
                self.shorten(timing);
            }
        }
    }

    /// The next pass is at most the short fallback after the last one. A retry keeps its backoff.
    fn shorten(&mut self, timing: &Timing) {
        if self.retry.is_zero() {
            self.due = self.due.min(self.last_pass + timing.fallback);
        }
    }

    /// `result` holds whether the pass left nothing to send again.
    fn passed<E>(&mut self, result: Result<bool, E>, timing: &Timing) {
        self.last_pass = Instant::now();
        match result {
            Ok(settled) => {
                self.settled = settled;
                self.retry = Duration::ZERO;
                self.due = self.last_pass + timing.interval(self.up, self.settled, self.watching);
            }
            Err(_) => {
                self.retry = (self.retry * 2).clamp(timing.retry_first, timing.retry_max);
                self.due = self.last_pass + jittered(self.retry);
            }
        }
    }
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
    let mut memories = false;
    let mut connector: Option<tokio::task::JoinHandle<()>> = None;
    let mut schedule = Schedule::new();
    // The `.conflicts` folder as it was before the last pass.
    let mut conflicts = (None, None);
    let mut last_error = None;
    let mut config_seen = Instant::now();
    loop {
        if let Some((seen, memory_opt_in, forward_opt_in)) = settings_of(&host) {
            hub = seen;
            match (forward_opt_in && hub.is_some(), connector.is_some()) {
                (true, false) => connector = Some(tokio::spawn(forwarding::run(host.clone()))),
                (false, true) => {
                    if let Some(connector) = connector.take() {
                        connector.abort();
                    }
                }
                _ => {}
            }
            if memories != memory_opt_in {
                memories = memory_opt_in;
                schedule.pass_now();
            }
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
            schedule.replace_stream();
            stream = hub.clone().map(|hub| {
                let task = tokio::spawn(listen(
                    hub.clone(),
                    schedule.generation,
                    events.clone(),
                    kick.clone(),
                    timing,
                ));
                (hub, task)
            });
            schedule.pass_now();
        }
        if hub.is_none() {
            // The fallback covers a link made while the watcher is not running.
            if let Ok(Some(event)) = timeout(timing.fallback, inbox.recv()).await {
                schedule.event(event, &timing, &kick, || 0);
            }
            continue;
        }
        if schedule.retry.is_zero() && conflicts_changed_at(&host, memories) != conflicts {
            schedule.due = Instant::now();
        }
        // The config and `.conflicts` are read at least once in each short fallback.
        let wake = schedule.due.min(Instant::now() + timing.fallback);
        tokio::select! {
            event = inbox.recv() => match event {
                Some(Event::Changed { tasks, memories: changed }) => schedule.event(
                    Event::Changed { tasks, memories: changed && memories },
                    &timing, &kick, || cursor(&host)
                ),
                Some(event) => schedule.event(event, &timing, &kick, || cursor(&host)),
                None => return,
            },
            () = sleep_until(wake) => {
                if Instant::now() < schedule.due {
                    continue;
                }
                conflicts = conflicts_changed_at(&host, memories);
                let result = one_pass(host.clone()).await;
                let error = result.as_ref().err().cloned();
                schedule.passed(result, &timing);
                // The WebSocket's revision is for tasks only. Poll remote memory changes on
                // the short fallback even while a healthy task stream is connected.
                if memories {
                    schedule.shorten(&timing);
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

/// `true` when nothing is left that only a later pass sends again.
async fn one_pass(host: Host) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        let result = host
            .admitted_config()
            .and_then(|cfg| pass::run(&cfg, &link::client(&cfg)?, Options::default()))
            .map(|report| report.refused.is_empty() && report.invalid == 0);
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
    generation: u64,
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
                let _ = events.send(Event::Connected(generation));
                read(socket, generation, &events, timing).await;
                let _ = events.send(Event::Disconnected(generation));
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
async fn read(
    mut socket: Socket,
    generation: u64,
    events: &mpsc::UnboundedSender<Event>,
    timing: Timing,
) {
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
                        let _ = events.send(Event::Rev(generation, rev));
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

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: Duration = Duration::from_secs(1);

    fn timing() -> Timing {
        Timing::new(UNIT)
    }

    /// Connected, with a pass just done and the next one on the long fallback.
    fn healthy() -> Schedule {
        let mut schedule = Schedule::new();
        schedule.event(Event::Connected(0), &timing(), &Notify::new(), || 0);
        schedule.passed(Ok::<_, ()>(true), &timing());
        schedule
    }

    #[test]
    fn the_fallback_is_long_only_when_everything_is_well() {
        for up in [false, true] {
            for settled in [false, true] {
                for watching in [false, true] {
                    let units = if up && settled && watching { 600 } else { 60 };
                    assert_eq!(
                        timing().interval(up, settled, watching),
                        UNIT * units,
                        "up {up}, settled {settled}, watching {watching}"
                    );
                }
            }
        }
    }

    #[test]
    fn losing_the_stream_or_the_watcher_brings_the_next_pass_closer() {
        for event in [Event::Disconnected(0), Event::Unwatched] {
            let mut schedule = healthy();
            assert_eq!(schedule.due, schedule.last_pass + UNIT * 600);
            schedule.event(event, &timing(), &Notify::new(), || 0);
            assert_eq!(schedule.due, schedule.last_pass + UNIT * 60);
            // A reconnect does not push it back.
            schedule.event(Event::Connected(0), &timing(), &Notify::new(), || 0);
            assert_eq!(schedule.due, schedule.last_pass + UNIT * 60);
        }
    }

    #[test]
    fn a_disconnect_never_delays_a_pass() {
        let mut schedule = healthy();
        let sooner = schedule.last_pass + UNIT;
        schedule.due = sooner;
        schedule.event(Event::Disconnected(0), &timing(), &Notify::new(), || 0);
        assert_eq!(schedule.due, sooner);
    }

    #[test]
    fn a_disconnect_leaves_a_pending_retry_alone() {
        let mut schedule = healthy();
        schedule.passed(Err::<bool, _>(()), &timing());
        let due = schedule.due;
        schedule.event(Event::Disconnected(0), &timing(), &Notify::new(), || 0);
        assert_eq!(schedule.due, due);
    }

    #[test]
    fn an_event_from_a_replaced_stream_is_ignored() {
        let mut schedule = Schedule::new();
        schedule.replace_stream();
        let due = schedule.due + UNIT;
        schedule.due = due;
        schedule.event(Event::Connected(0), &timing(), &Notify::new(), || 0);
        schedule.event(Event::Rev(0, 9), &timing(), &Notify::new(), || 0);
        assert!(!schedule.up);
        assert_eq!(schedule.due, due);
        schedule.event(Event::Connected(1), &timing(), &Notify::new(), || 0);
        schedule.event(Event::Disconnected(0), &timing(), &Notify::new(), || 0);
        assert!(schedule.up);
    }
}
