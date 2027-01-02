//! Browser mode: `POST /api/call/{tool}` (body = args), `GET /api/events` (SSE),
//! `GET /api/health` (JSON) and `POST /api/shutdown`, on 127.0.0.1 only.
//!
//! `--service` runs the same API as the vault's resident core: one process per vault, held by a
//! `flock` on `<state-dir>/core.lock`, on the Unix socket `~/.shards/run/shards-<hash12>.core.sock`
//! that `core.json` names and the phase-0 client dials. It also writes the per-vault
//! `shards-<hash12>.core.token` beside it. The socket serves the same router with no loopback
//! guard: its authenticator is the peer uid, checked per connection before any request is read
//! (`shards_host::uds`). Loopback TCP joins it only for `--port` (browser dev) or when the socket
//! path overflows `sun_path`. `--print-endpoint` and `--shutdown` find that core through the same
//! state dir.
//!
//! A plain `shards-host` retains its browser-development loopback listener and claims the
//! same vault authority as the named daemon
//! (`tech-resident-core-lifecycle/binding-contract.md`).
//!
//! Any web page can make the browser send requests to localhost, and any local process can
//! connect to a loopback port, so four checks guard the loopback TCP API:
//! * the `Host` header must name a loopback host (defeats DNS rebinding, where the attacker's
//!   page becomes "same-origin" with this server);
//! * an `Origin` header, when present, must be a loopback `http://` origin on any port (each
//!   worktree's Vite runs on its own port). `tauri://localhost` is NOT trusted: the desktop app
//!   uses IPC, and on macOS every Tauri app shares that origin;
//! * `/api/call` and `/api/shutdown` require `x-shards-client: 1`. A cross-origin page can only
//!   send a custom header after a CORS preflight, and this server never answers one;
//! * `/api/call`, `/api/shutdown` and `/api/events` require `x-shards-token`, a per-launch secret
//!   written to a 0600 file. The Vite dev proxy reads the file and adds the header, so the browser never
//!   holds it, and a proxied LAN peer or another local user cannot call the API.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::string_slice
)]

#[path = "daemon/jobs.rs"]
mod jobs;

use std::convert::Infallible;
use std::io::{Read, Write};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Extension, Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use shards::core_client::ui::{NATIVE_AGENT_CAPABILITY, NATIVE_BOOTSTRAP_FILE};
use shards::core_client::{
    decode_actor, input_capability, vault_digest, ACTOR_HEADER, MCP_NAME_HEADER,
    MCP_PROFILE_HEADER, PRINCIPAL_HEADER,
};
use shards::mcp::remote::Principal;
use shards::mcp::{schema, ToolProfile};
use shards::spaces::Space;
use shards::ShardsError;
use shards_host::core_service::{self, CoreLock, Manifest, HTTP_TOKEN_FILE, PROTOCOL, VERSION};
use shards_host::uds::{self, PeerListener};
use shards_host::ui_session::{secret as new_token, UiSessions, BOOTSTRAP_FILE};
use shards_host::{Host, VaultChange};
use tokio::sync::{broadcast, watch, Notify};
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

const DEFAULT_PORT: u16 = 7878;
const CLIENT_HEADER: &str = "x-shards-client";
const TOKEN_HEADER: &str = "x-shards-token";
#[path = "service/native.rs"]
mod native;
#[path = "service/network.rs"]
mod network;
#[path = "service/watch_stream.rs"]
mod watch_stream;

const PROTOCOL_HEADER: &str = "x-shards-protocol";
/// How long a `--service` that lost the lock waits for the owner's manifest.
const OWNER_MANIFEST_WAIT: Duration = Duration::from_secs(2);
/// How long `--shutdown` waits for the core to release its lock.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);
/// Overrides where the per-launch token is written (default `~/.shards/run/host-<port>.token`).
const TOKEN_FILE_ENV: &str = "SHARDS_HOST_TOKEN_FILE";
/// Default time a demand-started daemon stays available after its last active lease.
const IDLE_EXIT_SECS: u64 = 300;
/// Change events buffered per SSE subscriber before it lags (and gets a full refresh).
const EVENT_BUFFER: usize = 1024;

const USAGE: &str = "\
shards-host — the Shards UI API on 127.0.0.1 (browser dev mode)

Usage: shards-host [--port <PORT>] [--config <PATH>] [--vault <PATH>]
       shards-host --service [--no-idle] [--port <PORT>] [--config <PATH>] [--vault <PATH>]
       shards-host --print-endpoint | --shutdown [--config <PATH>] [--vault <PATH>]
       shards-host 127.0.0.1:<PORT>      (legacy form; same as --port)

Options:
  --port <PORT>      Port to bind on 127.0.0.1 [default: 7878, or $SHARDS_HOST_PORT;
                     with --service: no TCP unless given, 0 for an ephemeral port]
  --config <PATH>    Config file (above $SHARDS_CONFIG_PATH and ~/.shards/config.toml)
  --vault <PATH>     Vault folder (above $SHARDS_VAULT and [core].vault_path)
  --service          Run as the vault's resident core: one per vault, state in
                     $XDG_RUNTIME_DIR/shards/<key>/ (else ~/.shards/run/<key>/),
                     serving the per-vault socket
                     ~/.shards/run/shards-<hash12>.core.sock (or $SHARDS_CORE_SOCKET)
                     and its token beside it
  --no-idle          Disable idle exit for --service
  --print-endpoint   Print the running core's endpoint from its core.json
  --shutdown         Ask the running core to exit, or clear a dead core's manifest
  -h, --help         Print this help

Every /api/call and /api/events request must carry `x-shards-token: <token>`. The token is
new on every launch and is written (mode 0600) to $SHARDS_HOST_TOKEN_FILE, else to
~/.shards/run/host-<PORT>.token. The Vite dev proxy reads that file and adds the header.
A --service core needs no token on its Unix socket: only the same user can connect. It writes
the per-vault shards-<hash12>.core.token beside its socket for the shared client, and
core.http-token in its state dir only while it also serves loopback TCP: with --port, or when
the socket path is too long for the platform.
";

#[derive(Clone)]
struct AppState {
    ui: Arc<UiSessions>,
    host: Host,
    tx: broadcast::Sender<VaultChange>,
    core: Arc<Core>,
}

/// This process as health and the manifest describe it, plus the live call counter.
struct Core {
    pid: u32,
    native: Option<Arc<native::Native>>,
    jobs: jobs::Jobs,
    permits: Arc<tokio::sync::Semaphore>,
    vault: Option<String>,
    /// The per-vault digest every reply states and the client compares. `None` when the vault
    /// cannot be canonicalised (a standalone host whose config did not load).
    vault_digest: Option<String>,
    started: Instant,
    started_at: String,
    in_flight: AtomicU64,
    /// Milliseconds after `started` at which the latest `/api/call` began.
    last_call_ms: AtomicU64,
    /// `--service` only: the state dir and the manifest kept in it. `None` inside the mutex
    /// once the core is closing, so a late call cannot rewrite a removed manifest.
    manifest: Option<(PathBuf, Mutex<Option<Manifest>>)>,
    // Serializes new calls and leases with shutdown admission.
    lifecycle: Mutex<Lifecycle>,
    maintenance_gate: Mutex<()>,
    observer_error: std::sync::OnceLock<String>,
    idle_secs: AtomicU64,
    /// A linked vault's daemon syncs in the background, so it does not idle out.
    linked: Arc<AtomicBool>,
    config_path: Option<PathBuf>,
    binding_id: Option<String>,
    instance_id: Option<String>,
    /// Notified by `POST /api/shutdown`.
    quit: Notify,
}

#[derive(Default)]
struct Lifecycle {
    closing: bool,
    keep_running: bool,
    leases: usize,
}

struct Lease(Arc<Core>);

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.0.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        state.leases -= 1;
        self.0
            .last_call_ms
            .store(self.0.elapsed_ms(), Ordering::Relaxed);
    }
}

impl Core {
    fn new(vault: Option<String>, manifest: Option<(PathBuf, Manifest)>) -> Core {
        let started_at = shards::timefmt::iso_seconds_z(&shards::timefmt::now_utc());
        let digest = vault
            .as_deref()
            .and_then(|path| vault_digest(FsPath::new(path)).ok());
        Core {
            pid: std::process::id(),
            native: None,
            jobs: jobs::Jobs::default(),
            permits: Arc::new(tokio::sync::Semaphore::new(8)),
            vault,
            vault_digest: digest,
            started: Instant::now(),
            manifest: manifest.map(|(dir, m)| {
                let m = Manifest {
                    started_at: started_at.clone(),
                    ..m
                };
                (dir, Mutex::new(Some(m)))
            }),
            started_at,
            in_flight: AtomicU64::new(0),
            last_call_ms: AtomicU64::new(0),
            lifecycle: Mutex::new(Lifecycle::default()),
            maintenance_gate: Mutex::new(()),
            observer_error: std::sync::OnceLock::new(),
            idle_secs: AtomicU64::new(IDLE_EXIT_SECS),
            linked: Arc::default(),
            config_path: None,
            binding_id: None,
            instance_id: None,
            quit: Notify::new(),
        }
    }

    fn observer_refusal(&self) -> Option<Response> {
        self.observer_error.get().map(|message| {
            envelope(
                StatusCode::SERVICE_UNAVAILABLE,
                "observer_unavailable",
                1,
                format!("filesystem observation is unavailable: {message}"),
            )
        })
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn try_enter(self: &Arc<Self>) -> Option<InFlight> {
        self.admit_work(true)
    }

    fn admit_work(self: &Arc<Self>, refresh_idle: bool) -> Option<InFlight> {
        let state = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        if state.closing {
            return None;
        }
        if refresh_idle {
            self.last_call_ms
                .store(self.elapsed_ms(), Ordering::Relaxed);
        }
        let rose = self.in_flight.fetch_add(1, Ordering::SeqCst) == 0;
        Some(InFlight {
            core: self.clone(),
            rose,
            refresh_idle,
        })
    }

    fn lease(self: &Arc<Self>) -> Option<Lease> {
        let mut state = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        if state.closing {
            return None;
        }
        state.leases += 1;
        Some(Lease(self.clone()))
    }

    fn close_if_idle(&self, timer: bool) -> bool {
        let mut state = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        if self.in_flight.load(Ordering::SeqCst) != 0 {
            return false;
        }
        if timer
            && (state.keep_running
                || self.linked.load(Ordering::SeqCst)
                || self.idle_secs.load(Ordering::Relaxed) == 0
                || state.leases != 0
                || self
                    .elapsed_ms()
                    .saturating_sub(self.last_call_ms.load(Ordering::Relaxed))
                    < self.idle_secs.load(Ordering::Relaxed).saturating_mul(1000))
        {
            return false;
        }
        state.closing = true;
        self.quit.notify_one();
        true
    }

    async fn idle_exit(&self) {
        if self.manifest.is_none() {
            std::future::pending::<()>().await;
        }
        loop {
            let since = self
                .elapsed_ms()
                .saturating_sub(self.last_call_ms.load(Ordering::Relaxed));
            let seconds = self.idle_secs.load(Ordering::Relaxed);
            let remaining = if seconds == 0 {
                1000
            } else {
                seconds.saturating_mul(1000).saturating_sub(since)
            };
            tokio::time::sleep(Duration::from_millis(remaining.clamp(100, 1000))).await;
            if self.close_if_idle(true) {
                return;
            }
        }
    }

    /// Write the manifest with the live counter. A no-op outside `--service` or once closed.
    fn write_manifest(&self) -> std::io::Result<()> {
        let Some((dir, slot)) = &self.manifest else {
            return Ok(());
        };
        let mut slot = slot
            .lock()
            .map_err(|_| std::io::Error::other("manifest lock poisoned"))?;
        match slot.as_mut() {
            Some(m) => {
                m.in_flight =
                    u32::try_from(self.in_flight.load(Ordering::SeqCst)).unwrap_or(u32::MAX);
                m.write(dir)
            }
            None => Ok(()),
        }
    }

    fn close_manifest(&self) {
        if let Some((_, slot)) = &self.manifest {
            if let Ok(mut slot) = slot.lock() {
                *slot = None;
            }
        }
    }

    fn health(&self) -> Value {
        let now = self.elapsed_ms();
        json!({
            // The phase-0 client's contract: `{status, version, protocol, vault, pid,
            // idle_exit_in}` with `vault` the per-vault digest (spawn.md, version handshake).
            "status": "ok",
            "version": VERSION,
            "protocol": PROTOCOL,
            "vault": self.vault_digest.clone().or_else(|| self.vault.clone()),
            "pid": self.pid,
            "idle_exit_in": if self.linked.load(Ordering::SeqCst) || self.lifecycle.lock().unwrap_or_else(|p| p.into_inner()).keep_running { 0 } else { self.idle_secs.load(Ordering::Relaxed).saturating_sub(now.saturating_sub(self.last_call_ms.load(Ordering::Relaxed)) / 1000) },
            "config_path": self.config_path,
            "binding_id": self.binding_id,
            "instance_id": self.instance_id,
            // Retained for the TCP consumers that predate the client contract: desktop's
            // watchdog only reads the status, and the manifest mirrors the same snapshot.
            "ok": true,
            "vault_path": self.vault,
            "started_at": self.started_at,
            "uptime_ms": now,
            "in_flight": self.in_flight.load(Ordering::SeqCst),
            "idle_ms": now.saturating_sub(self.last_call_ms.load(Ordering::Relaxed)),
        })
    }
}

/// One dispatched call. The manifest is refreshed best-effort on the 0→1 and 1→0 edges.
struct InFlight {
    core: Arc<Core>,
    rose: bool,
    refresh_idle: bool,
}

impl InFlight {
    fn finish_scheduled_tick(&mut self, outcome: &shards::todoist::tick::TickOutcome) {
        use shards::todoist::tick::TickOutcome;
        self.refresh_idle = matches!(outcome, TickOutcome::Synced(_) | TickOutcome::Failed(_));
    }

    fn announce(&self) {
        if self.rose {
            let _ = self.core.write_manifest();
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if self.refresh_idle {
            self.core
                .last_call_ms
                .store(self.core.elapsed_ms(), Ordering::Relaxed);
        }
        if self.core.in_flight.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _ = self.core.write_manifest();
        }
    }
}

/// Set by the loopback guard on a request it admitted with the persistent network token, the
/// only credential under which the core accepts a caller-resolved principal.
#[derive(Clone, Copy)]
struct NetworkBearer;

/// What the guard checks a request against.
struct Guard {
    token: String,
    token_file: String,
    network: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
struct Cli {
    port: Option<u16>,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
    help: bool,
    service: bool,
    no_idle: bool,
    print_endpoint: bool,
    shutdown: bool,
}

fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match flag {
            "-h" | "--help" => cli.help = true,
            "--service" => cli.service = true,
            "--no-idle" => cli.no_idle = true,
            "--print-endpoint" => cli.print_endpoint = true,
            "--shutdown" => cli.shutdown = true,
            "--port" => {
                let v = value("--port")?;
                cli.port = Some(v.parse().map_err(|_| format!("invalid --port: {v}"))?);
            }
            "--config" => cli.config = Some(PathBuf::from(value("--config")?)),
            "--vault" => cli.vault = Some(PathBuf::from(value("--vault")?)),
            // Legacy spike form: a positional `127.0.0.1:PORT` / `localhost:PORT`. Only the
            // port is taken; the bind address is always 127.0.0.1.
            other if !other.starts_with('-') && cli.port.is_none() => {
                let port = other
                    .rsplit_once(':')
                    .filter(|(host, _)| loopback_host(host))
                    .and_then(|(_, p)| p.parse().ok())
                    .ok_or_else(|| format!("unexpected argument: {other} (use --port)"))?;
                cli.port = Some(port);
            }
            other => return Err(format!("unexpected argument: {other}")),
        }
    }
    let modes = [cli.service, cli.print_endpoint, cli.shutdown];
    if modes.iter().filter(|m| **m).count() > 1 {
        return Err("--service, --print-endpoint and --shutdown are exclusive".to_string());
    }
    if cli.port.is_some() && (cli.print_endpoint || cli.shutdown) {
        return Err("--port applies only when serving".to_string());
    }
    if cli.no_idle && !cli.service {
        return Err("--no-idle applies only with --service".into());
    }
    Ok(cli)
}

/// `localhost`, `127.0.0.1` or `[::1]`, with an optional numeric port. Anything else —
/// userinfo, a path, a look-alike name such as `localhost.evil.example` — is not loopback.
fn loopback_host(host: &str) -> bool {
    let (name, port) = match host.strip_prefix('[') {
        Some(v6) => {
            let Some((name, after)) = v6.split_once(']') else {
                return false;
            };
            if after.is_empty() {
                (name, None)
            } else if let Some(port) = after.strip_prefix(':') {
                (name, Some(port))
            } else {
                return false;
            }
        }
        None => match host.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        },
    };
    let port_ok = port.is_none_or(|p| {
        !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok()
    });
    port_ok
        && matches!(
            name.to_ascii_lowercase().as_str(),
            "localhost" | "127.0.0.1" | "::1"
        )
}

/// `http://` plus a loopback authority, on any port. `null`, `tauri://…`, `https://…` and
/// every non-loopback origin are refused.
fn loopback_origin(origin: &str) -> bool {
    origin.strip_prefix("http://").is_some_and(loopback_host)
}

/// Equal-length byte compare whose time does not depend on where the first mismatch is.
fn token_matches(given: &[u8], expected: &[u8]) -> bool {
    given.len() == expected.len()
        && given
            .iter()
            .zip(expected)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

/// A refused request: `403 forbidden` for a foreign Host/Origin or a missing client header,
/// `401 unauthorized` for a missing or wrong launch token.
type Refusal = (StatusCode, String);

fn refuse(status: StatusCode, message: String) -> Response {
    let kind = if status == StatusCode::UNAUTHORIZED {
        "unauthorized"
    } else {
        "forbidden"
    };
    (
        status,
        Json(serde_json::json!({"kind": kind, "message": message})),
    )
        .into_response()
}

/// The checks every route shares; `/api/call` and `/api/shutdown` additionally need the client
/// header, and those two plus `/api/events` need the launch token. `Ok(true)` means the token
/// was the persistent network bearer rather than this launch's token.
fn check(headers: &HeaderMap, path: &str, guard: &Guard) -> Result<bool, Refusal> {
    let forbidden = |m: String| Err((StatusCode::FORBIDDEN, m));
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !loopback_host(host) {
        return forbidden("host header must name localhost".to_string());
    }
    if let Some(origin) = headers.get("origin") {
        if !origin.to_str().is_ok_and(loopback_origin) {
            return forbidden("origin not allowed".to_string());
        }
    }
    let needs_client = path.starts_with("/api/call")
        || path == "/api/capabilities"
        || path.starts_with("/api/jobs/")
        || path.starts_with("/api/ui/")
        || matches!(
            path,
            "/api/shutdown"
                | "/api/keep-alive"
                | "/api/lease"
                | "/api/watch"
                | "/api/daemon/status"
        );
    if needs_client {
        let ok = headers
            .get(CLIENT_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == "1");
        if !ok {
            return forbidden(format!("missing {CLIENT_HEADER}: 1"));
        }
    }
    let mut network_bearer = false;
    if needs_client || path.starts_with("/api/events") {
        let ok = headers.get(TOKEN_HEADER).is_some_and(|v| {
            let launch = token_matches(v.as_bytes(), guard.token.as_bytes());
            let network = (path.starts_with("/api/call/")
                || path.starts_with("/api/events")
                || path == "/api/shutdown")
                && guard
                    .network
                    .as_ref()
                    .is_some_and(|token| token_matches(v.as_bytes(), token.as_bytes()));
            network_bearer = network && !launch;
            launch | network
        });
        if !ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                format!(
                    "missing or wrong {TOKEN_HEADER}: send the token in {} (the Vite dev proxy adds it)",
                    guard.token_file
                ),
            ));
        }
    }
    Ok(network_bearer)
}

async fn guard(State(g): State<Arc<Guard>>, mut req: Request, next: Next) -> Response {
    match check(req.headers(), req.uri().path(), &g) {
        Ok(network) => {
            if network {
                req.extensions_mut().insert(NetworkBearer);
            }
            next.run(req).await
        }
        Err((status, message)) => refuse(status, message),
    }
}

/// `{kind, code, message}`: the core's error envelope, `code` being the CLI exit status.
fn envelope(status: StatusCode, kind: &str, code: i32, message: String) -> Response {
    (
        status,
        Json(json!({"kind": kind, "code": code, "message": message})),
    )
        .into_response()
}

/// Health without a negotiation header is also available for operator diagnostics.
fn version_refusal(headers: &HeaderMap) -> Option<Response> {
    if !headers.contains_key(PROTOCOL_HEADER) && !headers.contains_key("x-shards-version") {
        return None;
    }
    protocol_refusal(headers)
}

fn protocol_refusal(headers: &HeaderMap) -> Option<Response> {
    let get = |key| headers.get(key).and_then(|v| v.to_str().ok());
    let protocol = get(PROTOCOL_HEADER)
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    let version = get("x-shards-version").unwrap_or("unknown");
    let major = |v: &str| v.split('.').next().and_then(|n| n.parse::<u64>().ok());
    let (kind, message) = if protocol != PROTOCOL {
        (
            "protocol_mismatch",
            format!("core speaks protocol {PROTOCOL}, client {protocol}"),
        )
    } else if major(version) != major(VERSION) {
        (
            "core_version_mismatch",
            format!("core version {VERSION} is incompatible with client {version}"),
        )
    } else {
        return None;
    };
    Some((StatusCode::CONFLICT, Json(json!({
        "kind":kind, "code":1, "message":message, "core_protocol":PROTOCOL, "core_version":VERSION,
        "client_protocol":protocol, "client_version":version,
        "next_action":"finish active work, run shards daemon stop, then shards daemon start from the intended installation"
    }))).into_response())
}

fn request_refusal(headers: &HeaderMap, core: &Core) -> Option<Response> {
    if let Some(response) = protocol_refusal(headers) {
        return Some(response);
    }
    for (header, expected) in [
        ("x-shards-binding", core.binding_id.as_deref()),
        ("x-shards-instance", core.instance_id.as_deref()),
    ] {
        if headers
            .get(header)
            .is_some_and(|value| value.to_str().ok() != expected)
        {
            return Some(envelope(
                StatusCode::CONFLICT,
                "binding_mismatch",
                1,
                "daemon authority differs; reconnect to the selected configuration".into(),
            ));
        }
    }
    if let Some(expected) = headers.get("x-shards-vault") {
        if expected.to_str().ok() != core.vault_digest.as_deref() {
            return Some(envelope(
                StatusCode::FORBIDDEN,
                "vault_mismatch",
                1,
                "daemon serves another vault".into(),
            ));
        }
    }
    None
}

fn mcp_profile(headers: &HeaderMap) -> Option<ToolProfile> {
    match headers.get(MCP_PROFILE_HEADER) {
        Some(raw) => raw.to_str().ok().and_then(ToolProfile::parse),
        None => Some(ToolProfile::All),
    }
}

fn unknown_operation() -> Response {
    envelope(
        StatusCode::UNPROCESSABLE_ENTITY,
        "unknown_tool",
        2,
        "operation unavailable for this caller".into(),
    )
}

async fn capabilities(
    State(st): State<AppState>,
    net: Option<Extension<network::NetCtx>>,
    unix: Option<Extension<native::Unix>>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = request_refusal(&headers, &st.core) {
        return r;
    }
    // A network caller with the read scope alone never sees a mutating tool.
    let net_read_only = net.as_ref().is_some_and(|Extension(n)| !n.write);
    let Some(profile) = mcp_profile(&headers) else {
        return unknown_operation();
    };
    let ui = !headers.contains_key(MCP_PROFILE_HEADER) && st.ui.admits(&headers);
    if headers.contains_key(shards_host::ui_session::SESSION_HEADER) && !ui {
        return ui_refusal();
    }
    let cli = !headers.contains_key(MCP_PROFILE_HEADER)
        && headers
            .get("x-shards-surface")
            .and_then(|v| v.to_str().ok())
            == Some("cli");
    let native = unix.and_then(|_| native::admit(&st, &headers));
    let Some(in_flight) = st.core.try_enter() else {
        return busy_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        in_flight.announce();
        let _active = in_flight;
        let spaces = st.host.enabled_spaces()?;
        let mut ids = Vec::new();
        for tool in &schema::TOOLS {
            if !profile.mounts(tool.name)
                || shards_host::tool_space(tool.name).is_some_and(|s| !spaces.contains(&s))
                || (net_read_only && shards_host::tool_mutates(tool.name))
            {
                continue;
            }
            ids.push(tool.name.to_owned());
            ids.extend(
                tool.params
                    .iter()
                    .filter(|p| !p.kind.is_required())
                    .map(|p| input_capability(tool.name, p.name)),
            );
        }
        if ui {
            for name in shards_host::HOST_TOOLS {
                if shards_host::tool_space(name).is_some_and(|s| !spaces.contains(&s)) {
                    continue;
                }
                ids.push(name.to_owned());
                if let Some((_, optional)) = shards_host::ui_inputs(name) {
                    ids.extend(optional.iter().map(|k| input_capability(name, k)));
                }
            }
        }
        if cli {
            ids.extend(shards::cli::daemon_capabilities::ids(&spaces));
            ids.push(shards::cli::watch::STREAM_CAPABILITY.to_owned());
        }
        if native.is_some_and(|(_, authority)| authority.is_live()) {
            ids.push(NATIVE_AGENT_CAPABILITY.to_owned());
        }
        let mut response = json!({"capabilities":ids});
        if ui {
            let mut required = serde_json::Map::new();
            for name in ids.iter().filter(|id| !id.contains('.')) {
                if let Some((keys, _)) = shards_host::ui_inputs(name) {
                    required.insert(name.clone(), json!(keys));
                } else if let Some(tool) = schema::find(name) {
                    required.insert(
                        name.clone(),
                        json!(tool
                            .params
                            .iter()
                            .filter(|p| p.kind.is_required())
                            .map(|p| p.name)
                            .collect::<Vec<_>>()),
                    );
                }
            }
            response["required_inputs"] = Value::Object(required);
            response["read_only"] = json!(ids
                .iter()
                .filter(|id| !id.contains('.') && !shards_host::tool_mutates(id))
                .collect::<Vec<_>>());
        }
        Ok::<_, ShardsError>(response)
    })
    .await;
    match result {
        Ok(Ok(response)) => Json(response).into_response(),
        Ok(Err(e)) => envelope(
            StatusCode::UNPROCESSABLE_ENTITY,
            e.kind(),
            e.code(),
            e.to_string(),
        ),
        Err(e) => envelope(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            1,
            e.to_string(),
        ),
    }
}

/// A refused `/api/call` query. A bad `shape` value is an argument failure (422 `validation`);
/// any other key is a malformed request (400 `bad_request`).
#[derive(Debug, PartialEq)]
enum QueryRefusal {
    /// The `shape` key carries an unknown value, or two pairs disagree.
    Shape(String),
    /// A query key this endpoint does not define, as written.
    Key(String),
}

/// The `shape` query parameter of `/api/call`: `Ok(true)` for `shape=cli`, `Ok(false)` for
/// `shape=mcp` or an absent key (the agent-MCP shape the desktop reads).
fn cli_shape(uri: &axum::http::Uri) -> Result<bool, QueryRefusal> {
    let mut shape: Option<bool> = None;
    for pair in uri
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        let Some(("shape", value)) = pair.split_once('=') else {
            return Err(QueryRefusal::Key(pair.to_string()));
        };
        let cli = match value {
            "cli" => true,
            "mcp" => false,
            other => {
                return Err(QueryRefusal::Shape(format!(
                    "unknown shape '{other}': use shape=mcp or shape=cli"
                )))
            }
        };
        if shape.is_some_and(|seen| seen != cli) {
            return Err(QueryRefusal::Shape(
                "conflicting shape parameters: use shape=mcp or shape=cli".to_string(),
            ));
        }
        shape = Some(cli);
    }
    Ok(shape.unwrap_or(false))
}

async fn call(
    State(st): State<AppState>,
    Path(tool): Path<String>,
    uri: axum::http::Uri,
    net: Option<Extension<network::NetCtx>>,
    headers: HeaderMap,
    bearer: Option<axum::Extension<NetworkBearer>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    // Before spawn_blocking: a refused call never reaches the dispatcher.
    if let Some(refusal) = request_refusal(&headers, &st.core) {
        return refusal;
    }
    let cli = match cli_shape(&uri) {
        Ok(cli) => cli,
        Err(QueryRefusal::Shape(message)) => {
            return envelope(StatusCode::UNPROCESSABLE_ENTITY, "validation", 2, message)
        }
        Err(QueryRefusal::Key(pair)) => {
            return envelope(
                StatusCode::BAD_REQUEST,
                "bad_request",
                2,
                format!("unknown /api/call query '{pair}'; only shape=mcp|cli is defined"),
            )
        }
    };
    let body = match body {
        Ok(v) => v,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return envelope(
                e.status(),
                "payload_too_large",
                2,
                "daemon call exceeds the 16 MiB wire limit".into(),
            )
        }
        Err(_) => {
            return envelope(
                StatusCode::BAD_REQUEST,
                "bad_request",
                2,
                "invalid JSON request body".into(),
            )
        }
    };
    let mime = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim();
    let args = if mime == shards::core_client::text_frame::MIME {
        if !cli
            || tool != shards::cli::daemon_request::CAPABILITY
            || headers.contains_key(MCP_PROFILE_HEADER)
            || headers
                .get("x-shards-surface")
                .and_then(|v| v.to_str().ok())
                != Some("cli")
        {
            return unknown_operation();
        }
        match shards::core_client::text_frame::decode(&body) {
            Ok(v) => v,
            Err(e) => return envelope(StatusCode::BAD_REQUEST, "bad_request", 2, e),
        }
    } else if body.is_empty() {
        json!({})
    } else if mime.eq_ignore_ascii_case("application/json") {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                return envelope(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    2,
                    "invalid JSON request body".into(),
                )
            }
        }
    } else {
        return envelope(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "bad_request",
            2,
            "unsupported daemon request format".into(),
        );
    };
    let host = st.host.clone();
    let mcp = headers.contains_key(MCP_PROFILE_HEADER);
    let ui = !mcp && st.ui.admits(&headers);
    if headers.contains_key(shards_host::ui_session::SESSION_HEADER) && !ui {
        return ui_refusal();
    }
    if tool.starts_with("host_") && !ui {
        return ui_refusal();
    }
    let Some(profile) = mcp_profile(&headers) else {
        return unknown_operation();
    };
    if cli
        && (mcp
            || headers
                .get("x-shards-surface")
                .and_then(|v| v.to_str().ok())
                != Some("cli"))
    {
        return unknown_operation();
    }
    if !cli && !tool.starts_with("host_") {
        let Some(def) = schema::find(&tool).filter(|_| profile.mounts(&tool)) else {
            return unknown_operation();
        };
        let Some(map) = args.as_object() else {
            return envelope(
                StatusCode::BAD_REQUEST,
                "bad_request",
                2,
                "tool arguments must be an object".into(),
            );
        };
        if let Some(key) = map
            .keys()
            .find(|k| !def.params.iter().any(|p| p.name == k.as_str()))
        {
            return envelope(
                StatusCode::UNPROCESSABLE_ENTITY,
                "unsupported_input",
                2,
                format!("{tool} does not accept {key}"),
            );
        }
    }
    if ui && tool.starts_with("host_") {
        let Some((required, optional)) = shards_host::ui_inputs(&tool) else {
            return unknown_operation();
        };
        let Some(fields) = args.as_object() else {
            return envelope(
                StatusCode::BAD_REQUEST,
                "bad_request",
                2,
                "UI arguments must be an object".into(),
            );
        };
        if let Some(key) = fields
            .keys()
            .find(|k| !required.contains(&k.as_str()) && !optional.contains(&k.as_str()))
        {
            return envelope(
                StatusCode::UNPROCESSABLE_ENTITY,
                "unsupported_input",
                2,
                format!("{tool} does not accept {key}"),
            );
        }
    }
    // Off loopback the caller acts as [core.network].actor and nothing else: an identity
    // argument must be absent or equal it, and the guard has already removed the headers a
    // local caller would use to name itself.
    if let Some(Extension(net)) = &net {
        if !cli {
            if let Some(key) = shards_host::network::foreign_identity(&args, &net.actor) {
                return envelope(
                    StatusCode::FORBIDDEN,
                    "identity_mismatch",
                    2,
                    format!("{key} must be absent or equal [core.network].actor"),
                );
            }
        }
    }
    let read_identity = |key| {
        headers
            .get(key)
            .map(|h| h.to_str().ok().and_then(decode_actor).ok_or(()))
            .transpose()
    };
    let (Ok(actor), Ok(client_name)) =
        (read_identity(ACTOR_HEADER), read_identity(MCP_NAME_HEADER))
    else {
        return envelope(
            StatusCode::BAD_REQUEST,
            "bad_request",
            2,
            "invalid encoded caller identity".into(),
        );
    };
    let actor = match &net {
        Some(Extension(net)) => Some(net.actor.clone()),
        None => actor,
    };
    // Restrict-only: a principal narrows an agent call and is accepted solely from the loopback
    // listener under the network bearer. Anything else that carries one is refused, never run
    // as an unrestricted local call.
    let principal = match headers.get_all(PRINCIPAL_HEADER).iter().collect::<Vec<_>>()[..] {
        [] => None,
        [value] => {
            if bearer.is_none() || !mcp || cli || tool.starts_with("host_") {
                return principal_refusal(
                    "a remote principal is accepted only on the loopback listener under the network token",
                );
            }
            let parsed = value
                .to_str()
                .ok()
                .and_then(decode_actor)
                .and_then(|wire| Principal::from_wire(&wire).ok());
            match parsed {
                Some(p) if actor.as_deref() == Some(p.actor()) => Some(p),
                _ => return principal_refusal("remote principal refused"),
            }
        }
        _ => return principal_refusal("remote principal refused"),
    };
    let spec = if cli && tool == shards::cli::daemon_request::CAPABILITY {
        match shards::cli::daemon_request::Invocation::deserialize(&args) {
            Ok(invocation) => (invocation.long_running(), invocation.mutates()),
            Err(e) => {
                return envelope(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation",
                    2,
                    e.to_string(),
                )
            }
        }
    } else {
        let long = matches!(
            tool.as_str(),
            "shards_search"
                | "shards_memory_recall"
                | "host_todoist_sync"
                | "host_todoist_connect"
                | "host_hub_link"
                | "host_hub_sync_now"
                | "host_hub_unlink"
                | "host_hub_todoist_set_credential"
        );
        (long, shards_host::tool_mutates(&tool))
    };
    let Ok(Ok(permit)) = tokio::time::timeout(
        Duration::from_secs(1),
        st.core.permits.clone().acquire_owned(),
    )
    .await
    else {
        return overloaded();
    };
    let Some(in_flight) = st.core.try_enter() else {
        return busy_response();
    };
    let accepts_jobs =
        principal.is_none() && headers.get("x-shards-jobs").is_some_and(|v| v == "1");
    let id = if spec.0 && accepts_jobs {
        let Ok(id) = new_token() else {
            return envelope(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                1,
                "unable to allocate a job handle".into(),
            );
        };
        if !st.core.jobs.reserve(&id, jobs::scope(&tool, &headers)) {
            return overloaded();
        }
        Some(id)
    } else {
        None
    };
    let core = st.core.clone();
    let job_id = id.clone();
    let issues_agent_token = tool == "host_hub_token_create";
    let work = tokio::task::spawn_blocking(move || {
        let _slot = permit;
        in_flight.announce();
        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if cli {
                match host.call_cli(&tool, &args, actor.as_deref()) {
                    Ok(v) => (StatusCode::OK, v),
                    Err(failure) => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        json!({"kind":"domain","message":failure.envelope,"code":failure.code}),
                    ),
                }
            } else {
                let r = if let Some(principal) = principal {
                    match host.admit_principal(&principal) {
                        Ok(config) => host.call_principal(config, &tool, &args, principal),
                        Err(_) => {
                            return (
                                StatusCode::FORBIDDEN,
                                json!({"kind":"forbidden","code":2,"message":"remote principal is not declared in this vault"}),
                            )
                        }
                    }
                } else if ui {
                    host.call_ui(&tool, &args, actor.as_deref())
                } else {
                    host.call_agent(&tool, &args, profile, actor, client_name)
                };
                match r {
                    Ok(v) => (StatusCode::OK, v),
                    Err(e) => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        serde_json::to_value(e).unwrap_or(Value::Null),
                    ),
                }
            }
        }))
        .unwrap_or_else(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"kind":"internal","code":1,"message":"daemon operation failed"}),
            )
        });
        host.observe_created_roots();
        if let Some(id) = job_id {
            core.jobs.complete(&id, reply.0, &reply.1, spec.1);
        }
        drop(in_flight);
        reply
    });
    if let Some(id) = id {
        return (
            StatusCode::ACCEPTED,
            Json(json!({"job":id,"mutation":spec.1})),
        )
            .into_response();
    }
    // cli.v1 bootstrap clients require the final result on this same connection.
    if spec.0 {
        return match work.await {
            Ok((status, value)) => (status, Json(value)).into_response(),
            Err(_) => envelope(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                1,
                "daemon operation failed".into(),
            ),
        };
    }
    let deadline = if spec.1 { 60 } else { 10 };
    let mut response = match tokio::time::timeout(Duration::from_secs(deadline), work).await {
        Ok(Ok((status, value))) => (status, Json(value)).into_response(),
        Ok(Err(_)) => envelope(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            1,
            "daemon operation failed".into(),
        ),
        Err(_) if spec.1 => envelope(
            StatusCode::GATEWAY_TIMEOUT,
            "outcome_unknown",
            1,
            "operation timed out after admission; reconcile before retrying".into(),
        ),
        Err(_) => envelope(
            StatusCode::SERVICE_UNAVAILABLE,
            "core_timeout",
            1,
            "operation timed out".into(),
        ),
    };
    if issues_agent_token {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

async fn job_status(
    State(st): State<AppState>,
    Path((tool, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = request_refusal(&headers, &st.core) {
        return response;
    }
    if headers.contains_key("x-shards-ui-session") && !st.ui.admits(&headers) {
        return ui_refusal();
    }
    let Some(_active) = st.core.try_enter() else {
        return busy_response();
    };
    st.core.jobs.poll(&id, jobs::scope(&tool, &headers))
}

/// What a subscriber gets for one broadcast item. A subscriber that fell behind lost some
/// changes, so it is told that every space changed and refetches everything.
fn change_event(item: Result<VaultChange, BroadcastStreamRecvError>) -> VaultChange {
    match item {
        Ok(change) => change,
        Err(BroadcastStreamRecvError::Lagged(_)) => VaultChange {
            spaces: Space::ALL.iter().map(|s| s.name().to_string()).collect(),
            paths: Vec::new(),
        },
    }
}

async fn health(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(refusal) = version_refusal(&headers) {
        return refusal;
    }
    Json(st.core.health()).into_response()
}

/// Stop serving once idle. The full drain under the flock is idle exit's job; this refuses
/// while any call is in flight and otherwise triggers the graceful shutdown.
fn management_refusal(headers: &HeaderMap, core: &Core) -> Option<Response> {
    let bad_vault = headers
        .get("x-shards-vault")
        .is_some_and(|v| v.to_str().ok() != core.vault_digest.as_deref());
    let bad_pid = headers
        .get("x-shards-expected-pid")
        .is_some_and(|v| v.to_str().ok().and_then(|p| p.parse::<u32>().ok()) != Some(core.pid));
    (bad_vault || bad_pid).then(|| {
        envelope(
            StatusCode::CONFLICT,
            "daemon_changed",
            1,
            "daemon identity changed; check status before retrying".into(),
        )
    })
}

async fn shutdown(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(refusal) = management_refusal(&headers, &st.core) {
        return refusal;
    }
    let n = st.core.in_flight.load(Ordering::SeqCst);
    if !st.core.close_if_idle(false) {
        return envelope(
            StatusCode::SERVICE_UNAVAILABLE,
            "core_busy",
            1,
            format!("core has {n} call(s) in flight; retry when idle"),
        );
    }
    (StatusCode::OK, Json(json!({"ok": true}))).into_response()
}

fn principal_refusal(message: &str) -> Response {
    envelope(StatusCode::FORBIDDEN, "forbidden", 2, message.into())
}

fn ui_refusal() -> Response {
    envelope(
        StatusCode::FORBIDDEN,
        "host_tool_refused",
        2,
        "an admitted local UI session is required".into(),
    )
}

async fn open_ui_session(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(response) = request_refusal(&headers, &st.core) {
        return response;
    }
    let lifecycle = st.core.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
    if lifecycle.closing {
        return busy_response();
    }
    match st.ui.issue(&headers) {
        Ok(Some(session)) => Json(json!({ "session": session })).into_response(),
        Ok(None) => ui_refusal(),
        Err(e) => envelope(
            StatusCode::SERVICE_UNAVAILABLE,
            "core_busy",
            1,
            e.to_string(),
        ),
    }
}

async fn close_ui_session(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(response) = request_refusal(&headers, &st.core) {
        return response;
    }
    if !st.ui.revoke(&headers) {
        return ui_refusal();
    }
    if let Some((native, session)) = st.core.native.as_ref().zip(
        headers
            .get(shards_host::ui_session::SESSION_HEADER)
            .and_then(|value| value.to_str().ok()),
    ) {
        let workers = native.cancel_session(session);
        let reaped = async {
            for mut worker in workers {
                let _ = worker.changed().await;
            }
        };
        if tokio::time::timeout(SHUTDOWN_WAIT, reaped).await.is_err() {
            return envelope(
                StatusCode::SERVICE_UNAVAILABLE,
                "core_busy",
                1,
                "The UI session was revoked. Its agent is still stopping".to_owned(),
            );
        }
        native.sweep();
    }
    Json(json!({ "ok": true })).into_response()
}

async fn ui_open_path(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(args): Json<Value>,
) -> Response {
    if let Some(response) = request_refusal(&headers, &st.core) {
        return response;
    }
    if !st.ui.admits(&headers) {
        return ui_refusal();
    }
    let Some(in_flight) = st.core.try_enter() else {
        return busy_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let _keep_alive = in_flight;
        st.host
            .openable_path(args["path"].as_str().unwrap_or_default())
    })
    .await;
    match result {
        Ok(Ok(path)) => Json(json!({ "path": path })).into_response(),
        Ok(Err(err)) => (StatusCode::UNPROCESSABLE_ENTITY, Json(err)).into_response(),
        Err(error) => envelope(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            1,
            error.to_string(),
        ),
    }
}

/// The call was refused before any of its work started, by a daemon that goes on running.
fn overloaded() -> Response {
    envelope(
        StatusCode::SERVICE_UNAVAILABLE,
        "core_busy",
        1,
        shards::core_client::OVERLOADED.to_string(),
    )
}

/// The daemon is closing. Clients read the message to tell this from [`overloaded`].
fn busy_response() -> Response {
    envelope(
        StatusCode::SERVICE_UNAVAILABLE,
        "core_busy",
        1,
        "daemon is shutting down".to_string(),
    )
}

async fn keep_alive(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(refusal) = management_refusal(&headers, &st.core) {
        return refusal;
    }
    let mut lifecycle = st.core.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
    if lifecycle.closing {
        return busy_response();
    }
    lifecycle.keep_running = true;
    Json(json!({"ok": true})).into_response()
}

async fn session_lease(State(st): State<AppState>) -> Response {
    let Some(lease) = st.core.lease() else {
        return busy_response();
    };
    let stream = futures_util::stream::pending::<Result<Event, Infallible>>().map(move |event| {
        let _ = &lease;
        event
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(1)))
        .into_response()
}

async fn events(
    State(st): State<AppState>,
    unix: Option<Extension<native::Unix>>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = request_refusal(&headers, &st.core) {
        return response;
    }
    if !st.ui.admits(&headers) {
        return ui_refusal();
    }
    if let Some(response) = st.core.observer_refusal() {
        return response;
    }
    let Some(lease) = st.core.lease() else {
        return busy_response();
    };
    let Some((mut admitted, native_stream)) = st.ui.subscribe_events(&headers, unix.is_some())
    else {
        return ui_refusal();
    };
    let stream = BroadcastStream::new(st.tx.subscribe()).map(move |item| {
        let _ = &lease;
        let _ = &native_stream;
        Ok::<_, Infallible>(
            Event::default()
                .event("vault-changed")
                .data(serde_json::to_string(&change_event(item)).unwrap_or_default()),
        )
    });
    let stream = futures_util::StreamExt::take_until(stream, async move {
        let _ = admitted.changed().await;
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// Shared routes, with native control mounted only on the owner-only Unix listener.
fn router(
    host: Host,
    tx: broadcast::Sender<VaultChange>,
    core: Arc<Core>,
    ui: Arc<UiSessions>,
    unix: bool,
) -> Router {
    let router = Router::new()
        .route(
            "/api/call/{tool}",
            post(call).layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/capabilities", get(capabilities))
        .route("/api/jobs/{tool}/{id}", get(job_status))
        .route("/api/events", get(events))
        .route(
            "/api/ui/session",
            post(open_ui_session).delete(close_ui_session),
        )
        .route("/api/ui/open-path", post(ui_open_path))
        .route("/api/health", get(health))
        .route("/api/lease", get(session_lease))
        .route("/api/watch", post(watch_stream::subscribe))
        .route("/api/keep-alive", post(keep_alive))
        .route(
            "/api/daemon/status",
            get(|State(st): State<AppState>| async move { Json(st.core.health()) }),
        )
        .route("/api/shutdown", post(shutdown));
    let router = if unix {
        router
            .route("/api/native/agent", post(native::control))
            .layer(Extension(native::Unix))
    } else {
        router
    };
    router.with_state(AppState { host, tx, core, ui })
}

/// [`router`] behind the loopback guard: what loopback TCP serves.
fn app(
    host: Host,
    tx: broadcast::Sender<VaultChange>,
    core: Arc<Core>,
    guard_state: Arc<Guard>,
    ui: Arc<UiSessions>,
) -> Router {
    router(host, tx, core, ui, false).layer(middleware::from_fn_with_state(guard_state, guard))
}

/// `$SHARDS_HOST_TOKEN_FILE`, else `~/.shards/run/host-<port>.token`: keyed by port so
/// several hosts can run at once, and at a path the Vite config can compute too.
fn token_path(port: u16) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(TOKEN_FILE_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())?;
    Some(
        PathBuf::from(home)
            .join(".shards")
            .join("run")
            .join(format!("host-{port}.token")),
    )
}

/// Write the token to a fresh 0600 file. A stale file or symlink at the path is unlinked first
/// (never followed), and the new file is created exclusively, so a planted link fails closed.
fn write_token(path: &FsPath, token: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir)?;
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            return Err(std::io::Error::other("the token path is a directory"));
        }
        Ok(_) => std::fs::remove_file(path)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The umask can only narrow the create mode; pin it exactly.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(token.as_bytes())?;
    file.sync_all()
}

/// The launch token's file, removed when the host exits by any path that unwinds: a clean
/// shutdown after a signal, or an early error return after the token was written. A stale
/// bearer secret must not outlive the process that honours it.
struct TokenFile {
    path: PathBuf,
    token: String,
}

impl Drop for TokenFile {
    fn drop(&mut self) {
        remove_token_if_ours(&self.path, &self.token);
    }
}

/// Unlink `path` only while it still holds `token`, so a newer host that rewrote the file
/// (same `$SHARDS_HOST_TOKEN_FILE`) keeps its own.
fn remove_token_if_ours(path: &FsPath, token: &str) {
    if std::fs::read_to_string(path).is_ok_and(|t| t == token) {
        let _ = std::fs::remove_file(path);
    }
}

/// The port a `host-<port>.token` file name belongs to.
fn token_file_port(name: &str) -> Option<u16> {
    name.strip_prefix("host-")?
        .strip_suffix(".token")?
        .parse()
        .ok()
}

/// Remove `host-<port>.token` files in `dir` whose port no longer accepts a connection: hosts
/// that died without cleaning up (SIGKILL, a crash). `own` is never touched, and a port that
/// answers keeps its file whoever holds it. Returns the removed paths.
fn sweep_stale_tokens(dir: &FsPath, own: u16) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(port) = name.to_str().and_then(token_file_port) else {
            continue;
        };
        if port == own || entry.file_type().map_or(true, |t| !t.is_file()) {
            continue;
        }
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_err() {
            let path = entry.path();
            if std::fs::remove_file(&path).is_ok() {
                removed.push(path);
            }
        }
    }
    removed
}

/// Register both signals before publishing any socket, token or manifest.
fn shutdown_signal() -> std::io::Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    })
}

/// How long open connections (SSE streams never end on their own) get after a shutdown signal.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

pub(crate) fn main() {
    shards_host::agent_sessions::exec_pinned_adapter_if_requested();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let named_daemon = env!("CARGO_BIN_NAME") == "shards-daemon";
    if raw.as_slice() == ["--version"] || raw.as_slice() == ["-V"] {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let usage = if named_daemon {
        "Usage: shards-daemon [--service | --print-endpoint | --shutdown] [--no-idle] [--vault <PATH>] [--config <PATH>] [--port <PORT>]
       shards-daemon --version

Serve one local Markdown vault. Without a mode, start the service.
"
    } else {
        USAGE
    };
    let cli = match parse_args(&raw) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}: {e}\n\n{usage}", env!("CARGO_BIN_NAME"));
            std::process::exit(2);
        }
    };
    if cli.help {
        print!("{usage}");
        return;
    }
    let config = cli
        .config
        .or_else(|| std::env::var_os("SHARDS_CONFIG_PATH").map(PathBuf::from));
    let vault = cli
        .vault
        .or_else(|| std::env::var_os("SHARDS_VAULT").map(PathBuf::from));
    if cli.print_endpoint {
        std::process::exit(print_endpoint(config.as_deref(), vault.as_deref()));
    }
    if cli.shutdown {
        std::process::exit(shutdown_core(config.as_deref(), vault.as_deref()));
    }
    let dev = !named_daemon && !cli.service;
    let idle_override = match idle_timeout_override(dev || cli.no_idle) {
        Ok(value) => value,
        Err(message) => {
            eprintln!("{}: {message}", env!("CARGO_BIN_NAME"));
            std::process::exit(2);
        }
    };
    // The lock comes before the runtime, the scheduler and the watcher: a loser starts nothing.
    let port = if named_daemon || cli.service {
        cli.port
    } else {
        Some(
            cli.port
                .or_else(|| std::env::var("SHARDS_HOST_PORT").ok()?.parse().ok())
                .unwrap_or(DEFAULT_PORT),
        )
    };
    let service = match claim_service(config.as_deref(), vault.as_deref(), port) {
        Claim::Serve(s) => s,
        Claim::Exit(code) => std::process::exit(code),
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("shards-host: tokio runtime: {e}");
            std::process::exit(1);
        }
    };
    let code = runtime.block_on(serve(port, config, vault, service, dev, idle_override));
    // Admitted calls have drained. A background pass may still wait for the hub; it is
    // crash-safe, and a stop or upgrade must not wait for it.
    runtime.shutdown_timeout(Duration::from_millis(500));
    std::process::exit(code);
}

fn idle_timeout_override(disabled: bool) -> Result<Option<u64>, &'static str> {
    if disabled {
        return Ok(Some(0));
    }
    std::env::var("SHARDS_CORE_IDLE_TIMEOUT")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            value
                .trim()
                .parse()
                .map_err(|_| "SHARDS_CORE_IDLE_TIMEOUT must be a non-negative integer of seconds")
        })
        .transpose()
}

/// A won `core.lock` and the canonical vault it is keyed on.
struct Service {
    lock: CoreLock,
    vault: PathBuf,
}

enum Claim {
    Serve(Service),
    Exit(i32),
}

/// Print a failure as its text and answer its exit status.
fn report(e: &ShardsError) -> i32 {
    eprintln!("{e}");
    e.code()
}

fn no_core(vault: &FsPath) -> ShardsError {
    ShardsError::CoreUnavailable(format!("no core running for {}", vault.display()))
}

/// The canonical vault (as the config load resolves it) and its state dir. Never a guess: a
/// config that does not load is that error.
fn locate(
    config: Option<&FsPath>,
    vault: Option<&FsPath>,
) -> Result<(PathBuf, PathBuf), ShardsError> {
    let vault = shards::config::load_config(config, vault)?
        .vault()
        .to_path_buf();
    let dir = core_service::state_dir(&vault).ok_or_else(|| {
        ShardsError::CoreUnavailable(
            "no state dir for the core: set $XDG_RUNTIME_DIR or $HOME".to_string(),
        )
    })?;
    Ok((vault, dir))
}

/// Take the vault's `core.lock`, or report the core that holds it and exit 0.
fn claim_service(config: Option<&FsPath>, vault: Option<&FsPath>, port: Option<u16>) -> Claim {
    let (vault, dir) = match locate(config, vault) {
        Ok(v) => v,
        Err(e) => return Claim::Exit(report(&e)),
    };
    if let Err(error) = shards::core_spawn::verify_state_path(&dir, true) {
        eprintln!("shards-daemon: {}: {error}", dir.display());
        return Claim::Exit(1);
    }
    if let Err(error) = core_service::check_legacy_owner(&vault, &dir) {
        eprintln!("shards-daemon: {error}");
        return Claim::Exit(1);
    }
    match CoreLock::try_acquire(&dir) {
        Ok(Some(lock)) => {
            if let Some(socket) = core_service::core_socket_path(&vault) {
                if let Err(error) = core_service::reclaim_socket(&socket) {
                    eprintln!("shards-daemon: {}: {error}", socket.display());
                    return Claim::Exit(1);
                }
            }
            if let Some(token) = core_service::client_token_path(&vault) {
                let _ = std::fs::remove_file(&token);
            }
            lock.clear_state();
            Claim::Serve(Service { lock, vault })
        }
        Ok(None) => Claim::Exit(report_owner(&vault, &dir, port)),
        Err(e) => {
            eprintln!(
                "shards-host: {}: {e}",
                dir.join(core_service::LOCK_FILE).display()
            );
            Claim::Exit(1)
        }
    }
}

/// The lock is held: name its owner from the manifest (it may still be starting) and exit 0.
/// Nothing is removed and this process never turns into a client.
fn report_owner(vault: &FsPath, dir: &FsPath, port: Option<u16>) -> i32 {
    let until = Instant::now() + OWNER_MANIFEST_WAIT;
    loop {
        if let Some(m) = Manifest::read(dir) {
            if let Some(port) = port {
                let bound = m
                    .listener
                    .as_deref()
                    .and_then(|u| u.rsplit_once(':')?.1.parse::<u16>().ok());
                if !bound.is_some_and(|p| port == 0 || p == port) {
                    eprintln!("vault daemon pid {} already serves {} without the requested development listener; finish active work, run `shards daemon stop`, then retry",m.pid,vault.display());
                    return 1;
                }
            }
            println!(
                "core already running for {} (pid {}); run `shards-host --shutdown` to stop it",
                vault.display(),
                m.pid
            );
            return 0;
        }
        if Instant::now() >= until {
            println!(
                "core already running for {} (pid unknown); see {}",
                vault.display(),
                dir.display()
            );
            return 0;
        }
        std::thread::sleep(POLL);
    }
}

/// `--print-endpoint`: the socket path when the manifest has one, else the loopback URL.
fn print_endpoint(config: Option<&FsPath>, vault: Option<&FsPath>) -> i32 {
    let (vault, dir) = match locate(config, vault) {
        Ok(v) => v,
        Err(e) => return report(&e),
    };
    match Manifest::read(&dir).and_then(|m| m.endpoint().map(str::to_string)) {
        Some(endpoint) => {
            println!("{endpoint}");
            0
        }
        None => report(&no_core(&vault)),
    }
}

fn listener_port(listener: &str) -> Option<u16> {
    listener.strip_prefix("http://127.0.0.1:")?.parse().ok()
}

/// `--shutdown`: ask the core to exit and wait for its lock, or clear a dead core's manifest.
fn shutdown_core(config: Option<&FsPath>, vault: Option<&FsPath>) -> i32 {
    let (vault, dir) = match locate(config, vault) {
        Ok(v) => v,
        Err(e) => return report(&e),
    };
    let Some(manifest) = Manifest::read(&dir) else {
        println!("{}", no_core(&vault));
        return 0;
    };
    // The socket needs no token and no client header; the token never crosses it.
    let (endpoint, answer) = match manifest.socket.clone() {
        Some(socket) => {
            let answer = post_shutdown_unix(FsPath::new(&socket));
            (socket, answer)
        }
        None => {
            let listener = manifest.listener.clone().unwrap_or_default();
            let Some(port) = listener_port(&listener) else {
                return report(&ShardsError::CoreUnavailable(format!(
                    "core pid {} for {} names no listener; see {}",
                    manifest.pid,
                    vault.display(),
                    dir.display()
                )));
            };
            let token = std::fs::read_to_string(dir.join(HTTP_TOKEN_FILE)).unwrap_or_default();
            (listener, post_shutdown_tcp(port, token.trim()))
        }
    };
    match answer {
        Ok((200, _)) => wait_released(&dir, &manifest),
        Ok((status, body)) => {
            let message = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_string))
                .unwrap_or(body);
            eprintln!("shards-host: the core refused the shutdown (HTTP {status}): {message}");
            1
        }
        // A dead core's socket refuses; a missing one is gone. Either way only a free lock
        // proves the core is dead.
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) =>
        {
            clear_stale(&vault, &dir, &manifest)
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) =>
        {
            report(&ShardsError::CoreTimeout(format!(
                "core pid {} at {endpoint} did not answer the shutdown; see {}",
                manifest.pid,
                dir.display()
            )))
        }
        Err(e) => report(&ShardsError::CoreUnavailable(format!(
            "cannot reach the core at {endpoint}: {e}"
        ))),
    }
}

/// Nothing listens where the manifest points. Only a free lock proves the core is gone; then
/// the manifest, token and socket are ours to remove (dropping the lock removes them).
fn clear_stale(vault: &FsPath, dir: &FsPath, manifest: &Manifest) -> i32 {
    match CoreLock::try_acquire(dir) {
        Ok(Some(lock)) => {
            // The manifest names the socket the dead core bound: unlink it only now that the
            // lock proves the core is gone, and drop the token that died with it.
            if let Some(socket) = manifest.socket.as_deref() {
                let _ = uds::remove_socket(FsPath::new(socket), None);
            }
            if let Some(token) = core_service::client_token_path(vault) {
                let _ = std::fs::remove_file(token);
            }
            drop(lock);
            println!("removed stale core manifest");
            0
        }
        Ok(None) => report(&ShardsError::CoreUnavailable(format!(
            "core pid {} holds the lock for {} but refused a connection; see {}",
            manifest.pid,
            vault.display(),
            dir.display()
        ))),
        Err(e) => {
            eprintln!("shards-host: {}: {e}", dir.display());
            1
        }
    }
}

fn wait_released(dir: &FsPath, manifest: &Manifest) -> i32 {
    let until = Instant::now() + SHUTDOWN_WAIT;
    loop {
        match CoreLock::try_acquire(dir) {
            Ok(Some(lock)) => {
                drop(lock);
                println!("core stopped (pid {})", manifest.pid);
                return 0;
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("shards-host: {}: {e}", dir.display());
                return 1;
            }
        }
        if Instant::now() >= until {
            return report(&ShardsError::CoreTimeout(format!(
                "core pid {} accepted the shutdown but still holds its lock after {} s; see {}",
                manifest.pid,
                SHUTDOWN_WAIT.as_secs(),
                dir.display()
            )));
        }
        std::thread::sleep(POLL);
    }
}

/// `POST /api/shutdown` over a plain loopback TCP connection, with the client header and token.
fn post_shutdown_tcp(port: u16, token: &str) -> std::io::Result<(u16, String)> {
    // Only ever our own hex token goes into a header line.
    let token = if token.bytes().all(|b| b.is_ascii_hexdigit()) {
        token
    } else {
        ""
    };
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(SHUTDOWN_WAIT))?;
    stream.set_write_timeout(Some(SHUTDOWN_WAIT))?;
    let headers =
        format!("Host: 127.0.0.1:{port}\r\n{CLIENT_HEADER}: 1\r\n{TOKEN_HEADER}: {token}\r\n");
    post_shutdown(stream, &headers)
}

/// `POST /api/shutdown` over the core's Unix socket: no token, no client header.
fn post_shutdown_unix(socket: &FsPath) -> std::io::Result<(u16, String)> {
    let stream = std::os::unix::net::UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(SHUTDOWN_WAIT))?;
    stream.set_write_timeout(Some(SHUTDOWN_WAIT))?;
    post_shutdown(stream, "Host: localhost\r\n")
}

/// Send the shutdown request with `headers` (each line CRLF-terminated); answers status and
/// body.
fn post_shutdown<S: Read + Write>(mut stream: S, headers: &str) -> std::io::Result<(u16, String)> {
    let body = r#"{"mode":"idle"}"#;
    let request = format!(
        "POST /api/shutdown HTTP/1.1\r\n{headers}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw)?;
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| std::io::Error::other(format!("no HTTP status line in {head:?}")))?;
    Ok((status, body.to_string()))
}

/// A bound loopback TCP listener, its guard and the token file that guard checks.
struct Tcp {
    listener: tokio::net::TcpListener,
    url: String,
    guard: Arc<Guard>,
    token: TokenFile,
    dev_token: Option<TokenFile>,
}

/// Bind 127.0.0.1:`port` and write its launch token: `core.http-token` for a service, else
/// `host-<port>.token`.
async fn bind_tcp(
    port: u16,
    service: &Service,
    publish_port_token: bool,
    network_service: bool,
) -> Result<Tcp, String> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr}: {e}"))?;
    // Port 0 asks the OS for one; the URL must name the real port.
    let addr = listener
        .local_addr()
        .map_err(|e| format!("bind {addr}: {e}"))?;

    // The token file is written only after the port is ours, so a second host that failed
    // to bind never replaces the running host's token.
    let token_file = service.lock.dir().join(HTTP_TOKEN_FILE);
    let token = new_token()
        .and_then(|t| write_token(&token_file, &t).map(|()| t))
        .map_err(|e| format!("cannot write the token file {}: {e}", token_file.display()))?;
    // From here every return path removes the token file.
    let token_guard = TokenFile {
        path: token_file.clone(),
        token: token.clone(),
    };
    // Existing browser-dev launchers locate their token by the TCP port. Both copies name
    // this launch and are removed only while they still contain its secret.
    let dev_token = if publish_port_token {
        let path = token_path(addr.port()).ok_or("no path for the development token")?;
        if path == token_file {
            None
        } else {
            write_token(&path, &token)
                .map_err(|e| format!("cannot publish development token: {e}"))?;
            if std::env::var_os(TOKEN_FILE_ENV).is_none_or(|v| v.is_empty()) {
                if let Some(dir) = path.parent() {
                    let _ = sweep_stale_tokens(dir, addr.port());
                }
            }
            Some(TokenFile {
                path,
                token: token.clone(),
            })
        }
    } else {
        None
    };
    // The persistent bearer is read only and remains untouched across service exits.
    let network = network_service
        .then(|| service.lock.dir().join(core_service::NETWORK_TOKEN_FILE))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty());
    Ok(Tcp {
        listener,
        url: format!("http://{addr}"),
        guard: Arc::new(Guard {
            token,
            token_file: token_file.display().to_string(),
            network,
        }),
        token: token_guard,
        dev_token,
    })
}

async fn serve(
    port: Option<u16>,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
    mut service: Service,
    dev: bool,
    idle_override: Option<u64>,
) -> i32 {
    let signal = match shutdown_signal() {
        Ok(signal) => signal,
        Err(error) => {
            eprintln!("shards-daemon: cannot register shutdown signals: {error}");
            return 1;
        }
    };
    let host = match Host::bind(config, vault) {
        Ok(host) => host,
        Err(error) => return report(&error),
    };
    // The opt-in tailnet listener is decided and bound before any socket, token or manifest
    // exists: a refused bind rule or token file fails the start with nothing published, and a
    // failure never falls back to another address.
    let network = {
        let cfg = match host.admitted_config() {
            Ok(cfg) => cfg,
            Err(error) => return report(&error),
        };
        match network::plan(&cfg.core.network, service.lock.dir(), &service.vault) {
            Ok(Some(plan)) => match network::bind(plan, service.lock.dir()).await {
                Ok(bound) => Some(bound),
                Err(why) => return network::refused(&why),
            },
            Ok(None) => None,
            Err(why) => return network::refused(&why),
        }
    };
    let network_info = network
        .as_ref()
        .map(|b| (b.url.clone(), b.token_path.clone(), b.minted));
    let publish_port_token = port.is_some();
    let Some(path) = core_service::core_socket_path(&service.vault) else {
        eprintln!("shards-daemon: no path for the per-vault socket");
        return 2;
    };
    let (socket, port) = if uds::fits(&path) {
        (Some(path), port)
    } else {
        eprintln!(
            "shards-daemon: socket {} exceeds sun_path; serving authenticated loopback",
            path.display()
        );
        (None, Some(port.unwrap_or(0)))
    };
    let unix = match &socket {
        Some(path) => match uds::bind(path) {
            Ok((listener, id)) => {
                // The phase-0 client reads this 0600 token beside the socket before every call.
                // It is written only while the socket serves, and removed with it on release.
                if let Some(token_path) = core_service::client_token_path(&service.vault) {
                    let written = new_token()
                        .and_then(|token| core_service::write_core_token(&token_path, &token));
                    match written {
                        Ok(()) => service.lock.record_token(token_path),
                        Err(e) => {
                            eprintln!(
                                "shards-host: cannot write the core token {}: {e}",
                                token_path.display()
                            );
                            return 1;
                        }
                    }
                }
                service.lock.record_socket(path.clone(), id);
                Some(listener)
            }
            Err(e) => {
                eprintln!("shards-host: bind {}: {e}", path.display());
                return 1;
            }
        },
        _ => None,
    };
    let tcp = match port {
        Some(port) => match bind_tcp(port, &service, publish_port_token, !dev).await {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("shards-host: {e}");
                return 1;
            }
        },
        None => None,
    };

    let path = service.lock.dir().join(BOOTSTRAP_FILE);
    let secret = match new_token().and_then(|token| {
        core_service::write_private_atomic(&path, token.as_bytes()).map(|()| token)
    }) {
        Ok(token) => token,
        Err(e) => {
            eprintln!("cannot initialize desktop admission: {e}");
            return 1;
        }
    };
    let ui = Arc::new(UiSessions::new(secret.clone()));
    let _bootstrap_file = TokenFile {
        path,
        token: secret,
    };
    let native_bootstrap = if socket.is_some() {
        let path = service.lock.dir().join(NATIVE_BOOTSTRAP_FILE);
        match new_token().and_then(|token| {
            core_service::write_private_atomic(&path, token.as_bytes()).map(|()| token)
        }) {
            Ok(token) => Some(TokenFile { path, token }),
            Err(error) => {
                eprintln!("shards-daemon: cannot initialize native agent admission: {error}");
                return 1;
            }
        }
    } else {
        None
    };

    let (tx, _) = broadcast::channel::<VaultChange>(EVENT_BUFFER);
    eprintln!("shards-host config {}", host.config_path().display());
    match host.vault_root() {
        Some(v) => eprintln!("shards-host vault  {}", v.display()),
        None => eprintln!("shards-host vault  (config did not load; calls will report it)"),
    }
    if let Some(t) = &tcp {
        eprintln!("shards-host token  {}", t.token.path.display());
    }

    let socket_text = socket.as_ref().map(|p| p.display().to_string());
    let listener_url = tcp.as_ref().map(|t| t.url.clone());
    let vault = service.vault.display().to_string();
    let manifest = Manifest {
        pid: std::process::id(),
        version: VERSION.to_string(),
        protocol: PROTOCOL,
        socket: socket_text.clone(),
        listener: listener_url.clone(),
        started_at: String::new(),
        vault: vault.clone(),
        in_flight: 0,
    };
    let mut core = Core::new(
        Some(vault),
        Some((service.lock.dir().to_path_buf(), manifest)),
    );
    core.native = native_bootstrap.as_ref().map(|bootstrap| {
        Arc::new(native::Native::new(
            bootstrap.token.clone(),
            service.lock.dir().to_owned(),
        ))
    });
    let config_file = host.config_path();
    core.config_path = std::fs::canonicalize(&config_file).ok();
    let config = match host.admitted_config() {
        Ok(config) => config,
        Err(error) => return report(&error),
    };
    let launch_id = match shards_host::ui_session::secret() {
        Ok(id) => id,
        Err(error) => {
            eprintln!("shards-daemon: cannot identify the launch: {error}");
            return 1;
        }
    };
    core.binding_id = Some(config.binding_id(&config_file));
    core.instance_id = Some(launch_id);
    core.idle_secs.store(
        idle_override.unwrap_or(config.core.idle_timeout_s),
        Ordering::Relaxed,
    );
    let core = Arc::new(core);
    let config_host = host.clone();
    let config_core = core.clone();
    let tx2 = tx.clone();
    let sync = shards_host::sync_loop::start(host.clone(), core.linked.clone());
    let (changes, lost) = (sync.clone(), sync.clone());
    let emit = move |c: shards_host::VaultChange| {
        if idle_override.is_none() && c.paths.is_empty() {
            if let Ok(config) = config_host.admitted_config() {
                config_core
                    .idle_secs
                    .store(config.core.idle_timeout_s, Ordering::Relaxed);
            }
        }
        if !dev && !c.paths.is_empty() {
            let _gate = config_core
                .maintenance_gate
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(_work) = config_core.admit_work(false) {
                if let Ok(config) = config_host.admitted_config() {
                    if shards::cli::watch::watcher_pid(&config).is_none() {
                        for path in &c.paths {
                            shards::cli::watch::reconcile_changed_path(&config, FsPath::new(path));
                        }
                        config_host.observe_created_roots();
                    }
                }
            }
        }
        eprintln!("vault-changed {} path(s) in {:?}", c.paths.len(), c.spaces);
        changes.vault_changed(&c);
        let _ = tx2.send(c);
    };
    let debounce = Duration::from_millis(150);
    let watched = shards_host::watch(&host, debounce, emit, move || lost.unwatched());
    let _watcher = match watched {
        Ok(w) => Some(w),
        Err(e) => {
            sync.unwatched();
            eprintln!("watcher disabled: {e}");
            let _ = core.observer_error.set(e.to_string());
            None
        }
    };

    let scheduler_core = core.clone();
    let scheduler_host = host.clone();
    let _scheduler = shards_host::Scheduler::periodic(move || {
        let _gate = scheduler_core
            .maintenance_gate
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(mut work) = scheduler_core.admit_work(false) else {
            return;
        };
        let Ok(cfg) = scheduler_host.admitted_config() else {
            return;
        };
        if cfg.todoist.is_some() && shards::cli::watch::watcher_pid(&cfg).is_none() {
            if let Ok(outcome) =
                shards::todoist::tick::tick_if_due(&cfg, &scheduler_host.config_path())
            {
                scheduler_host.observe_created_roots();
                work.finish_scheduled_tick(&outcome);
            }
        }
    });
    // Published after the listeners are bound and before they serve: a client that reads the
    // manifest can connect at once.
    if let Err(e) = core.write_manifest() {
        eprintln!("shards-host: cannot write the core manifest: {e}");
        return 1;
    }
    eprintln!("shards-host state  {}", service.lock.dir().display());
    for endpoint in socket_text.iter().chain(listener_url.iter()) {
        println!("shards-host listening on {endpoint}");
    }
    if let Some((url, token_path, minted)) = &network_info {
        println!("shards-host network listening on {url}");
        if *minted {
            eprintln!(
                "shards-host network token  {} (minted 0600)",
                token_path.display()
            );
        }
    }

    // A watch channel, not a Notify: every server sees the stop, whenever it starts waiting.
    let (stop, stopped) = watch::channel(false);
    let until_stopped = |mut rx: watch::Receiver<bool>| async move {
        let _ = rx.wait_for(|s| *s).await;
    };
    let native_watchdog = core
        .native
        .as_ref()
        .map(|native| tokio::spawn(native.clone().watch(host.clone(), stopped.clone())));
    let unix_server = unix.map(|l| {
        axum::serve(
            PeerListener::new(l),
            router(host.clone(), tx.clone(), core.clone(), ui.clone(), true),
        )
        .with_graceful_shutdown(until_stopped(stopped.clone()))
    });
    // The same router behind the network guard; the connection's source address feeds the
    // audit log.
    let network_server = network.map(|bound| {
        let app = router(host.clone(), tx.clone(), core.clone(), ui.clone(), false)
            .layer(middleware::from_fn_with_state(bound.guard, network::guard));
        axum::serve(
            bound.listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(until_stopped(stopped.clone()))
    });
    // The token file lives until the TCP listener is gone.
    let (tcp_server, _token_guard) = match tcp {
        Some(t) => (
            Some(
                axum::serve(t.listener, app(host, tx, core.clone(), t.guard, ui.clone()))
                    .with_graceful_shutdown(until_stopped(stopped.clone())),
            ),
            Some((t.token, t.dev_token)),
        ),
        None => (None, None),
    };
    let servers = async {
        let unix = async {
            match unix_server {
                Some(s) => s.await,
                None => Ok(()),
            }
        };
        let tcp = async {
            match tcp_server {
                Some(s) => s.await,
                None => Ok(()),
            }
        };
        let net = async {
            match network_server {
                Some(s) => s.await,
                None => Ok(()),
            }
        };
        tokio::try_join!(unix, tcp, net).map(|_| ())
    };
    tokio::pin!(servers);
    let mut cause = "";
    let stopped_early = tokio::select! {
        result = &mut servers => Some(result),
        () = signal => { cause = "signal"; None }
        () = core.quit.notified() => { cause = "shutdown request"; None }
        () = core.idle_exit() => { cause = "idle"; None }
    };
    core.lifecycle
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .closing = true;
    ui.close_all();
    if let Some(native) = &core.native {
        native.close();
    }
    stop.send_replace(true);
    if let Some(watchdog) = native_watchdog {
        let _ = watchdog.await;
    }
    let code = match stopped_early {
        Some(Err(error)) => {
            eprintln!("shards-daemon: serve: {error}");
            1
        }
        Some(Ok(())) => 0,
        None => {
            eprintln!("shards-daemon: shutting down ({cause})");
            // SSE leases may stay connected. Limit their grace independently of
            // admitted jobs, which can run long after the last HTTP request finished.
            let _ = tokio::time::timeout(SHUTDOWN_GRACE, &mut servers).await;
            0
        }
    };
    while core.in_flight.load(Ordering::SeqCst) != 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // `service` drops after this returns: the token guard first, then the lock, which removes
    // the manifest and the socket it bound before it releases the flock.
    core.close_manifest();
    code
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const TOKEN: &str = "0123456789abcdef";

    /// The `shape` parser cases: absent, `cli`, `mcp`, an unknown value, an empty value,
    /// agreeing and conflicting duplicates, and another key.
    #[test]
    fn the_shape_query_selects_one_rendering_or_names_its_refusal() {
        let shape = |uri: &str| cli_shape(&uri.parse::<axum::http::Uri>().unwrap());
        let refusal = |uri: &str| match shape(uri) {
            Err(QueryRefusal::Shape(message)) => message,
            other => panic!("{uri}: expected a shape refusal, got {other:?}"),
        };
        assert_eq!(shape("/api/call/shards_task_list"), Ok(false));
        assert_eq!(shape("/api/call/shards_task_list?shape=cli"), Ok(true));
        assert_eq!(shape("/api/call/shards_task_list?shape=mcp"), Ok(false));
        assert_eq!(
            refusal("/api/call/shards_task_list?shape=xml"),
            "unknown shape 'xml': use shape=mcp or shape=cli"
        );
        assert_eq!(
            refusal("/api/call/shards_task_list?shape="),
            "unknown shape '': use shape=mcp or shape=cli"
        );
        assert_eq!(
            refusal("/api/call/shards_task_list?shape=CLI"),
            "unknown shape 'CLI': use shape=mcp or shape=cli"
        );
        assert_eq!(
            refusal("/api/call/shards_task_list?shape=cli&shape=mcp"),
            "conflicting shape parameters: use shape=mcp or shape=cli"
        );
        // Two agreeing pairs are one value; another key keeps the malformed-request path.
        assert_eq!(
            shape("/api/call/shards_task_list?shape=cli&shape=cli"),
            Ok(true)
        );
        assert_eq!(
            shape("/api/call/shards_task_list?shape=mcp&shape=mcp"),
            Ok(false)
        );
        match shape("/api/call/shards_task_list?annotate=0") {
            Err(QueryRefusal::Key(pair)) => assert_eq!(pair, "annotate=0"),
            other => panic!("annotate=0: expected a query refusal, got {other:?}"),
        }
    }

    fn guard() -> Guard {
        Guard {
            token: TOKEN.to_string(),
            token_file: "/run/host-7878.token".to_string(),
            network: None,
        }
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    /// A request that passes every check, plus `extra` (which may override a header).
    fn ok_with(extra: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = headers(&[
            ("host", "127.0.0.1:7878"),
            (CLIENT_HEADER, "1"),
            (TOKEN_HEADER, TOKEN),
        ]);
        for (k, v) in extra {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn args_parse() {
        let a = |v: &[&str]| parse_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            a(&["--port", "9000", "--config=/c.toml"]).unwrap(),
            Cli {
                port: Some(9000),
                config: Some("/c.toml".into()),
                ..Cli::default()
            }
        );
        assert!(a(&["--port", "x"]).is_err());
        assert!(a(&["--port"]).is_err());
        assert_eq!(a(&["127.0.0.1:7981"]).unwrap().port, Some(7981));
        assert_eq!(a(&["localhost:7982"]).unwrap().port, Some(7982));
        assert!(
            a(&["0.0.0.0:7981"]).is_err(),
            "never binds a non-loopback address"
        );
        assert!(a(&["evil.example:80"]).is_err());
        assert!(a(&["--port", "1", "127.0.0.1:2"]).is_err());
        assert!(a(&["-h"]).unwrap().help);

        let service = a(&["--service", "--vault", "/v"]).unwrap();
        assert!(service.service && service.port.is_none());
        assert_eq!(a(&["--service", "--port", "9"]).unwrap().port, Some(9));
        assert!(a(&["--print-endpoint"]).unwrap().print_endpoint);
        assert!(a(&["--shutdown"]).unwrap().shutdown);
        assert!(
            a(&["--service", "--shutdown"]).is_err(),
            "modes are exclusive"
        );
        assert!(a(&["--print-endpoint", "--shutdown"]).is_err());
        assert!(a(&["--shutdown", "--port", "9"]).is_err());
    }

    #[test]
    fn dispatch_requires_the_discovery_protocol_and_a_compatible_major() {
        let version = "x-shards-version";
        assert!(version_refusal(&headers(&[])).is_none());
        assert!(protocol_refusal(&headers(&[])).is_some());
        assert!(
            protocol_refusal(&headers(&[(PROTOCOL_HEADER, "2"), (version, "0.99.0")])).is_none()
        );
        for (protocol, release) in [
            ("1", VERSION),
            ("v2", VERSION),
            ("2", "1.0.0"),
            ("2", "invalid"),
        ] {
            let refusal =
                protocol_refusal(&headers(&[(PROTOCOL_HEADER, protocol), (version, release)]));
            assert_eq!(refusal.map(|r| r.status()), Some(StatusCode::CONFLICT));
        }
    }

    #[test]
    fn health_reports_the_live_counter_and_idle_time() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().to_path_buf();
        let core = Arc::new(Core::new(Some(vault.display().to_string()), None));
        let h = core.health();
        // The phase-0 client contract: status, digest and a positive idle countdown.
        assert_eq!(h["status"], "ok");
        assert_eq!(h["protocol"], PROTOCOL);
        assert_eq!(h["version"], VERSION);
        assert_eq!(
            h["vault"],
            shards::core_client::vault_digest(&vault).unwrap()
        );
        assert_eq!(h["vault_path"], vault.display().to_string());
        assert_eq!(h["idle_exit_in"], IDLE_EXIT_SECS);
        // And the fields the existing TCP consumers see.
        assert_eq!(h["ok"], true);
        assert_eq!(h["in_flight"], 0);
        let call = core.try_enter().unwrap();
        assert_eq!(core.health()["in_flight"], 1);
        drop(call);
        assert_eq!(core.health()["in_flight"], 0);
        assert!(
            core.write_manifest().is_ok(),
            "no manifest outside --service"
        );
    }

    #[test]
    fn idle_time_starts_after_a_scheduled_sync_finishes() {
        use shards::todoist::tick::TickOutcome;
        for (outcome, refreshed) in [
            (TickOutcome::NotDue, false),
            (TickOutcome::Busy, false),
            (TickOutcome::NoToken, false),
            (TickOutcome::Synced(Default::default()), true),
            (TickOutcome::Failed(String::from("offline")), true),
        ] {
            let mut core = Core::new(None, None);
            core.started -= Duration::from_secs(15);
            let core = Arc::new(core);
            let mut work = core.admit_work(false).unwrap();
            work.finish_scheduled_tick(&outcome);
            drop(work);
            assert_eq!(
                core.last_call_ms.load(Ordering::Relaxed) >= 15_000,
                refreshed,
                "{outcome:?}"
            );
        }
    }

    #[tokio::test]
    async fn observer_failure_refuses_event_subscriptions_but_allows_other_leases() {
        let core = Arc::new(Core::new(None, None));
        core.observer_error
            .set("watch limit exhausted".into())
            .unwrap();
        let st = AppState {
            ui: Arc::new(UiSessions::new("test-bootstrap".into())),
            host: Host::new(Some("/nonexistent/config.toml".into()), None),
            tx: broadcast::channel(1).0,
            core,
        };
        let cli = headers(&[
            (PROTOCOL_HEADER, "2"),
            ("x-shards-version", VERSION),
            ("x-shards-surface", "cli"),
        ]);
        let request = serde_json::from_value(json!({
            "quiet": true, "args": {"once":false, "no_index": true, "no_reconcile": false,
            "debounce": 250, "space": null, "no_todoist": true, "json": true}
        }))
        .unwrap();
        let ui_session = st
            .ui
            .issue(&headers(&[(
                shards_host::ui_session::BOOTSTRAP_HEADER,
                "test-bootstrap",
            )]))
            .unwrap()
            .unwrap();
        let ui = headers(&[
            (PROTOCOL_HEADER, "2"),
            ("x-shards-version", VERSION),
            (shards_host::ui_session::SESSION_HEADER, &ui_session),
        ]);
        for response in [
            watch_stream::subscribe(State(st.clone()), cli, Json(request)).await,
            events(State(st.clone()), None, ui).await,
        ] {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["kind"], "observer_unavailable");
            assert!(body["message"]
                .as_str()
                .unwrap()
                .contains("watch limit exhausted"));
        }
        assert_eq!(session_lease(State(st)).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn shutdown_refuses_while_a_call_is_in_flight() {
        let core = Arc::new(Core::new(None, None));
        let (tx, _) = broadcast::channel(1);
        let st = AppState {
            ui: Arc::new(UiSessions::new(new_token().unwrap())),
            host: Host::new(Some("/nonexistent/config.toml".into()), None),
            tx,
            core: core.clone(),
        };
        let body = |r: Response| async move {
            let bytes = axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };

        let call = core.try_enter().unwrap();
        let busy = shutdown(State(st.clone()), HeaderMap::new()).await;
        assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body(busy).await,
            json!({"kind": "core_busy", "code": 1, "message": "core has 1 call(s) in flight; retry when idle"})
        );
        drop(call);

        let ok = shutdown(State(st), HeaderMap::new()).await;
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(body(ok).await, json!({"ok": true}));
        // The permit is stored, so the serve loop sees it even if it was not yet waiting.
        tokio::time::timeout(Duration::from_secs(1), core.quit.notified())
            .await
            .unwrap();
    }

    #[test]
    fn the_manifest_follows_the_in_flight_edges_until_closed() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = Manifest {
            pid: std::process::id(),
            version: VERSION.into(),
            protocol: PROTOCOL,
            socket: None,
            listener: Some("http://127.0.0.1:1".into()),
            started_at: String::new(),
            vault: "/v".into(),
            in_flight: 0,
        };
        let core = Arc::new(Core::new(
            Some("/v".into()),
            Some((dir.path().into(), manifest)),
        ));
        core.write_manifest().unwrap();
        let on_disk = || Manifest::read(dir.path()).unwrap();
        assert_eq!(on_disk().started_at, core.started_at);
        let first = core.try_enter().unwrap();
        first.announce();
        assert_eq!(on_disk().in_flight, 1);
        let second = core.try_enter().unwrap();
        second.announce();
        assert_eq!(on_disk().in_flight, 1, "only the 0->1 edge rewrites");
        drop(second);
        drop(first);
        assert_eq!(on_disk().in_flight, 0);
        core.close_manifest();
        std::fs::remove_file(dir.path().join(core_service::MANIFEST_FILE)).unwrap();
        let late = core.try_enter().unwrap();
        late.announce();
        drop(late);
        assert!(
            Manifest::read(dir.path()).is_none(),
            "a closed core writes nothing"
        );
    }

    #[test]
    fn loopback_hosts() {
        assert!(loopback_host("localhost:5173"));
        assert!(loopback_host("LOCALHOST:5173"));
        assert!(loopback_host("127.0.0.1:7878"));
        assert!(loopback_host("[::1]:7878"));
        assert!(loopback_host("[::1]"));
        assert!(loopback_host("localhost"));
        assert!(!loopback_host("evil.example:7878"));
        assert!(!loopback_host("localhost.evil.example"));
        assert!(!loopback_host("localhost@evil.example"));
        assert!(!loopback_host("localhost:5173@evil.example"));
        assert!(!loopback_host("localhost:"));
        assert!(!loopback_host("localhost:99999"));
        assert!(!loopback_host("localhost:80/path"));
        assert!(!loopback_host("[::1]x"));
        assert!(!loopback_host("[::1"));
        assert!(!loopback_host(""));
    }

    #[test]
    fn origins_are_any_loopback_http_port_only() {
        for good in [
            "http://localhost:5173",
            "http://localhost:5231",
            "http://127.0.0.1:4000",
            "http://[::1]:5173",
            "http://localhost",
        ] {
            assert!(loopback_origin(good), "{good} should be allowed");
        }
        for bad in [
            "null",
            "",
            "tauri://localhost",
            "https://localhost:5173",
            "http://localhost.evil.example:5173",
            "http://localhost@evil.example",
            "http://evil.example",
            "http://localhost:5173/",
        ] {
            assert!(!loopback_origin(bad), "{bad} should be refused");
        }
    }

    #[test]
    fn token_compare() {
        assert!(token_matches(b"abc", b"abc"));
        assert!(!token_matches(b"abd", b"abc"));
        assert!(!token_matches(b"ab", b"abc"));
        assert!(!token_matches(b"", b"abc"));
    }

    #[test]
    fn guard_rules() {
        let g = guard();
        assert!(check(&ok_with(&[]), "/api/call/shards_health", &g).is_ok());
        assert!(check(&ok_with(&[]), "/api/events", &g).is_ok());

        // Vite on any loopback port is a valid origin.
        let dev = ok_with(&[
            ("host", "localhost:5231"),
            ("origin", "http://localhost:5231"),
        ]);
        assert!(check(&dev, "/api/call/x", &g).is_ok());

        // The client header is a /api/call rule.
        let mut no_client = ok_with(&[]);
        no_client.remove(CLIENT_HEADER);
        assert!(check(&no_client, "/api/call/x", &g).is_err());
        assert!(check(&no_client, "/api/events", &g).is_ok());

        // The token guards calls and events, not the health probe.
        // Shutdown is guarded like a call.
        assert!(check(&ok_with(&[]), "/api/shutdown", &g).is_ok());
        assert!(check(&no_client, "/api/shutdown", &g).is_err());
        let foreign = ok_with(&[("origin", "https://evil.example")]);
        assert!(check(&foreign, "/api/shutdown", &g).is_err());

        let mut no_token = ok_with(&[]);
        no_token.remove(TOKEN_HEADER);
        let (status, _) = check(&no_token, "/api/shutdown", &g).unwrap_err();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, err) = check(&no_token, "/api/call/x", &g).unwrap_err();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(
            err.contains(TOKEN_HEADER) && err.contains("host-7878.token"),
            "{err}"
        );
        assert!(check(&no_token, "/api/events", &g).is_err());
        assert!(check(&no_token, "/api/health", &g).is_ok());
        let wrong = ok_with(&[(TOKEN_HEADER, "0123456789abcdeX")]);
        assert!(check(&wrong, "/api/call/x", &g).is_err());
        assert!(check(&wrong, "/api/events", &g).is_err());

        for origin in [
            "https://evil.example",
            "null",
            "tauri://localhost",
            "http://localhost.evil.example:5173",
        ] {
            let h = ok_with(&[("origin", origin)]);
            let (status, _) = check(&h, "/api/call/x", &g).unwrap_err();
            assert_eq!(status, StatusCode::FORBIDDEN, "{origin}");
            assert!(check(&h, "/api/events", &g).is_err(), "{origin}");
        }

        // DNS rebinding, an empty Host and no Host at all (HTTP/1.0).
        let rebound = ok_with(&[("host", "evil.example:7878")]);
        assert!(check(&rebound, "/api/call/x", &g).is_err());
        assert!(check(&rebound, "/api/health", &g).is_err());
        let empty_host = ok_with(&[("host", "")]);
        assert!(check(&empty_host, "/api/call/x", &g).is_err());
        let mut no_host = ok_with(&[]);
        no_host.remove("host");
        assert!(check(&no_host, "/api/call/x", &g).is_err());
        assert!(check(&no_host, "/api/health", &g).is_err());
    }

    #[test]
    fn only_the_network_token_marks_a_network_bearer() {
        let mut g = guard();
        g.network = Some("v1.0123456789abcdef.network".into());
        assert_eq!(check(&ok_with(&[]), "/api/call/x", &g), Ok(false));
        let network = ok_with(&[(TOKEN_HEADER, "v1.0123456789abcdef.network")]);
        assert_eq!(check(&network, "/api/call/x", &g), Ok(true));
        // The network token is a call credential only.
        assert!(check(&network, "/api/jobs/x/y", &g).is_err());
        g.network = None;
        assert!(check(&network, "/api/call/x", &g).is_err());
    }

    #[test]
    fn a_lagging_subscriber_refetches_every_space() {
        let change = change_event(Err(BroadcastStreamRecvError::Lagged(7)));
        assert!(change.paths.is_empty());
        for space in Space::ALL {
            assert!(change.spaces.iter().any(|s| s == space.name()));
        }
        let passthrough = change_event(Ok(VaultChange {
            spaces: vec!["tasks".into()],
            paths: vec!["/v/tasks/open/t-1.md".into()],
        }));
        assert_eq!(passthrough.spaces, ["tasks"]);
    }

    #[test]
    fn token_file_port_reads_only_host_token_names() {
        assert_eq!(token_file_port("host-7931.token"), Some(7931));
        assert_eq!(token_file_port("host-x.token"), None);
        assert_eq!(token_file_port("tasks.watch.lock"), None);
        assert_eq!(token_file_port("host-7931.token.bak"), None);
    }

    #[test]
    fn the_token_guard_removes_only_its_own_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("host-1.token");
        write_token(&path, "mine").unwrap();
        drop(TokenFile {
            path: path.clone(),
            token: "mine".into(),
        });
        assert!(!path.exists(), "the guard removes its token on drop");

        write_token(&path, "newer").unwrap();
        drop(TokenFile {
            path: path.clone(),
            token: "mine".into(),
        });
        assert!(path.exists(), "a newer host's token survives");
    }

    #[test]
    fn the_sweep_removes_dead_ports_and_keeps_live_and_own_ones() {
        let dir = tempfile::tempdir().unwrap();
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_port = live.local_addr().unwrap().port();
        // A port that was free a moment ago: nothing listens there.
        let dead_port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        for p in [live_port, dead_port] {
            write_token(&dir.path().join(format!("host-{p}.token")), "t").unwrap();
        }
        // Our own port is never swept, even when it does not answer yet.
        let own = dir.path().join("host-1.token");
        write_token(&own, "t").unwrap();
        let other = dir.path().join("tasks.watch.lock");
        std::fs::write(&other, "x").unwrap();

        let removed = sweep_stale_tokens(dir.path(), 1);
        assert_eq!(
            removed,
            [dir.path().join(format!("host-{dead_port}.token"))]
        );
        assert!(dir.path().join(format!("host-{live_port}.token")).exists());
        assert!(own.exists());
        assert!(other.exists(), "lock files are never touched");
        drop(live);
    }

    #[test]
    fn token_file_is_private_and_replaces_a_planted_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run/host-1.token");
        write_token(&path, "first").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            // A symlink at the token path is unlinked, never followed.
            let victim = dir.path().join("victim");
            std::fs::write(&victim, "keep").unwrap();
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&victim, &path).unwrap();
            write_token(&path, "second").unwrap();
            assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
            assert!(!std::fs::symlink_metadata(&path).unwrap().is_symlink());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        }
        let token = new_token().unwrap();
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(token, new_token().unwrap());
    }
}
