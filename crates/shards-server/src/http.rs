//! The outer HTTP layer, health and the server loop.

use std::future::Future;
use std::io;
use std::net::Ipv6Addr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio::time::Sleep;

use crate::admin;
use crate::hub::{Hub, Kind};
use crate::mcp;
use crate::todoist;

const MAX_BODY: usize = 4 * 1024 * 1024;
/// A byte limit is not a memory limit: a parsed value costs far more than its bytes.
/// Object keys count too: they take memory as values do.
const MAX_VALUES: usize = 100_000;

/// Decode a JSON object after the HTTP layer has bounded its bytes and values.
/// Serde also accepts positional arrays for structs; these endpoints require named fields.
pub(crate) fn json_object<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Option<T> {
    let input = std::str::from_utf8(body).ok()?;
    if !input.trim_start().starts_with('{') {
        return None;
    }
    let mut decoder = serde_json::Deserializer::from_str(input);
    let value = T::deserialize(&mut decoder).ok()?;
    decoder.end().ok()?;
    Some(value)
}

/// The server's timeouts and bounds. Tests shorten them.
#[derive(Clone, Copy)]
pub struct Limits {
    /// To receive the request head.
    pub header: Duration,
    /// To receive the request body.
    pub body: Duration,
    /// For a write the client does not take; idle time does not count.
    pub write: Duration,
    /// Open connections; the next one waits.
    pub connections: usize,
    /// For open connections to finish after a stop.
    pub deadline: Duration,
    /// Between retries of an unfinished write.
    pub retry: Duration,
    /// For a message from a stream's client; a laptop pings every 30 s.
    pub silence: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            header: Duration::from_secs(10),
            body: Duration::from_secs(30),
            write: Duration::from_secs(30),
            connections: 256,
            deadline: Duration::from_secs(30),
            retry: Duration::from_secs(5),
            silence: Duration::from_secs(90),
        }
    }
}

/// Listen on every address, IPv6 and IPv4. A machine without IPv6 gets IPv4 alone.
pub async fn listen(port: u16) -> io::Result<TcpListener> {
    match dual_stack(port) {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind(("0.0.0.0", port)).await,
    }
}

fn dual_stack(port: u16) -> io::Result<TcpListener> {
    let socket = TcpSocket::new_v6()?;
    socket.set_reuseaddr(true)?;
    // Off by default on Linux, but a machine can be set the other way.
    rustix::net::sockopt::set_ipv6_v6only(&socket, false)?;
    socket.bind((Ipv6Addr::UNSPECIFIED, port).into())?;
    socket.listen(1024)
}

pub async fn serve(
    hub: Arc<Hub>,
    listener: TcpListener,
    stop: impl Future<Output = ()>,
) -> io::Result<()> {
    serve_with(hub, listener, stop, Limits::default()).await
}

/// Serve until `stop`, then drain the connections and wait for the running call.
pub async fn serve_with(
    hub: Arc<Hub>,
    listener: TcpListener,
    stop: impl Future<Output = ()>,
    limits: Limits,
) -> io::Result<()> {
    println!("shards-server listening on {}", listener.local_addr()?);
    let retry = tokio::spawn(retry(hub.clone(), limits.retry));
    let app = router(hub.clone(), limits);
    let places = Arc::new(Semaphore::new(limits.connections));
    let (stopping, stopped) = watch::channel(());
    let mut connections = JoinSet::new();
    let mut scheduler = tokio::spawn(todoist::schedule(hub.clone(), stopped.clone()));
    let mut stop = std::pin::pin!(stop);
    loop {
        let accept = async {
            let place = places.clone().acquire_owned().await.ok();
            (listener.accept().await, place)
        };
        let (accepted, place) = tokio::select! {
            () = &mut stop => break,
            next = accept => next,
        };
        while connections.try_join_next().is_some() {}
        let (stream, place) = match (accepted, place) {
            (Ok((stream, _)), Some(place)) => (stream, place),
            (Err(error), _) => {
                eprintln!("shards-server: cannot accept a connection: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            // The semaphore is never closed.
            (Ok(_), None) => break,
        };
        let io = TokioIo::new(Counted {
            stream,
            write_limit: limits.write,
            stalled: None,
            _place: place,
        });
        let connection = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(limits.header)
            // A client that hangs up after its request still gets it run: without this the
            // request is dropped at the end of the stream, and a sent write is lost.
            .half_close(true)
            .serve_connection(io, TowerToHyperService::new(app.clone()))
            .with_upgrades();
        let mut stopped = stopped.clone();
        connections.spawn(async move {
            let mut connection = std::pin::pin!(connection);
            // A connection error is the client's: nothing to report.
            tokio::select! {
                _ = connection.as_mut() => {}
                _ = stopped.changed() => {
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
        });
    }
    drop(listener);
    let _ = stopping.send(());
    // An upgraded socket has left its connection, so the streams are waited for on their own.
    let drained = async {
        let served = async { while connections.join_next().await.is_some() {} };
        tokio::join!(hub.close_streams(), served);
    };
    // One deadline for both, so that the stop fits in the container's stop timeout.
    let until = tokio::time::Instant::now() + limits.deadline;
    if tokio::time::timeout_at(until, drained).await.is_err() {
        connections.shutdown().await;
    }
    // A run in progress ends after the request it has out.
    if tokio::time::timeout_at(until, &mut scheduler)
        .await
        .is_err()
    {
        scheduler.abort();
    }
    retry.abort();
    hub.settle().await;
    Ok(())
}

async fn retry(hub: Arc<Hub>, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        hub.retry().await;
    }
}

/// A socket that holds its connection place, also after an upgrade. A write the client does not
/// take within the limit fails, which closes the connection and frees the place.
struct Counted {
    stream: TcpStream,
    write_limit: Duration,
    /// Runs only while a write is blocked.
    stalled: Option<Pin<Box<Sleep>>>,
    _place: OwnedSemaphorePermit,
}

impl AsyncRead for Counted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Counted {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        if let Poll::Ready(written) = Pin::new(&mut this.stream).poll_write(cx, buf) {
            this.stalled = None;
            return Poll::Ready(written);
        }
        let limit = this.write_limit;
        let timer = this
            .stalled
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
        timer
            .as_mut()
            .poll(cx)
            .map(|()| Err(io::ErrorKind::TimedOut.into()))
    }

    // `poll_write_vectored` keeps its default, which goes through `poll_write`. A TCP flush and
    // shutdown never wait for the client, so they need no timer.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[derive(Clone)]
struct Outer {
    hub: Arc<Hub>,
    body_timeout: Duration,
}

fn router(hub: Arc<Hub>, limits: Limits) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/admin/{*path}", any(admin::serve))
        .fallback(|| async { not_found() })
        .merge(mcp::routes(hub.clone()))
        .merge(crate::sync::routes(limits.silence))
        .merge(todoist::routes())
        .layer(middleware::from_fn_with_state(
            Outer {
                hub: hub.clone(),
                body_timeout: limits.body,
            },
            outer,
        ))
        .layer(DefaultBodyLimit::disable())
        .with_state(hub)
}

async fn health(State(hub): State<Arc<Hub>>) -> Response {
    if hub.healthy().await {
        "ok".into_response()
    } else {
        unavailable()
    }
}

enum Route {
    Health,
    Key(Kind),
    Admin,
}

fn route(path: &str) -> Option<Route> {
    match path {
        "/health" => Some(Route::Health),
        "/mcp" => Some(Route::Key(Kind::Agent)),
        "/sync" => Some(Route::Key(Kind::Device)),
        _ if path.starts_with("/sync/") => Some(Route::Key(Kind::Device)),
        _ if path.starts_with("/admin/") => Some(Route::Admin),
        _ => None,
    }
}

/// Every refusal that needs no body comes first, in this order: declared size, bearer prefix,
/// route, admin secret, key, rate limit. Then the bounded body, its value count,
/// then a queue place.
async fn outer(State(outer): State<Outer>, mut request: Request, next: Next) -> Response {
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|length| length > MAX_BODY as u64) {
        return too_large();
    }
    let bearer = bearer(request.headers()).map(String::from);
    let route = route(request.uri().path());
    if matches!(route, Some(Route::Key(_)))
        && !bearer.as_deref().is_some_and(|b| b.starts_with("shards_"))
    {
        return unauthorized();
    }
    match route {
        None => return not_found(),
        Some(Route::Health) if request.method() == Method::GET => return next.run(request).await,
        Some(Route::Health) => return not_found(),
        Some(Route::Admin) => {
            let Some(secret) = outer.hub.env().admin_secret.as_deref() else {
                return problem(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "ADMIN_SECRET must be set to 32 to 512 letters, digits and symbols, without spaces",
                );
            };
            // Digests, so neither the length nor a matching prefix shows in timing.
            let right =
                bearer.is_some_and(|b| Sha256::digest(b).ct_eq(&Sha256::digest(secret)).into());
            if !right {
                return problem(
                    StatusCode::UNAUTHORIZED,
                    "the admin secret is missing or wrong",
                );
            }
        }
        Some(Route::Key(kind)) => {
            let found = match bearer {
                Some(key) => outer.hub.lookup(kind, &key).await,
                None => Ok(None),
            };
            let grant = match found {
                Ok(Some(grant)) => grant,
                Ok(None) => return unauthorized(),
                // Not a 401: a laptop takes that as final and asks to be set up again.
                Err(error) => {
                    eprintln!("shards-server: cannot look up a key: {error}");
                    return unavailable();
                }
            };
            if !outer.hub.admit(&grant.id) {
                return too_many();
            }
            request.extensions_mut().insert(grant);
        }
    }
    let (parts, body) = request.into_parts();
    let read = Limited::new(body, MAX_BODY).collect();
    let body = match tokio::time::timeout(outer.body_timeout, read).await {
        Ok(Ok(body)) => body.to_bytes(),
        Ok(Err(error)) if error.is::<LengthLimitError>() => return too_large(),
        Ok(Err(_)) => return problem(StatusCode::BAD_REQUEST, "cannot read the request body"),
        Err(_) => {
            let timeout = problem(
                StatusCode::REQUEST_TIMEOUT,
                "the request body took too long",
            );
            return ([(header::CONNECTION, "close")], timeout).into_response();
        }
    };
    if too_many_values(&body) {
        let message = "request body has too many JSON keys and values";
        return problem(StatusCode::PAYLOAD_TOO_LARGE, message);
    }
    let mut request = Request::from_parts(parts, Body::from(body));
    let Ok(slot) = outer.hub.reserve() else {
        let busy = problem(StatusCode::SERVICE_UNAVAILABLE, "the hub is busy");
        return ([(header::RETRY_AFTER, "1")], busy).into_response();
    };
    request.extensions_mut().insert(slot);
    next.run(request).await
}

/// Counts `,` `:` `[` `{` outside JSON strings, before anything parses the body.
/// Every JSON value but the outermost follows one of them.
fn too_many_values(body: &[u8]) -> bool {
    let (mut count, mut quoted, mut escaped) = (0_usize, false, false);
    for &byte in body {
        if escaped {
            escaped = false;
        } else if quoted {
            escaped = byte == b'\\';
            quoted = byte != b'"';
        } else if byte == b'"' {
            quoted = true;
        } else if matches!(byte, b',' | b':' | b'[' | b'{') {
            count += 1;
        }
    }
    count > MAX_VALUES
}

/// `Authorization: Bearer <token>`: 1 to 512 bytes without spaces.
pub(crate) fn bearer(headers: &axum::http::HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let fits = (1..=512).contains(&token.len()) && !token.contains(char::is_whitespace);
    (scheme.eq_ignore_ascii_case("bearer") && fits).then_some(token)
}

pub(crate) fn problem(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

pub(crate) fn not_found() -> Response {
    problem(StatusCode::NOT_FOUND, "not found")
}

fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "unavailable").into_response()
}

fn too_many() -> Response {
    let retry = [(header::RETRY_AFTER, "60")];
    (StatusCode::TOO_MANY_REQUESTS, retry, "Too many requests").into_response()
}

fn too_large() -> Response {
    problem(StatusCode::PAYLOAD_TOO_LARGE, "request body is over 4 MiB")
}

fn unauthorized() -> Response {
    let challenge = [(header::WWW_AUTHENTICATE, r#"Bearer realm="shards""#)];
    (StatusCode::UNAUTHORIZED, challenge, "Unauthorized").into_response()
}
