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
//! A plain `shards-host` — no `--service` — is the standalone TCP host the desktop, Vite dev and
//! harness use: it binds no core socket, takes no core lock and writes no core state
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

use std::convert::Infallible;
use std::io::{Read, Write};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{Stream, StreamExt};
use serde_json::{json, Value};
use shards::core_client::{decode_actor, vault_digest, ACTOR_HEADER, PRINCIPAL_HEADER};
use shards::mcp::remote::Principal;
use shards::spaces::Space;
use shards::ShardsError;
use shards_host::core_service::{self, CoreLock, Manifest, HTTP_TOKEN_FILE, PROTOCOL, VERSION};
use shards_host::uds::{self, PeerListener};
use shards_host::{Caller, Host, VaultChange};
use tokio::sync::{broadcast, watch, Notify};
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tokio_stream::wrappers::BroadcastStream;

const DEFAULT_PORT: u16 = 7878;
const CLIENT_HEADER: &str = "x-shards-client";
const TOKEN_HEADER: &str = "x-shards-token";
/// The wire protocol a client speaks. Absent means protocol 1: today's desktop and Vite clients
/// predate the header.
const PROTOCOL_HEADER: &str = "x-shards-protocol";
/// How long a `--service` that lost the lock waits for the owner's manifest.
const OWNER_MANIFEST_WAIT: Duration = Duration::from_secs(2);
/// How long `--shutdown` waits for the core to release its lock.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);
/// Overrides where the per-launch token is written (default `~/.shards/run/host-<port>.token`).
const TOKEN_FILE_ENV: &str = "SHARDS_HOST_TOKEN_FILE";
/// Overrides `[core].idle_timeout_s` for a `--service` core; `--no-idle` overrides both.
const IDLE_ENV: &str = "SHARDS_CORE_IDLE_TIMEOUT";
/// A `--service` core's idle timeout when nothing names one.
const DEFAULT_IDLE_SECS: u64 = 120;
/// How often the idle condition is evaluated.
const IDLE_TICK: Duration = Duration::from_millis(200);
/// How long a shutdown waits for in-flight calls before it exits anyway.
const DRAIN_BUDGET: Duration = Duration::from_secs(30);
/// After the drain and the end of every event stream, how long the servers get to close the
/// connections that remain (idle keep-alives, a response still being written).
const CLOSE_BUDGET: Duration = Duration::from_secs(5);
/// Change events buffered per SSE subscriber before it lags (and gets a full refresh).
const EVENT_BUFFER: usize = 1024;

const USAGE: &str = "\
shards-host — the Shards UI API on 127.0.0.1 (browser dev mode)

Usage: shards-host [--port <PORT>] [--config <PATH>] [--vault <PATH>]
       shards-host --service [--port <PORT>] [--config <PATH>] [--vault <PATH>]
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
  --no-idle          With --service: never exit for idleness (what `shards watch` passes)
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
A --service core exits on its own after $SHARDS_CORE_IDLE_TIMEOUT seconds (else
[core].idle_timeout_s, else 120) with no call in flight, no /api/events subscriber and no new
call; 0 or --no-idle disables that. <state-dir>/core.token, the persistent network bearer, is
never touched by any exit path, and it also authenticates on the loopback TCP listener.
";

#[derive(Clone)]
struct AppState {
    host: Host,
    tx: broadcast::Sender<VaultChange>,
    core: Arc<Core>,
    surface: Surface,
}

/// Which listener a request arrived on. Only the Unix socket proves a same-uid peer (its
/// accept checks the peer credentials), so only it may carry a remote principal; every TCP
/// listener keeps its own authenticator and never reads [`PRINCIPAL_HEADER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Surface {
    Socket,
    Tcp,
}

/// The `shape` query parameter of `/api/call`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallShape {
    /// The agent MCP reply, unannotated: byte-identical to the linked stdio MCP. The default.
    Mcp,
    /// The bytes the linked CLI prints for `--json`.
    Cli,
    /// The agent reply plus the desktop's `source`/`sync_state` annotation.
    Desktop,
}

/// This process as health and the manifest describe it, plus the live call counter.
struct Core {
    pid: u32,
    vault: Option<String>,
    /// The per-vault digest every reply states and the client compares. `None` when the vault
    /// cannot be canonicalised (a standalone host whose config did not load).
    vault_digest: Option<String>,
    started: Instant,
    started_at: String,
    in_flight: AtomicU64,
    /// Milliseconds after `started` at which the latest `/api/call` began or the latest
    /// `/api/events` subscriber attached. An open but silent connection is not activity.
    last_activity_ms: AtomicU64,
    /// Attached `/api/events` subscribers; any one of them keeps the core up.
    subscribers: AtomicU64,
    /// The idle timeout; `None` never idles (a plain host, `--no-idle`, or a timeout of 0).
    idle: Option<Duration>,
    /// Set once in-flight calls have drained: every `/api/events` stream ends on it.
    closing: watch::Sender<bool>,
    /// `--service` only: the state dir and the manifest kept in it. `None` inside the mutex
    /// once the core is closing, so a late call cannot rewrite a removed manifest.
    manifest: Option<(PathBuf, Mutex<Option<Manifest>>)>,
    /// Notified by `POST /api/shutdown`.
    quit: Notify,
}

impl Core {
    fn new(vault: Option<String>, manifest: Option<(PathBuf, Manifest)>) -> Core {
        let started_at = shards::timefmt::iso_seconds_z(&shards::timefmt::now_utc());
        let digest = vault
            .as_deref()
            .and_then(|path| vault_digest(FsPath::new(path)).ok());
        Core {
            pid: std::process::id(),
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
            last_activity_ms: AtomicU64::new(0),
            subscribers: AtomicU64::new(0),
            idle: None,
            closing: watch::channel(false).0,
            quit: Notify::new(),
        }
    }

    /// Idle out after `idle` with nothing to do; `None` or zero never does.
    fn with_idle(self, idle: Option<Duration>) -> Core {
        Core {
            idle: idle.filter(|d| !d.is_zero()),
            ..self
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn touch(&self) {
        self.last_activity_ms
            .store(self.elapsed_ms(), Ordering::Relaxed);
    }

    fn idle_ms(&self) -> u64 {
        self.elapsed_ms()
            .saturating_sub(self.last_activity_ms.load(Ordering::Relaxed))
    }

    /// Nothing in flight, nobody subscribed, and no activity for the whole timeout.
    fn idle_due(&self) -> bool {
        let Some(idle) = self.idle else {
            return false;
        };
        self.in_flight.load(Ordering::SeqCst) == 0
            && self.subscribers.load(Ordering::SeqCst) == 0
            && u128::from(self.idle_ms()) >= idle.as_millis()
    }

    /// Whole seconds until idle exit, at least 1 while the timer runs; 0 when it is disabled.
    fn idle_exit_in(&self) -> u64 {
        let Some(idle) = self.idle else {
            return 0;
        };
        let idle_ms = u64::try_from(idle.as_millis()).unwrap_or(u64::MAX);
        idle_ms.saturating_sub(self.idle_ms()).div_ceil(1000).max(1)
    }

    fn subscribe(self: &Arc<Self>) -> Subscriber {
        self.touch();
        self.subscribers.fetch_add(1, Ordering::SeqCst);
        Subscriber { core: self.clone() }
    }

    fn enter(self: &Arc<Self>) -> InFlight {
        self.touch();
        let rose = self.in_flight.fetch_add(1, Ordering::SeqCst) == 0;
        InFlight {
            core: self.clone(),
            rose,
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
            "idle_exit_in": self.idle_exit_in(),
            // Retained for the TCP consumers that predate the client contract: desktop's
            // watchdog only reads the status, and the manifest mirrors the same snapshot.
            "ok": true,
            "vault_path": self.vault,
            "started_at": self.started_at,
            "uptime_ms": now,
            "in_flight": self.in_flight.load(Ordering::SeqCst),
            "idle_ms": now.saturating_sub(self.last_activity_ms.load(Ordering::Relaxed)),
        })
    }
}

/// One dispatched call. The manifest is refreshed best-effort on the 0→1 and 1→0 edges.
struct InFlight {
    core: Arc<Core>,
    rose: bool,
}

impl InFlight {
    fn announce(&self) {
        if self.rose {
            let _ = self.core.write_manifest();
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if self.core.in_flight.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _ = self.core.write_manifest();
        }
    }
}

/// One attached `/api/events` stream, counted until the stream is dropped.
struct Subscriber {
    core: Arc<Core>,
}

impl Drop for Subscriber {
    fn drop(&mut self) {
        self.core.subscribers.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the guard checks a request against.
struct Guard {
    token: String,
    token_file: String,
    /// A `--service` core's persistent network bearer (`<state-dir>/core.token`), read once at
    /// start, so a consumer holding it can reach a respawned core. Never written here.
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
        return Err("--no-idle applies only with --service".to_string());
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
/// header, and those two plus `/api/events` need the launch token.
fn check(headers: &HeaderMap, path: &str, guard: &Guard) -> Result<(), Refusal> {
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
    let needs_client = path.starts_with("/api/call") || path == "/api/shutdown";
    if needs_client {
        let ok = headers
            .get(CLIENT_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == "1");
        if !ok {
            return forbidden(format!("missing {CLIENT_HEADER}: 1"));
        }
    }
    if needs_client || path.starts_with("/api/events") {
        let ok = headers.get(TOKEN_HEADER).is_some_and(|v| {
            // Both compares always run, so the answer's timing does not say which one matched.
            let launch = token_matches(v.as_bytes(), guard.token.as_bytes());
            let network = guard
                .network
                .as_ref()
                .is_some_and(|n| token_matches(v.as_bytes(), n.as_bytes()));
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
    Ok(())
}

async fn guard(State(g): State<Arc<Guard>>, req: Request, next: Next) -> Response {
    match check(req.headers(), req.uri().path(), &g) {
        Ok(()) => next.run(req).await,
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

/// 409 `protocol_mismatch` when the client names a protocol other than ours. An absent header
/// is protocol 1.
fn protocol_refusal(headers: &HeaderMap) -> Option<Response> {
    let raw = headers.get(PROTOCOL_HEADER)?;
    let text = raw.to_str().unwrap_or("").trim();
    let parsed = text.parse::<u32>().ok();
    if parsed == Some(PROTOCOL) {
        return None;
    }
    let err = ShardsError::ProtocolMismatch {
        core: PROTOCOL,
        client: parsed.unwrap_or(0),
    };
    let message = match parsed {
        Some(_) => err.to_string(),
        None => format!("core speaks protocol {PROTOCOL}, client {text}"),
    };
    Some(envelope(
        StatusCode::CONFLICT,
        err.kind(),
        err.code(),
        message,
    ))
}

/// 409 `version_mismatch` when the health probe names a protocol other than ours. This is the
/// body the phase-0 client maps onto `CoreClientError::VersionMismatch`; an absent header is
/// protocol 1. `protocol_refusal` stays the `/api/call` envelope (kind `protocol_mismatch`).
fn version_refusal(headers: &HeaderMap) -> Option<Response> {
    let raw = headers.get(PROTOCOL_HEADER)?;
    let text = raw.to_str().unwrap_or("").trim();
    let parsed = text.parse::<u32>().ok();
    if parsed == Some(PROTOCOL) {
        return None;
    }
    let client_protocol = parsed.unwrap_or(0);
    let client_version = headers
        .get(CLIENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or(VERSION)
        .to_string();
    Some(
        (
            StatusCode::CONFLICT,
            Json(json!({
                "kind": "version_mismatch",
                "message": format!(
                    "core {VERSION} (protocol {PROTOCOL}), client {client_version} (protocol {client_protocol})"
                ),
                "next_action": "run shards core stop, then retry",
                "core_version": VERSION,
                "core_protocol": PROTOCOL,
                "client_version": client_version,
                "client_protocol": client_protocol,
            })),
        )
            .into_response(),
    )
}

/// The `shape` query parameter of `/api/call`: `mcp` when absent, and the offending pair for
/// anything but `shape=mcp`, `shape=cli` or `shape=desktop`.
fn call_shape(uri: &axum::http::Uri) -> Result<CallShape, String> {
    let mut shape = CallShape::Mcp;
    for pair in uri
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        shape = match pair.split_once('=') {
            Some(("shape", "cli")) => CallShape::Cli,
            Some(("shape", "mcp")) => CallShape::Mcp,
            Some(("shape", "desktop")) => CallShape::Desktop,
            _ => return Err(pair.to_string()),
        };
    }
    Ok(shape)
}

/// `x-shards-actor`, decoded: `Ok(None)` when absent, `Err` when it is not a percent-encoded
/// UTF-8 identity.
fn actor_header(headers: &HeaderMap) -> Result<Option<String>, Box<Response>> {
    match headers.get(ACTOR_HEADER) {
        None => Ok(None),
        Some(raw) => raw
            .to_str()
            .ok()
            .and_then(decode_actor)
            .map(Some)
            .ok_or_else(|| {
                Box::new(envelope(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    2,
                    format!("{ACTOR_HEADER} is not a percent-encoded UTF-8 identity"),
                ))
            }),
    }
}

/// Who a `shape=mcp` call acts as. A principal is honoured on the Unix socket only, must
/// agree with the actor header and must name an actor this vault declares; every failure is
/// a refusal before dispatch, never a fallback to an unrestricted call.
fn mcp_caller(
    host: &Host,
    surface: Surface,
    shape: CallShape,
    headers: &HeaderMap,
    actor: Option<String>,
) -> Result<Caller, Box<Response>> {
    let Some(raw) = headers.get(PRINCIPAL_HEADER) else {
        return Ok(match actor {
            None => Caller::Core,
            Some(actor) => Caller::Actor(Some(actor).filter(|a| !a.is_empty())),
        });
    };
    let forbidden =
        |message: String| Box::new(envelope(StatusCode::FORBIDDEN, "forbidden", 2, message));
    if surface != Surface::Socket {
        return Err(forbidden(format!(
            "{PRINCIPAL_HEADER} is honoured on the local socket only"
        )));
    }
    if shape != CallShape::Mcp {
        return Err(Box::new(envelope(
            StatusCode::BAD_REQUEST,
            "bad_request",
            2,
            format!("{PRINCIPAL_HEADER} applies to shape=mcp only"),
        )));
    }
    let principal = raw
        .to_str()
        .ok()
        .and_then(decode_actor)
        .and_then(|text| Principal::from_wire(&text).ok())
        .ok_or_else(|| forbidden(format!("{PRINCIPAL_HEADER} is not a valid principal")))?;
    if actor.as_deref() != Some(principal.actor()) {
        return Err(Box::new(envelope(
            StatusCode::FORBIDDEN,
            "identity_mismatch",
            2,
            format!("{ACTOR_HEADER} must name the principal's actor"),
        )));
    }
    if !host.declares(principal.actor()) {
        return Err(forbidden(format!(
            "actor '{}' is not declared by this vault",
            principal.actor()
        )));
    }
    Ok(Caller::Principal(principal))
}

async fn call(
    State(st): State<AppState>,
    Path(tool): Path<String>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Response {
    // Before spawn_blocking: a refused call never reaches the dispatcher.
    if let Some(refusal) = protocol_refusal(&headers) {
        return refusal;
    }
    let shape = match call_shape(&uri) {
        Ok(shape) => shape,
        Err(pair) => {
            return envelope(
                StatusCode::BAD_REQUEST,
                "bad_request",
                2,
                format!(
                    "unknown /api/call query '{pair}'; only shape=mcp, shape=cli and \
                     shape=desktop are defined"
                ),
            )
        }
    };
    let actor = match actor_header(&headers) {
        Ok(actor) => actor,
        Err(refusal) => return *refusal,
    };
    let caller = match mcp_caller(&st.host, st.surface, shape, &headers, actor.clone()) {
        Ok(caller) => caller,
        Err(refusal) => return *refusal,
    };
    let args = body
        .map(|Json(v)| v)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let host = st.host.clone();
    if shape == CallShape::Cli {
        let in_flight = st.core.enter();
        let work = move || {
            in_flight.announce();
            let result = host.call_cli(&tool, &args, actor.as_deref());
            drop(in_flight);
            result
        };
        return match tokio::task::spawn_blocking(work).await {
            Ok(Ok(v)) => (StatusCode::OK, Json(v)).into_response(),
            // The same 422 `domain` body the MCP shape sends, plus the exit status.
            Ok(Err(failure)) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"kind": "domain", "message": failure.envelope, "code": failure.code})),
            )
                .into_response(),
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"kind": "unknown", "message": e.to_string()})),
            )
                .into_response(),
        };
    }
    let in_flight = st.core.enter();
    // The counter is released when the blocking call returns, even if this request was
    // dropped: the call is still running until then.
    let work = move || {
        in_flight.announce();
        // Only the desktop shape is annotated; `shape=mcp` is the linked agent reply.
        let result = match shape {
            CallShape::Desktop => host.call(&tool, &args),
            _ => host.call_agent(&tool, &args, &caller),
        };
        drop(in_flight);
        result
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(v)) => (StatusCode::OK, Json(v)).into_response(),
        Ok(Err(e)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::to_value(e).unwrap_or(Value::Null)),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"kind": "unknown", "message": e.to_string()})),
        )
            .into_response(),
    }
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
async fn shutdown(State(st): State<AppState>) -> Response {
    let n = st.core.in_flight.load(Ordering::SeqCst);
    if n > 0 {
        return envelope(
            StatusCode::SERVICE_UNAVAILABLE,
            "core_busy",
            1,
            format!("core has {n} call(s) in flight; retry when idle"),
        );
    }
    st.core.quit.notify_one();
    (StatusCode::OK, Json(json!({"ok": true}))).into_response()
}

async fn events(State(st): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // An attached subscriber is activity and keeps the core up; the count is held by the
    // stream itself, so it is released exactly when this response is dropped.
    let subscriber = st.core.subscribe();
    let mut closing = st.core.closing.subscribe();
    let stream = BroadcastStream::new(st.tx.subscribe())
        .map(move |item| {
            let _attached = &subscriber;
            Ok(Event::default()
                .event("vault-changed")
                .data(serde_json::to_string(&change_event(item)).unwrap_or_default()))
        })
        // End the stream once the core is closing: no subscriber may hold the process open.
        .take_until(async move {
            let _ = closing.wait_for(|closing| *closing).await;
        });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// The routes every listener serves, with no middleware. The Unix socket serves this as is,
/// tagged [`Surface::Socket`]; every TCP listener goes through [`app`].
fn router(
    host: Host,
    tx: broadcast::Sender<VaultChange>,
    core: Arc<Core>,
    surface: Surface,
) -> Router {
    Router::new()
        .route("/api/call/{tool}", post(call))
        .route("/api/events", get(events))
        .route("/api/health", get(health))
        .route("/api/shutdown", post(shutdown))
        .with_state(AppState {
            host,
            tx,
            core,
            surface,
        })
}

/// [`router`] behind the loopback guard: what loopback TCP serves.
fn app(
    host: Host,
    tx: broadcast::Sender<VaultChange>,
    core: Arc<Core>,
    guard_state: Arc<Guard>,
) -> Router {
    router(host, tx, core, Surface::Tcp).layer(middleware::from_fn_with_state(guard_state, guard))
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

/// 32 bytes from the OS CSPRNG, hex-encoded.
fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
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

/// Resolves on Ctrl-C (SIGINT) or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse_args(&raw) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("shards-host: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if cli.help {
        print!("{USAGE}");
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
    // The lock comes before the runtime, the scheduler and the watcher: a loser starts nothing.
    let service = if cli.service {
        match claim_service(config.as_deref(), vault.as_deref()) {
            Claim::Serve(s) => Some(s),
            Claim::Exit(code) => std::process::exit(code),
        }
    } else {
        None
    };
    let port = match &service {
        // A service serves TCP only when asked to; it is found through its manifest.
        Some(_) => cli.port,
        None => Some(
            cli.port
                .or_else(|| {
                    std::env::var("SHARDS_HOST_PORT")
                        .ok()
                        .and_then(|p| p.parse().ok())
                })
                .unwrap_or(DEFAULT_PORT),
        ),
    };

    let idle = match idle_timeout(
        cli.service,
        cli.no_idle,
        config.as_deref(),
        vault.as_deref(),
    ) {
        Ok(idle) => idle,
        Err(code) => std::process::exit(code),
    };

    // Before any thread exists: it sets $SHARDS_AGENT for the whole process.
    let me = shards_host::adopt_configured_identity(config.as_deref());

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
    let code = runtime.block_on(serve(port, config, vault, me, service, idle));
    std::process::exit(code);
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

/// The idle timeout a `--service` core runs with: `--no-idle` (never), then
/// `$SHARDS_CORE_IDLE_TIMEOUT`, then `[core].idle_timeout_s`, else the default. A plain host
/// never idles.
fn idle_timeout(
    service: bool,
    no_idle: bool,
    config: Option<&FsPath>,
    vault: Option<&FsPath>,
) -> Result<Option<Duration>, i32> {
    if !service || no_idle {
        return Ok(None);
    }
    if let Some(raw) = std::env::var(IDLE_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        return match raw.trim().parse::<u64>() {
            Ok(secs) => Ok(Some(Duration::from_secs(secs))),
            Err(_) => {
                eprintln!(
                    "shards-host: {IDLE_ENV} must be a non-negative integer of seconds (got {raw:?})"
                );
                Err(2)
            }
        };
    }
    match shards::config::load_config(config, vault) {
        Ok(cfg) => Ok(Some(Duration::from_secs(
            cfg.core.idle_timeout_s.unwrap_or(DEFAULT_IDLE_SECS),
        ))),
        Err(e) => Err(report(&e)),
    }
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
fn claim_service(config: Option<&FsPath>, vault: Option<&FsPath>) -> Claim {
    let (vault, dir) = match locate(config, vault) {
        Ok(v) => v,
        Err(e) => return Claim::Exit(report(&e)),
    };
    if let Err(e) = core_service::ensure_private_dir(&dir) {
        eprintln!("shards-host: state dir {}: {e}", dir.display());
        return Claim::Exit(1);
    }
    // The socket and token live in the client's run dir; create it private before binding, or
    // the bind would fail ENOENT on a fresh home.
    if let Some(run) = core_service::client_run_dir() {
        if let Err(e) = core_service::ensure_private_dir(&run) {
            eprintln!("shards-host: run dir {}: {e}", run.display());
            return Claim::Exit(1);
        }
    }
    match CoreLock::try_acquire(&dir) {
        Ok(Some(lock)) => {
            // Whatever is here belongs to a core that died holding this lock. Its socket and
            // token live at the client contract path, not in the state dir, so reclaim them
            // here — a stale socket is unlinked only while we hold the lock.
            if let Some(socket) = core_service::core_socket_path(&vault) {
                let _ = uds::remove_socket(&socket, None);
            }
            if let Some(token) = core_service::client_token_path(&vault) {
                let _ = std::fs::remove_file(&token);
            }
            lock.clear_state();
            Claim::Serve(Service { lock, vault })
        }
        Ok(None) => Claim::Exit(report_owner(&vault, &dir)),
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
fn report_owner(vault: &FsPath, dir: &FsPath) -> i32 {
    let until = Instant::now() + OWNER_MANIFEST_WAIT;
    loop {
        if let Some(m) = Manifest::read(dir) {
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
}

/// Bind 127.0.0.1:`port` and write its launch token: `core.http-token` for a service, else
/// `host-<port>.token`.
async fn bind_tcp(port: u16, service: Option<&Service>) -> Result<Tcp, String> {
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
    let token_file = match service {
        Some(s) => Some(s.lock.dir().join(HTTP_TOKEN_FILE)),
        None => token_path(port),
    }
    .ok_or_else(|| format!("no home directory for the token file; set {TOKEN_FILE_ENV}"))?;
    let token = new_token()
        .and_then(|t| write_token(&token_file, &t).map(|()| t))
        .map_err(|e| format!("cannot write the token file {}: {e}", token_file.display()))?;
    // From here every return path removes the token file.
    let token_guard = TokenFile {
        path: token_file.clone(),
        token: token.clone(),
    };
    // Only the default run folder is swept; an explicit $SHARDS_HOST_TOKEN_FILE is the
    // caller's to manage, and a service's state dir is its lock's.
    if service.is_none() && std::env::var_os(TOKEN_FILE_ENV).is_none_or(|p| p.is_empty()) {
        if let Some(dir) = token_file.parent() {
            for stale in sweep_stale_tokens(dir, port) {
                eprintln!("shards-host: removed stale token {}", stale.display());
            }
        }
    }
    // The persistent network bearer authenticates on this loopback listener too, so a consumer
    // holding `<state-dir>/core.token` still reaches the core after a respawn. It is only ever
    // read here: no exit path creates, rewrites or removes it.
    let network = service
        .map(|s| s.lock.dir().join(core_service::NETWORK_TOKEN_FILE))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|token| token.trim().to_string())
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
    })
}

async fn serve(
    port: Option<u16>,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
    me: Option<String>,
    mut service: Option<Service>,
    idle: Option<Duration>,
) -> i32 {
    let host = Host::new(config.clone(), vault.clone());
    // The same tick the desktop runs: keeping this process up is enough to keep Todoist fresh.
    let _scheduler = shards_host::Scheduler::start(&host);

    // A service serves its socket, plus TCP when asked for; a socket path that cannot be
    // bound for length falls back to an ephemeral loopback port and its token.
    let (socket, port) = match &service {
        Some(s) => {
            let Some(path) = core_service::core_socket_path(&s.vault) else {
                eprintln!(
                    "shards-host: no home directory for the per-vault socket; set $HOME or ${}",
                    uds::SOCKET_ENV
                );
                return 2;
            };
            if uds::fits(&path) {
                (Some(path), port)
            } else {
                eprintln!(
                    "shards-host: socket path {} does not fit sun_path ({} bytes); serving loopback TCP instead",
                    path.display(),
                    uds::SUN_PATH_LEN
                );
                (None, Some(port.unwrap_or(0)))
            }
        }
        None => (None, port),
    };
    let unix = match (&socket, service.as_mut()) {
        (Some(path), Some(s)) => match uds::bind(path) {
            Ok((listener, id)) => {
                // The phase-0 client reads this 0600 token beside the socket before every call.
                // It is written only while the socket serves, and removed with it on release.
                if let Some(token_path) = core_service::client_token_path(&s.vault) {
                    let written = new_token()
                        .and_then(|token| core_service::write_core_token(&token_path, &token));
                    match written {
                        Ok(()) => s.lock.record_token(token_path),
                        Err(e) => {
                            eprintln!(
                                "shards-host: cannot write the core token {}: {e}",
                                token_path.display()
                            );
                            return 1;
                        }
                    }
                }
                s.lock.record_socket(path.clone(), id);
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
        Some(port) => match bind_tcp(port, service.as_ref()).await {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("shards-host: {e}");
                return 1;
            }
        },
        None => None,
    };

    let (tx, _) = broadcast::channel::<VaultChange>(EVENT_BUFFER);
    let tx2 = tx.clone();
    // The resident core is the vault's one watcher: a changed path is healed with the same
    // reconcile `shards watch --once` sweeps with, then reported. A plain host keeps its passive
    // watcher (`crates/shards-host/src/lib.rs`): the desktop and Vite dev are not the core, and
    // moving files under a connected app on someone else's write is not their contract.
    let heals = service.is_some();
    let reconcile: std::sync::OnceLock<Option<shards::config::Config>> = std::sync::OnceLock::new();
    let _watcher = match shards_host::watch(&host, Duration::from_millis(150), move |c| {
        if heals {
            let cfg = reconcile.get_or_init(|| {
                shards::config::load_config(config.as_deref(), vault.as_deref()).ok()
            });
            if let Some(cfg) = cfg {
                for path in &c.paths {
                    let _ = shards::cli::watch::reconcile_path(cfg, FsPath::new(path));
                }
            }
        }
        eprintln!("vault-changed {} path(s) in {:?}", c.paths.len(), c.spaces);
        let _ = tx2.send(c);
    }) {
        Ok(w) => Some(w),
        Err(e) => {
            eprintln!("watcher disabled: {e}");
            None
        }
    };

    eprintln!("shards-host config {}", host.config_path().display());
    match host.vault_root() {
        Some(v) => eprintln!("shards-host vault  {}", v.display()),
        None => eprintln!("shards-host vault  (config did not load; calls will report it)"),
    }
    match &me {
        Some(me) => eprintln!("shards-host acting as {me} ([core].me)"),
        None => eprintln!("shards-host acting as the agent identity ([core].me is not set)"),
    }
    if let Some(t) = &tcp {
        eprintln!("shards-host token  {}", t.token.path.display());
    }

    let socket_text = socket.as_ref().map(|p| p.display().to_string());
    let listener_url = tcp.as_ref().map(|t| t.url.clone());
    let core = match &service {
        Some(s) => {
            let vault = s.vault.display().to_string();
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
            Core::new(Some(vault), Some((s.lock.dir().to_path_buf(), manifest))).with_idle(idle)
        }
        None => Core::new(host.vault_root().map(|v| v.display().to_string()), None).with_idle(idle),
    };
    let core = Arc::new(core);
    // Published after the listeners are bound and before they serve: a client that reads the
    // manifest can connect at once.
    if let Err(e) = core.write_manifest() {
        eprintln!("shards-host: cannot write the core manifest: {e}");
        return 1;
    }
    if let Some(s) = &service {
        eprintln!("shards-host state  {}", s.lock.dir().display());
    }
    for endpoint in socket_text.iter().chain(listener_url.iter()) {
        println!("shards-host listening on {endpoint}");
    }

    // A watch channel, not a Notify: every server sees the stop, whenever it starts waiting.
    let (stop, stopped) = watch::channel(false);
    let until_stopped = |mut rx: watch::Receiver<bool>| async move {
        let _ = rx.wait_for(|s| *s).await;
    };
    let unix_server = unix.map(|l| {
        axum::serve(
            PeerListener::new(l),
            router(host.clone(), tx.clone(), core.clone(), Surface::Socket),
        )
        .with_graceful_shutdown(until_stopped(stopped.clone()))
    });
    // The token file lives until the TCP listener is gone.
    let (tcp_server, _token_guard) = match tcp {
        Some(t) => (
            Some(
                axum::serve(t.listener, app(host, tx, core.clone(), t.guard))
                    .with_graceful_shutdown(until_stopped(stopped.clone())),
            ),
            Some(t.token),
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
        tokio::try_join!(unix, tcp).map(|_| ())
    };
    // The idle exit: a --service core with nothing to do stops itself. `with_idle(None)` (or a
    // timeout of 0) never starts this task.
    if core.idle.is_some() {
        let core = core.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(IDLE_TICK);
            loop {
                tick.tick().await;
                if core.idle_due() {
                    eprintln!(
                        "shards-host: idle for {} ms with no call in flight and no subscriber; exiting",
                        core.idle_ms()
                    );
                    core.quit.notify_one();
                    return;
                }
            }
        });
    }

    tokio::pin!(servers);
    let quit = core.clone();
    let signaled = async {
        tokio::select! {
            () = shutdown_signal() => {}
            () = quit.quit.notified() => {}
        }
    };
    // The one shutdown path — idle exit, SIGINT/SIGTERM and POST /api/shutdown alike.
    let code = tokio::select! {
        res = &mut servers => match res {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("shards-host: serve: {e}");
                1
            }
        },
        () = signaled => {
            eprintln!("shards-host: shutting down");
            // a. Stop accepting: both servers take the graceful-shutdown signal; requests in
            //    flight finish.
            stop.send_replace(true);
            // b. Drain the calls in flight, bounded — a stuck call must never hang the exit.
            let drained = async {
                let mut tick = tokio::time::interval(IDLE_TICK);
                loop {
                    tick.tick().await;
                    if core.in_flight.load(Ordering::SeqCst) == 0 {
                        return;
                    }
                }
            };
            if tokio::time::timeout(DRAIN_BUDGET, drained).await.is_err() {
                eprintln!(
                    "shards-host: {} call(s) still in flight after {} s; exiting anyway",
                    core.in_flight.load(Ordering::SeqCst),
                    DRAIN_BUDGET.as_secs()
                );
            }
            // c. End every /api/events stream, so no subscriber holds the process open.
            core.closing.send_replace(true);
            // The servers then close the connections that remain; bound that wait too.
            match tokio::time::timeout(CLOSE_BUDGET, &mut servers).await {
                Ok(Ok(())) => 0,
                Ok(Err(e)) => {
                    eprintln!("shards-host: serve: {e}");
                    1
                }
                Err(_) => {
                    eprintln!(
                        "shards-host: connections outlived a {CLOSE_BUDGET:?} close; exiting"
                    );
                    0
                }
            }
        }
    };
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

    #[test]
    fn the_shape_query_selects_mcp_cli_or_desktop() {
        let shape = |uri: &str| call_shape(&uri.parse::<axum::http::Uri>().unwrap());
        assert_eq!(shape("/api/call/shards_task_list"), Ok(CallShape::Mcp));
        assert_eq!(
            shape("/api/call/shards_task_list?shape=cli"),
            Ok(CallShape::Cli)
        );
        assert_eq!(
            shape("/api/call/shards_task_list?shape=mcp"),
            Ok(CallShape::Mcp)
        );
        assert_eq!(
            shape("/api/call/shards_task_list?shape=desktop"),
            Ok(CallShape::Desktop)
        );
        assert_eq!(
            shape("/api/call/shards_task_list?shape=html"),
            Err("shape=html".to_string())
        );
        assert_eq!(
            shape("/api/call/shards_task_list?annotate=0"),
            Err("annotate=0".to_string())
        );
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
        assert!(a(&["--service", "--no-idle"]).unwrap().no_idle);
        assert!(a(&["--no-idle"]).is_err(), "--no-idle needs --service");
        assert!(a(&["--shutdown", "--no-idle"]).is_err());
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
    fn the_protocol_header_defaults_to_1_and_refuses_anything_else() {
        assert!(
            protocol_refusal(&headers(&[])).is_none(),
            "absent is protocol 1"
        );
        assert!(protocol_refusal(&headers(&[(PROTOCOL_HEADER, "1")])).is_none());
        assert!(protocol_refusal(&headers(&[(PROTOCOL_HEADER, " 1 ")])).is_none());
        for other in ["2", "0", "v1", ""] {
            let refusal = protocol_refusal(&headers(&[(PROTOCOL_HEADER, other)]));
            let status = refusal.map(|r| r.status());
            assert_eq!(status, Some(StatusCode::CONFLICT), "{other:?}");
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
        // No idle timer: 0 means disabled, and the client must not read it as wedged.
        assert_eq!(h["idle_exit_in"], 0);
        // And the fields the existing TCP consumers see.
        assert_eq!(h["ok"], true);
        assert_eq!(h["in_flight"], 0);
        let call = core.enter();
        assert_eq!(core.health()["in_flight"], 1);
        drop(call);
        assert_eq!(core.health()["in_flight"], 0);
        assert!(
            core.write_manifest().is_ok(),
            "no manifest outside --service"
        );
    }

    #[test]
    fn the_idle_countdown_is_derived_from_the_timeout_and_activity() {
        let core = Core::new(None, None).with_idle(Some(Duration::from_secs(100)));
        let left = core.health()["idle_exit_in"].as_u64().unwrap();
        assert!((99..=100).contains(&left), "{left}");
        assert!(!core.idle_due(), "a fresh core is not due");
        // A zero timeout is disabled, and an idle-due core is one full timeout past its last
        // activity with nothing in flight and no subscriber.
        let never = Core::new(None, None).with_idle(Some(Duration::ZERO));
        assert_eq!(never.health()["idle_exit_in"], 0);
        assert!(!never.idle_due());
        let core = Arc::new(Core::new(None, None).with_idle(Some(Duration::from_millis(1))));
        let call = core.enter();
        assert!(!core.idle_due(), "a call in flight holds the core");
        drop(call);
        std::thread::sleep(Duration::from_millis(10));
        assert!(core.idle_due(), "past the timeout with nothing held");
        let _subscriber = core.subscribe();
        assert!(!core.idle_due(), "a subscriber holds the core");
    }

    /// A vault whose config declares `bot`, served on `surface`.
    fn principal_state(dir: &FsPath, surface: Surface) -> AppState {
        let vault = dir.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(
            &config,
            format!(
                "[core]\nvault_path = {:?}\n[tasks]\ncollections = [\"bot\"]\n",
                vault.to_str().unwrap()
            ),
        )
        .unwrap();
        let (tx, _) = broadcast::channel(1);
        AppState {
            host: Host::new(Some(config), None),
            tx,
            core: Arc::new(Core::new(None, None)),
            surface,
        }
    }

    fn wire_principal(actor: &str, scopes: &[&str]) -> String {
        let members = [shards::mcp::remote::RemoteMember {
            id: actor.into(),
            kind: "agent".into(),
            sponsor: None,
        }];
        let scopes: Vec<String> = scopes.iter().map(|s| s.to_string()).collect();
        Principal::new(actor, &scopes, &members).unwrap().to_wire()
    }

    async fn principal_call(
        st: &AppState,
        tool: &str,
        actor: &str,
        principal: &str,
    ) -> (StatusCode, Value) {
        let headers = headers(&[
            (ACTOR_HEADER, &shards::core_client::encode_actor(actor)),
            (
                PRINCIPAL_HEADER,
                &shards::core_client::encode_actor(principal),
            ),
        ]);
        let response = call(
            State(st.clone()),
            Path(tool.to_string()),
            format!("/api/call/{tool}").parse().unwrap(),
            headers,
            Some(Json(json!({"title": "x"}))),
        )
        .await;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn a_principal_is_refused_on_every_tcp_listener() {
        let dir = tempfile::tempdir().unwrap();
        let st = principal_state(dir.path(), Surface::Tcp);
        let principal = wire_principal("bot", &["tasks:write"]);
        let (status, body) = principal_call(&st, "shards_task_list", "bot", &principal).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["kind"], "forbidden");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("local socket only"),
            "{body}"
        );
        assert!(
            std::fs::read_dir(dir.path().join("vault"))
                .unwrap()
                .next()
                .is_none(),
            "nothing was dispatched"
        );
    }

    #[tokio::test]
    async fn a_socket_principal_is_restrict_only_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let st = principal_state(dir.path(), Surface::Socket);

        // An actor this vault does not declare is refused, never run anonymously.
        let ghost = wire_principal("ghost", &["tasks:write"]);
        let (status, body) = principal_call(&st, "shards_task_new", "ghost", &ghost).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body["message"].as_str().unwrap().contains("not declared"));

        // The actor header must name the principal's actor.
        let bot = wire_principal("bot", &["tasks:write"]);
        let (status, body) = principal_call(&st, "shards_task_new", "lennard", &bot).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["kind"], "identity_mismatch");

        // A malformed principal is a refusal, not an unrestricted call.
        let (status, _) = principal_call(&st, "shards_task_new", "bot", "{}").await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // Read scope narrows: the write is denied by the principal, the read is served.
        let reader = wire_principal("bot", &["tasks:read"]);
        let (status, body) = principal_call(&st, "shards_task_new", "bot", &reader).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("remote access denied"),
            "{body}"
        );
        let (status, body) = principal_call(&st, "shards_task_list", "bot", &reader).await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let writer = wire_principal("bot", &["tasks:write"]);
        let (status, body) = principal_call(&st, "shards_task_new", "bot", &writer).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["value"]["id"].is_string(), "{body}");
    }

    #[tokio::test]
    async fn shutdown_refuses_while_a_call_is_in_flight() {
        let core = Arc::new(Core::new(None, None));
        let (tx, _) = broadcast::channel(1);
        let st = AppState {
            host: Host::new(Some("/nonexistent/config.toml".into()), None),
            tx,
            core: core.clone(),
            surface: Surface::Socket,
        };
        let body = |r: Response| async move {
            let bytes = axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };

        let call = core.enter();
        let busy = shutdown(State(st.clone())).await;
        assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body(busy).await,
            json!({"kind": "core_busy", "code": 1, "message": "core has 1 call(s) in flight; retry when idle"})
        );
        drop(call);

        let ok = shutdown(State(st)).await;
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
        let first = core.enter();
        first.announce();
        assert_eq!(on_disk().in_flight, 1);
        let second = core.enter();
        second.announce();
        assert_eq!(on_disk().in_flight, 1, "only the 0->1 edge rewrites");
        drop(second);
        drop(first);
        assert_eq!(on_disk().in_flight, 0);
        core.close_manifest();
        std::fs::remove_file(dir.path().join(core_service::MANIFEST_FILE)).unwrap();
        let late = core.enter();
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
