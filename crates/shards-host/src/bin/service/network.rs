//! The opt-in tailnet listener (`tech-resident-core-network-threat-model.md`,
//! `tech-resident-core-transport.md` § Network). It serves the shared router behind its own
//! guard, which refuses in this order, each with an error envelope:
//! 1. a route other than `POST /api/call/{tool}`, `GET /api/health` and `GET /api/capabilities`,
//!    and any `host_*` tool: 404 `not_found`, before anything else is read;
//! 2. a `Host` that names no address of this listener: 403 `forbidden`;
//! 3. any `Origin` at all: 403 `forbidden`;
//! 4. after the failure backoff, a missing or unknown bearer: 401 `unauthorized`; a token over
//!    its budget: 429 `rate_limited`;
//! 5. a missing or foreign `x-shards-vault`: 403 `vault_mismatch`;
//! 6. a mutating tool without the write scope: 403 `scope_denied`.
//!
//! The admitted request carries a [`NetCtx`]; the handlers then apply the actor rule and act as
//! `[core.network].actor`. Every request leaves one line in `core-audit.log`.

use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::json;
use shards::config::NetworkConfig;
use shards_host::core_service;
use shards_host::network::{self as rules, Backoff, Bucket, NetworkToken};

use super::{envelope, TOKEN_HEADER};

/// The append-only record of every network request, in the state dir.
const AUDIT_FILE: &str = "core-audit.log";
/// Headers only a local caller may send; the guard drops them from an admitted request.
const LOCAL_HEADERS: [&str; 5] = [
    shards::core_client::ACTOR_HEADER,
    shards_host::ui_session::SESSION_HEADER,
    "x-shards-surface",
    "x-shards-jobs",
    "x-shards-vault",
];

/// What an admitted network request carries to the shared handlers.
#[derive(Clone, Debug)]
pub(super) struct NetCtx {
    pub(super) actor: String,
    pub(super) write: bool,
}

/// A configuration that passed the start-up rules: what to bind and the token it requires.
pub(super) struct Plan {
    ip: IpAddr,
    port: u16,
    token: NetworkToken,
    key: String,
    actor: String,
    write: bool,
    token_path: PathBuf,
    minted: bool,
}

/// Apply the start-up rules in order: an actor, an allowed address, then the token file
/// (loading or minting it). `Ok(None)` when the listener is off. Nothing is bound here.
pub(super) fn plan(
    cfg: &NetworkConfig,
    state_dir: &FsPath,
    vault: &FsPath,
) -> Result<Option<Plan>, String> {
    if !cfg.tailnet {
        return Ok(None);
    }
    let actor = cfg.actor.clone().ok_or_else(|| {
        "[core.network].actor is required: name the principal network calls act as".to_string()
    })?;
    let ip = rules::bind_address(&cfg.bind, rules::tailscale_ip4)?;
    let (token_path, explicit) = match &cfg.token_file {
        Some(path) => (path.clone(), true),
        None => (state_dir.join(core_service::NETWORK_TOKEN_FILE), false),
    };
    let key = core_service::vault_key(vault);
    let (token, minted) = rules::load_token(&token_path, explicit, &key)?;
    Ok(Some(Plan {
        ip,
        port: cfg.port,
        token,
        key,
        actor,
        write: cfg.write,
        token_path,
        minted,
    }))
}

/// Report a refused start-up and answer the exit status.
pub(super) fn refused(why: &str) -> i32 {
    eprintln!(
        "shards-host: network listener refused: {why}; {}",
        rules::TAILNET_RULE
    );
    1
}

/// A bound network listener and the guard that serves it.
pub(super) struct Bound {
    pub(super) listener: tokio::net::TcpListener,
    pub(super) url: String,
    pub(super) guard: Arc<NetGuard>,
    pub(super) token_path: PathBuf,
    pub(super) minted: bool,
}

/// Bind exactly the planned address. A failure is a refusal; no other address is tried.
pub(super) async fn bind(plan: Plan, state_dir: &FsPath) -> Result<Bound, String> {
    let addr = SocketAddr::new(plan.ip, plan.port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr}: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("bind {addr}: {e}"))?;
    let dns = if plan.ip.is_loopback() {
        None
    } else {
        tokio::task::spawn_blocking(rules::tailscale_dns_name)
            .await
            .ok()
            .flatten()
    };
    let audit_path = state_dir.join(AUDIT_FILE);
    let audit = open_audit(&audit_path)
        .map_err(|e| format!("cannot open the audit log {}: {e}", audit_path.display()))?;
    Ok(Bound {
        listener,
        url: format!("http://{addr}"),
        guard: Arc::new(NetGuard {
            hosts: rules::allowed_hosts(addr.port(), plan.ip, dns.as_deref()),
            token: plan.token,
            key: plan.key,
            actor: plan.actor,
            write: plan.write,
            audit: Mutex::new(audit),
            backoff: Mutex::new(Backoff::default()),
            serial: tokio::sync::Mutex::new(()),
            bucket: Mutex::new(Bucket::new(Instant::now())),
        }),
        token_path: plan.token_path,
        minted: plan.minted,
    })
}

/// Open the audit log for appending, 0600, never through a symlink.
fn open_audit(path: &FsPath) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

/// The network listener's guard state.
pub(super) struct NetGuard {
    token: NetworkToken,
    key: String,
    actor: String,
    write: bool,
    hosts: Vec<String>,
    audit: Mutex<std::fs::File>,
    backoff: Mutex<Backoff>,
    /// Held while an attempt waits out the backoff, so parallel guesses queue behind it.
    serial: tokio::sync::Mutex<()>,
    bucket: Mutex<Bucket>,
}

enum Route {
    Call(String),
    Health,
    Capabilities,
}

/// The routes that exist on the network. A tool name is plain lowercase ASCII, so an encoded
/// spelling (`host%5Frestore`) cannot reach a `host_*` tool after decoding.
fn route(method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::GET, "/api/health") => Some(Route::Health),
        (&Method::GET, "/api/capabilities") => Some(Route::Capabilities),
        (&Method::POST, _) => path
            .strip_prefix("/api/call/")
            .filter(|tool| {
                !tool.is_empty()
                    && !tool.starts_with("host_")
                    && tool
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            })
            .map(|tool| Route::Call(tool.to_owned())),
        _ => None,
    }
}

/// What the audit line names: the tool of a call path, else the path. Bounded.
fn audit_label(path: &str) -> String {
    path.strip_prefix("/api/call/")
        .unwrap_or(path)
        .chars()
        .take(128)
        .collect()
}

/// A refusal, and whether the request had authenticated before it.
struct Refused {
    response: Response,
    authenticated: bool,
}

fn before_auth(response: Response) -> Refused {
    Refused {
        response,
        authenticated: false,
    }
}

fn after_auth(response: Response) -> Refused {
    Refused {
        response,
        authenticated: true,
    }
}

impl NetGuard {
    fn delay(&self) -> std::time::Duration {
        self.backoff
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .delay()
    }

    async fn admit(
        &self,
        route: Option<&Route>,
        headers: &HeaderMap,
        source: SocketAddr,
    ) -> Result<(), Refused> {
        let Some(route) = route else {
            return Err(before_auth(envelope(
                StatusCode::NOT_FOUND,
                "not_found",
                3,
                "no such route on the network listener".into(),
            )));
        };
        let host = headers
            .get(HOST)
            .and_then(|h| h.to_str().ok())
            .map(str::to_ascii_lowercase);
        if !host.is_some_and(|h| self.hosts.contains(&h)) {
            return Err(before_auth(envelope(
                StatusCode::FORBIDDEN,
                "forbidden",
                2,
                "host header must name this listener".into(),
            )));
        }
        if headers.contains_key(ORIGIN) {
            return Err(before_auth(envelope(
                StatusCode::FORBIDDEN,
                "forbidden",
                2,
                "browser origins are refused on the network listener".into(),
            )));
        }
        self.authenticate(headers, source)
            .await
            .map_err(before_auth)?;
        if !self
            .bucket
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take(Instant::now())
        {
            let mut response = envelope(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                1,
                "the network token is over its request budget; retry shortly".into(),
            );
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("1"));
            return Err(after_auth(response));
        }
        if headers.get("x-shards-vault").and_then(|v| v.to_str().ok()) != Some(self.key.as_str()) {
            return Err(after_auth(envelope(
                StatusCode::FORBIDDEN,
                "vault_mismatch",
                1,
                "x-shards-vault must name the vault this listener serves".into(),
            )));
        }
        if let Route::Call(tool) = route {
            if !self.write && shards_host::tool_mutates(tool) {
                return Err(after_auth(envelope(
                    StatusCode::FORBIDDEN,
                    "scope_denied",
                    2,
                    format!(
                        "{tool} needs the write scope, which [core.network].scopes does not grant"
                    ),
                )));
            }
        }
        Ok(())
    }

    /// Wait out the backoff, then check the bearer. Neither outcome logs the value.
    async fn authenticate(&self, headers: &HeaderMap, source: SocketAddr) -> Result<(), Response> {
        let _turn = if self.delay().is_zero() {
            None
        } else {
            let turn = self.serial.lock().await;
            tokio::time::sleep(self.delay()).await;
            Some(turn)
        };
        let bearer = headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                let (scheme, token) = v.split_once(' ')?;
                scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
            });
        let by_bearer = bearer.is_some_and(|t| self.token.matches(t.as_bytes()));
        let by_header = headers
            .get(TOKEN_HEADER)
            .is_some_and(|v| self.token.matches(v.as_bytes()));
        let mut backoff = self.backoff.lock().unwrap_or_else(|p| p.into_inner());
        if by_bearer | by_header {
            backoff.succeed();
            return Ok(());
        }
        backoff.fail();
        drop(backoff);
        eprintln!("shards-host network: refused an unauthenticated request from {source}");
        Err(envelope(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            2,
            "missing or unknown network token: send Authorization: Bearer <token>".into(),
        ))
    }

    /// One JSON line per request: when, from where, as whom, which tool or route, what status.
    /// Never a body, an argument or the token.
    fn audit(&self, source: SocketAddr, actor: Option<&str>, tool: &str, status: StatusCode) {
        let line = json!({
            "at": shards::timefmt::iso_seconds_z(&shards::timefmt::now_utc()),
            "source": source.to_string(),
            "actor": actor,
            "tool": tool,
            "status": status.as_u16(),
        });
        let mut file = self.audit.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(error) = writeln!(file, "{line}") {
            eprintln!("shards-host network: cannot append to the audit log: {error}");
        }
    }
}

/// The network listener's middleware: admit or refuse, then audit.
pub(super) async fn guard(
    State(g): State<Arc<NetGuard>>,
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    let tool = audit_label(req.uri().path());
    let route = route(req.method(), req.uri().path());
    let headers = req.headers().clone();
    let (response, authenticated) = match g.admit(route.as_ref(), &headers, source).await {
        Err(refused) => (refused.response, refused.authenticated),
        Ok(()) => {
            let local = req.headers_mut();
            for name in LOCAL_HEADERS {
                local.remove(name);
            }
            local.remove(AUTHORIZATION);
            local.remove(TOKEN_HEADER);
            req.extensions_mut().insert(NetCtx {
                actor: g.actor.clone(),
                write: g.write,
            });
            (next.run(req).await, true)
        }
    };
    g.audit(
        source,
        authenticated.then_some(g.actor.as_str()),
        &tool,
        response.status(),
    );
    response
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn only_three_routes_exist_and_no_host_tool() {
        let call = |path| route(&Method::POST, path);
        assert!(
            matches!(call("/api/call/shards_task_list"), Some(Route::Call(t)) if t == "shards_task_list")
        );
        assert!(matches!(
            route(&Method::GET, "/api/health"),
            Some(Route::Health)
        ));
        assert!(matches!(
            route(&Method::GET, "/api/capabilities"),
            Some(Route::Capabilities)
        ));
        for path in [
            "/api/call/host_task_list",
            "/api/call/host%5Frestore",
            "/api/call/",
            "/api/call/shards_task_list/x",
            "/api/call/Shards_task_list",
            "/api/events",
            "/api/shutdown",
            "/api/health",
        ] {
            assert!(call(path).is_none(), "POST {path}");
        }
        for path in [
            "/api/call/shards_task_list",
            "/api/events",
            "/api/lease",
            "/",
        ] {
            assert!(route(&Method::GET, path).is_none(), "GET {path}");
        }
        assert_eq!(
            audit_label("/api/call/shards_task_list"),
            "shards_task_list"
        );
        assert_eq!(audit_label("/api/events"), "/api/events");
        assert_eq!(
            audit_label(&format!("/{}", "x".repeat(500)))
                .chars()
                .count(),
            128
        );
    }
}
