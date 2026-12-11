//! Shared client for the resident core over its per-vault Unix socket.
//!
//! Connect to `~/.shards/run/shards-<hash12>.core.sock`, check that the socket belongs to this
//! uid, speak HTTP/1.1 over it, carry the `x-shards-protocol` handshake, parse the
//! `GET /api/health` reply and run `POST /api/call/{tool}`. One typed error
//! ([`CoreClientError`]) covers a foreign socket owner, a missing or rejected token, a version
//! mismatch, a core-reported error envelope and the wall clock, so every consumer maps the same
//! outcomes the same way.
//!
//! The same client also speaks to a pinned loopback TCP endpoint (`SHARDS_HOST_URL`), which
//! `src/cli/forward.rs` resolves; only the connection and the guard header differ.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::VERSION;

/// The wire protocol integer this client speaks. Additive fields do not bump it.
pub const PROTOCOL: u32 = 1;

/// The header naming the acting identity of a call, percent-encoded. On `shape=cli` it
/// replaces the core's own identity; on `shape=mcp` it does the same, and an empty value means
/// the caller has no identity. Absent, a `shape=mcp` call runs as the core's own identity.
pub const ACTOR_HEADER: &str = "x-shards-actor";

/// The header carrying a remote caller's resolved principal (actor, scopes, members) as
/// percent-encoded JSON. Restrict-only: the core runs the call under that principal's
/// visibility and write rules, which can only narrow what the same-uid caller could already
/// do linked. The core reads it on its Unix socket only and refuses it on every TCP listener.
pub const PRINCIPAL_HEADER: &str = "x-shards-principal";

/// A wedged core must fail a consumer instead of hanging it.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);

/// The largest reply this client will read. The core never sends more than its wire cap
/// (`crates/shards-gateway` pins the same 16 MiB above the 4 MiB document limit), so a bigger
/// body is a protocol violation rather than a payload to buffer. A 1 MiB cap here would refuse
/// the `/api/call` results this client carries from phase 3 on.
const MAX_REPLY_BYTES: usize = 16 * 1024 * 1024;

/// Every failure the shared core client can report.
#[derive(Debug, thiserror::Error)]
pub enum CoreClientError {
    /// The socket at `path` belongs to another uid; the client refuses to send a token to it.
    #[error(
        "resident core socket {} is owned by uid {owner}, not by this process (uid {expected}); \
         refusing to connect",
        path.display()
    )]
    PeerRefused {
        path: PathBuf,
        owner: u32,
        expected: u32,
    },
    /// No readable token file for this vault.
    #[error(
        "no resident core token at {}; start the core or run `shards core status`",
        path.display()
    )]
    TokenMissing { path: PathBuf },
    /// The core answered 401: the token is unknown or belongs to another vault.
    #[error("resident core rejected the token for this vault; restart the core to mint a new one")]
    TokenRejected,
    /// The core and the client disagree on the protocol integer or the semver major.
    #[error(
        "resident core version mismatch: core {core_version} (protocol {core_protocol}), \
         client {client_version} (protocol {client_protocol}); run `shards core stop`, then retry"
    )]
    VersionMismatch {
        core_version: String,
        core_protocol: u32,
        client_version: String,
        client_protocol: u32,
    },
    /// The core answered for a different vault.
    #[error("resident core answered for vault {answered}, not for {expected}")]
    VaultMismatch { expected: String, answered: String },
    /// The wall clock expired before a complete reply arrived.
    #[error(
        "resident core did not answer within {deadline:?}; run `shards core stop`, then retry"
    )]
    Timeout { deadline: Duration },
    /// The socket is missing, not connectable or not readable. `sent` is false only when the
    /// failure came before a single request byte was written, the one case a retry is safe.
    #[error("resident core at {} is unreachable: {source}", path.display())]
    Unreachable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
        sent: bool,
    },
    /// The vault path cannot be canonicalised for the per-vault digest.
    #[error("cannot resolve vault {}: {source}", path.display())]
    VaultUnreadable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The reply is not the HTTP/JSON shape the protocol promises.
    #[error("resident core sent a malformed reply: {0}")]
    Protocol(String),
    /// Any other HTTP refusal, carrying the envelope `kind` when the core sent one.
    #[error("resident core returned HTTP {status}{}", kind.as_deref().map(|k| format!(" ({k})")).unwrap_or_default())]
    Http { status: u16, kind: Option<String> },
    /// The core answered a call with its own error envelope: a domain failure (422, the
    /// envelope the verb rendered) or a transport refusal such as `core_busy` or
    /// `payload_too_large`. `code` is the exit status the core named, when it named one.
    #[error("{}", envelope_message(envelope))]
    Refused {
        status: u16,
        envelope: serde_json::Value,
        code: Option<i32>,
    },
}

impl CoreClientError {
    /// Whether the request never left this process, so sending it again cannot double a write.
    pub fn before_send(&self) -> bool {
        matches!(self, CoreClientError::Unreachable { sent: false, .. })
            || matches!(self, CoreClientError::TokenMissing { .. })
    }
}

fn envelope_message(envelope: &serde_json::Value) -> String {
    envelope
        .get("message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("the resident core refused the call")
        .to_string()
}

/// Which serialisation the core applies to a call's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The agent MCP tool's own result, as `Host::call` returns it.
    Mcp,
    /// The bytes the linked CLI prints for `--json`, rendered by the same code in the core.
    Cli,
    /// The agent reply plus the desktop's `source`/`sync_state` annotation on task reads.
    Desktop,
}

/// One `POST /api/call/{tool}` reply.
#[derive(Debug, Clone, PartialEq)]
pub struct CallReply {
    /// The `value` half of the envelope.
    pub value: serde_json::Value,
    /// The `list` half of the envelope.
    pub list: bool,
    /// What the verb wrote to stdout, verbatim, for a `shape=cli` call.
    pub stdout: Option<String>,
    /// What the verb wrote to stderr, for a `shape=cli` call; empty otherwise.
    pub stderr: String,
    /// The exit status the linked verb returned, for a `shape=cli` call; 0 otherwise.
    pub exit: i32,
}

/// A token held in memory (`SHARDS_CORE_TOKEN`); its `Debug` never prints the value.
#[derive(Clone)]
struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Either stream the client can speak HTTP/1.1 over.
trait Duplex: Read + Write {}
impl Duplex for UnixStream {}
impl Duplex for TcpStream {}

/// The `GET /api/health` body.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Health {
    pub status: String,
    pub version: String,
    pub protocol: u32,
    pub vault: String,
    pub pid: u32,
    pub idle_exit_in: u64,
}

/// A client bound to one vault and its per-vault socket and token.
#[derive(Debug, Clone)]
pub struct CoreClient {
    socket: PathBuf,
    token: PathBuf,
    /// A pinned loopback endpoint instead of the socket, for `SHARDS_HOST_URL`.
    tcp: Option<(String, u16)>,
    /// A token given directly rather than read from `token`.
    inline_token: Option<Secret>,
    vault: String,
    /// The uid a socket must belong to. Only tests move it, to prove the refusal without root.
    peer_uid: u32,
    deadline: Duration,
}

impl CoreClient {
    /// Bind to `vault` under the default `~/.shards/run/` directory.
    pub fn new(vault: &Path) -> Result<Self, CoreClientError> {
        Self::in_run_dir(vault, default_run_dir())
    }

    /// Bind to `vault` under an explicit run directory (embedded use and tests).
    pub fn in_run_dir(vault: &Path, run_dir: PathBuf) -> Result<Self, CoreClientError> {
        let digest = vault_digest(vault)?;
        Ok(Self {
            socket: run_dir.join(format!("shards-{digest}.core.sock")),
            token: run_dir.join(format!("shards-{digest}.core.token")),
            tcp: None,
            inline_token: None,
            vault: digest,
            peer_uid: rustix::process::geteuid().as_raw(),
            deadline: DEFAULT_DEADLINE,
        })
    }

    /// A client for an explicit loopback endpoint (`SHARDS_HOST_URL`) and its token: the token
    /// is `token` when given, else read from `token_file`. `vault` is the per-vault digest the
    /// `x-shards-vault` header carries.
    pub fn loopback(
        host: &str,
        port: u16,
        token: Option<String>,
        token_file: PathBuf,
        vault: String,
    ) -> Self {
        Self {
            socket: PathBuf::from(format!("http://{}:{port}", url_host(host))),
            token: token_file,
            tcp: Some((host.to_string(), port)),
            inline_token: token.map(Secret),
            vault,
            peer_uid: rustix::process::geteuid().as_raw(),
            deadline: DEFAULT_DEADLINE,
        }
    }

    /// The socket (or the pinned endpoint) this client dials, for messages.
    pub fn endpoint(&self) -> &Path {
        &self.socket
    }

    /// Test-only seam: expect another uid, so the refusal path runs without a second user or
    /// root. Compiled for unit tests only and never reachable in a build.
    #[cfg(test)]
    fn expecting_uid(mut self, uid: u32) -> Self {
        self.peer_uid = uid;
        self
    }

    /// Replace the wall clock. Tests inject a short one; every consumer uses the default.
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// The wall clock this client applies to one request.
    pub fn deadline(&self) -> Duration {
        self.deadline
    }

    /// The per-vault digest this client addresses.
    pub fn vault(&self) -> &str {
        &self.vault
    }

    /// `GET /api/health`, parsed and checked against this client's protocol and vault.
    pub fn health(&self) -> Result<Health, CoreClientError> {
        // The socket gate runs before the token is read: a socket this process does not own is
        // refused without the secret ever being loaded, and a missing socket reports the more
        // actionable `Unreachable` rather than a token problem.
        self.check_socket_owner()?;
        let token = self.read_token()?;
        let (status, body) = self.exchange(&token)?;
        match status {
            200 => {
                let health: Health = serde_json::from_slice(&body).map_err(|error| {
                    CoreClientError::Protocol(format!("health reply is not valid JSON: {error}"))
                })?;
                self.check_health(&health)?;
                Ok(health)
            }
            401 => Err(CoreClientError::TokenRejected),
            409 => Err(version_mismatch(&body)),
            other => Err(CoreClientError::Http {
                status: other,
                kind: body_kind(&body),
            }),
        }
    }

    /// `POST /api/call/{tool}` with the agent-MCP shape; returns the `value` half.
    pub fn call(
        &self,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, CoreClientError> {
        self.call_shaped(tool, args, Shape::Mcp, None)
            .map(|reply| reply.value)
    }

    /// `POST /api/call/{tool}` in any shape. `actor` is the acting identity of the call: the
    /// core runs the verb as it, never as the identity it was spawned with.
    pub fn call_shaped(
        &self,
        tool: &str,
        args: &serde_json::Value,
        shape: Shape,
        actor: Option<&str>,
    ) -> Result<CallReply, CoreClientError> {
        self.call_inner(tool, args, shape, actor, None)
    }

    /// A `shape=mcp` call under a remote caller's resolved principal ([`PRINCIPAL_HEADER`]),
    /// as `crate::mcp::remote::Principal::to_wire` renders it. Only the core's Unix socket
    /// honours it, so a pinned TCP endpoint refuses the call before anything is sent.
    pub fn call_as_principal(
        &self,
        tool: &str,
        args: &serde_json::Value,
        actor: &str,
        principal: &str,
    ) -> Result<CallReply, CoreClientError> {
        if self.tcp.is_some() {
            return Err(CoreClientError::Protocol(
                "a principal is carried over the local socket only".to_string(),
            ));
        }
        self.call_inner(tool, args, Shape::Mcp, Some(actor), Some(principal))
    }

    fn call_inner(
        &self,
        tool: &str,
        args: &serde_json::Value,
        shape: Shape,
        actor: Option<&str>,
        principal: Option<&str>,
    ) -> Result<CallReply, CoreClientError> {
        if tool.is_empty() || !tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(CoreClientError::Protocol(format!(
                "not a tool name: '{tool}'"
            )));
        }
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let token = self.read_token()?;
        let body = serde_json::to_vec(args).map_err(|error| {
            CoreClientError::Protocol(format!("arguments do not serialise: {error}"))
        })?;
        let mut path = format!("/api/call/{tool}");
        let mut extra = String::from("content-type: application/json\r\n");
        match shape {
            Shape::Mcp => {}
            Shape::Cli => path.push_str("?shape=cli"),
            Shape::Desktop => path.push_str("?shape=desktop"),
        }
        if let Some(actor) = actor {
            extra.push_str(&format!("{ACTOR_HEADER}: {}\r\n", encode_actor(actor)));
        }
        if let Some(principal) = principal {
            extra.push_str(&format!(
                "{PRINCIPAL_HEADER}: {}\r\n",
                encode_actor(principal)
            ));
        }
        let (status, reply) = self.send("POST", &path, &token, &extra, &body)?;
        match status {
            200 => {
                let value: serde_json::Value = serde_json::from_slice(&reply).map_err(|error| {
                    CoreClientError::Protocol(format!("call reply is not valid JSON: {error}"))
                })?;
                if shape == Shape::Cli
                    && value.get("shape").and_then(serde_json::Value::as_str) != Some("cli")
                {
                    return Err(CoreClientError::Protocol(
                        "the core does not render shape=cli; it predates this client".to_string(),
                    ));
                }
                let Some(result) = value.get("value") else {
                    return Err(CoreClientError::Protocol(
                        "call reply has no 'value'".to_string(),
                    ));
                };
                Ok(CallReply {
                    value: result.clone(),
                    list: value
                        .get("list")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    stdout: value
                        .get("stdout")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    stderr: value
                        .get("stderr")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    exit: value
                        .get("exit")
                        .and_then(serde_json::Value::as_i64)
                        .and_then(|code| i32::try_from(code).ok())
                        .unwrap_or(0),
                })
            }
            401 => Err(CoreClientError::TokenRejected),
            413 => Err(CoreClientError::Refused {
                status,
                envelope: serde_json::json!({
                    "kind": "payload_too_large",
                    "message": format!("request body is {} bytes, over the resident core's wire cap", body.len()),
                    "next_action": "send a smaller payload; the vault's own document limit is 4 MiB",
                }),
                code: Some(2),
            }),
            other => Err(refusal(other, &reply)),
        }
    }

    /// Read the per-vault token. Its value never enters an error message.
    fn read_token(&self) -> Result<String, CoreClientError> {
        if let Some(Secret(token)) = &self.inline_token {
            let token = token.trim();
            if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic()) {
                return Err(CoreClientError::TokenRejected);
            }
            return Ok(token.to_string());
        }
        let text =
            std::fs::read_to_string(&self.token).map_err(|_| CoreClientError::TokenMissing {
                path: self.token.clone(),
            })?;
        let token = text.trim();
        if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err(CoreClientError::TokenRejected);
        }
        Ok(token.to_string())
    }

    /// Refuse a socket another uid owns before a token is written to it.
    fn check_socket_owner(&self) -> Result<(), CoreClientError> {
        let metadata = std::fs::symlink_metadata(&self.socket).map_err(|source| {
            CoreClientError::Unreachable {
                path: self.socket.clone(),
                source,
                sent: false,
            }
        })?;
        if !metadata.file_type().is_socket() {
            return Err(CoreClientError::Protocol(format!(
                "{} is not a Unix socket",
                self.socket.display()
            )));
        }
        let expected = self.peer_uid;
        peer_decision(&self.socket, metadata.uid(), expected)
    }

    /// One bounded `GET /api/health`, returning the status and body bytes.
    fn exchange(&self, token: &str) -> Result<(u16, Vec<u8>), CoreClientError> {
        self.send("GET", "/api/health", token, "", &[])
    }

    /// Open the socket (or the pinned TCP endpoint) with the wall clock set on it.
    fn connect(&self) -> Result<Box<dyn Duplex>, CoreClientError> {
        let not_sent = |source: std::io::Error| match self.io_failure("connect", source) {
            CoreClientError::Unreachable { path, source, .. } => CoreClientError::Unreachable {
                path,
                source,
                sent: false,
            },
            other => other,
        };
        // One timeout, set while the peer is still open: macOS rejects a later `SO_RCVTIMEO`
        // on a socket whose peer has already closed. The total wall clock is checked separately.
        match &self.tcp {
            Some((host, port)) => {
                let stream = TcpStream::connect((host.as_str(), *port)).map_err(not_sent)?;
                stream
                    .set_read_timeout(Some(self.deadline))
                    .and_then(|()| stream.set_write_timeout(Some(self.deadline)))
                    .map_err(not_sent)?;
                Ok(Box::new(stream))
            }
            None => {
                let stream = UnixStream::connect(&self.socket).map_err(not_sent)?;
                stream
                    .set_read_timeout(Some(self.deadline))
                    .and_then(|()| stream.set_write_timeout(Some(self.deadline)))
                    .map_err(not_sent)?;
                Ok(Box::new(stream))
            }
        }
    }

    /// One bounded request: connect, write head and body, read the reply.
    fn send(
        &self,
        method: &str,
        path: &str,
        token: &str,
        extra_headers: &str,
        body: &[u8],
    ) -> Result<(u16, Vec<u8>), CoreClientError> {
        let started = Instant::now();
        let mut stream = self.connect()?;
        // The loopback TCP guard admits exactly `x-shards-client: 1`; the socket has no guard
        // and takes the client version, which a 409 names back.
        let client = if self.tcp.is_some() { "1" } else { VERSION };
        let length = if method == "GET" {
            String::new()
        } else {
            format!("content-length: {}\r\n", body.len())
        };
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\n\
             host: localhost\r\n\
             x-shards-protocol: {PROTOCOL}\r\n\
             x-shards-client: {client}\r\n\
             x-shards-vault: {}\r\n\
             x-shards-token: {token}\r\n\
             {extra_headers}{length}\
             connection: close\r\n\
             \r\n",
            self.vault
        )
        .into_bytes();
        request.extend_from_slice(body);
        stream
            .write_all(&request)
            .map_err(|source| self.io_failure("write", source))?;
        self.read_reply(&mut *stream, started)
    }

    /// HTTP/1.1 status line, headers and a body capped at [`MAX_REPLY_BYTES`].
    fn read_reply(
        &self,
        stream: &mut dyn Read,
        started: Instant,
    ) -> Result<(u16, Vec<u8>), CoreClientError> {
        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        self.ensure_time_left(started)?;
        reader
            .read_line(&mut status_line)
            .map_err(|source| self.io_failure("read status", source))?;
        if status_line.is_empty() {
            return Err(CoreClientError::Protocol(
                "core closed the connection without a reply".to_string(),
            ));
        }
        if status_line.len() > 8192 {
            return Err(CoreClientError::Protocol(
                "core sent an oversized HTTP status line".to_string(),
            ));
        }
        let mut parts = status_line.split_whitespace();
        let version = parts.next();
        let status = parts.next().and_then(|value| value.parse::<u16>().ok());
        let (Some("HTTP/1.1"), Some(status)) = (version, status) else {
            return Err(CoreClientError::Protocol(
                "core sent a bad HTTP status line".to_string(),
            ));
        };

        let mut content_length: Option<usize> = None;
        loop {
            self.ensure_time_left(started)?;
            let mut header = String::new();
            if reader
                .read_line(&mut header)
                .map_err(|source| self.io_failure("read header", source))?
                == 0
            {
                break;
            }
            let header = header.trim_end_matches(['\r', '\n']);
            if header.is_empty() {
                break;
            }
            if header.len() > 8192 {
                return Err(CoreClientError::Protocol(
                    "core sent an oversized HTTP header".to_string(),
                ));
            }
            if let Some((name, value)) = header.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    let length = value.trim().parse::<usize>().map_err(|_| {
                        CoreClientError::Protocol(
                            "core sent a bad content-length header".to_string(),
                        )
                    })?;
                    content_length = Some(length);
                }
            }
        }

        self.ensure_time_left(started)?;
        let body = match content_length {
            Some(length) if length > MAX_REPLY_BYTES => {
                return Err(CoreClientError::Protocol(format!(
                    "reply body is {length} bytes, over the {MAX_REPLY_BYTES} byte cap"
                )));
            }
            Some(length) => {
                let mut body = vec![0u8; length];
                reader
                    .read_exact(&mut body)
                    .map_err(|source| self.io_failure("read body", source))?;
                body
            }
            None => {
                let mut body = Vec::new();
                reader
                    .take(MAX_REPLY_BYTES as u64 + 1)
                    .read_to_end(&mut body)
                    .map_err(|source| self.io_failure("read body", source))?;
                if body.len() > MAX_REPLY_BYTES {
                    return Err(CoreClientError::Protocol(format!(
                        "reply body is over the {MAX_REPLY_BYTES} byte cap"
                    )));
                }
                body
            }
        };
        Ok((status, body))
    }

    /// Refuse a core that speaks another protocol, another semver major or another vault.
    fn check_health(&self, health: &Health) -> Result<(), CoreClientError> {
        if health.protocol != PROTOCOL || semver_major(&health.version) != semver_major(VERSION) {
            return Err(CoreClientError::VersionMismatch {
                core_version: health.version.clone(),
                core_protocol: health.protocol,
                client_version: VERSION.to_string(),
                client_protocol: PROTOCOL,
            });
        }
        if health.vault != self.vault {
            return Err(CoreClientError::VaultMismatch {
                expected: self.vault.clone(),
                answered: health.vault.clone(),
            });
        }
        Ok(())
    }

    /// Fail when the one wall clock has run out between reads.
    fn ensure_time_left(&self, started: Instant) -> Result<(), CoreClientError> {
        if started.elapsed() >= self.deadline {
            return Err(CoreClientError::Timeout {
                deadline: self.deadline,
            });
        }
        Ok(())
    }

    /// Map an IO failure onto the wall clock or an unreachable socket.
    fn io_failure(&self, stage: &'static str, source: std::io::Error) -> CoreClientError {
        match source.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                CoreClientError::Timeout {
                    deadline: self.deadline,
                }
            }
            std::io::ErrorKind::UnexpectedEof => CoreClientError::Protocol(
                "core closed the connection before the reply was complete".to_string(),
            ),
            _ => CoreClientError::Unreachable {
                path: self.socket.clone(),
                source: std::io::Error::new(source.kind(), format!("{stage}: {source}")),
                sent: true,
            },
        }
    }
}

/// A host as it appears in a URL: an IPv6 literal is bracketed.
fn url_host(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Read a non-2xx call reply into the typed error. A 422 carries the verb's own envelope as
/// text in `message`; every other refusal is the envelope itself.
fn refusal(status: u16, body: &[u8]) -> CoreClientError {
    let value: serde_json::Value = serde_json::from_slice(body).unwrap_or(serde_json::Value::Null);
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_i64)
        .and_then(|code| i32::try_from(code).ok());
    if status == 409
        && value.get("kind").and_then(serde_json::Value::as_str) == Some("version_mismatch")
    {
        return version_mismatch(body);
    }
    if status == 422 && value.get("kind").and_then(serde_json::Value::as_str) == Some("domain") {
        let inner = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .filter(|inner| {
                inner
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    .is_some()
            });
        if let Some(envelope) = inner {
            return CoreClientError::Refused {
                status,
                envelope,
                code,
            };
        }
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("the resident core rejected the call");
        return CoreClientError::Refused {
            status,
            envelope: serde_json::json!({"kind": "error", "message": message, "next_action": "fix the input and retry"}),
            code,
        };
    }
    if value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .is_some()
        && value.get("message").is_some()
    {
        return CoreClientError::Refused {
            status,
            envelope: value,
            code,
        };
    }
    CoreClientError::Http {
        status,
        kind: body_kind(body),
    }
}

/// Percent-encode an identity for [`ACTOR_HEADER`]: every byte outside RFC 3986 "unreserved".
pub fn encode_actor(actor: &str) -> String {
    let mut out = String::new();
    for byte in actor.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The inverse of [`encode_actor`]; `None` for a malformed or non-UTF-8 value.
pub fn decode_actor(header: &str) -> Option<String> {
    let bytes = header.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The peer-uid decision: a socket owned by any uid but this process is refused.
fn peer_decision(path: &Path, owner: u32, expected: u32) -> Result<(), CoreClientError> {
    if owner != expected {
        return Err(CoreClientError::PeerRefused {
            path: path.to_path_buf(),
            owner,
            expected,
        });
    }
    Ok(())
}

/// The `kind` of an error envelope, when the body carries a known transport kind.
fn body_kind(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let kind = value.get("kind").and_then(serde_json::Value::as_str)?;
    matches!(
        kind,
        "bad_request"
            | "unauthorized"
            | "forbidden"
            | "scope_denied"
            | "identity_mismatch"
            | "host_tool_refused"
            | "version_mismatch"
            | "body_too_large"
            | "unknown_tool"
            | "rate_limited"
            | "internal"
    )
    .then(|| kind.to_string())
}

/// Read a 409 body into the typed mismatch, tolerating missing fields.
fn version_mismatch(body: &[u8]) -> CoreClientError {
    let value: serde_json::Value = serde_json::from_slice(body).unwrap_or(serde_json::Value::Null);
    let text = |key: &str, fallback: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or(fallback)
            .to_string()
    };
    let number = |key: &str, fallback: u32| {
        value
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .map_or(fallback, |value| value as u32)
    };
    CoreClientError::VersionMismatch {
        core_version: text("core_version", "unknown"),
        core_protocol: number("core_protocol", 0),
        client_version: text("client_version", VERSION),
        client_protocol: number("client_protocol", PROTOCOL),
    }
}

/// The leading semver component, or `None` when the version is not semver-shaped.
fn semver_major(version: &str) -> Option<u64> {
    version.split('.').next()?.parse::<u64>().ok()
}

/// The first 12 hex characters of SHA-256 over the canonical vault path.
pub fn vault_digest(vault: &Path) -> Result<String, CoreClientError> {
    let canonical =
        std::fs::canonicalize(vault).map_err(|source| CoreClientError::VaultUnreadable {
            path: vault.to_path_buf(),
            source,
        })?;
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_os_str().as_bytes());
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(hex.chars().take(12).collect())
}

/// `~/.shards/run/`, where the core keeps its socket and token.
pub fn default_run_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".shards")
        .join("run")
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice
)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::Instant;

    use tempfile::TempDir;

    struct Fixture {
        _dir: TempDir,
        vault: PathBuf,
        run: PathBuf,
        digest: String,
        socket: PathBuf,
        token: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let vault = dir.path().join("vault");
            std::fs::create_dir(&vault).unwrap();
            let run = dir.path().join("run");
            std::fs::create_dir(&run).unwrap();
            let digest = vault_digest(&vault).unwrap();
            let socket = run.join(format!("shards-{digest}.core.sock"));
            let token = run.join(format!("shards-{digest}.core.token"));
            Self {
                _dir: dir,
                vault,
                run,
                digest,
                socket,
                token,
            }
        }

        fn client(&self) -> CoreClient {
            CoreClient::in_run_dir(&self.vault, self.run.clone()).unwrap()
        }

        fn write_token(&self, value: &str) {
            std::fs::write(&self.token, value).unwrap();
        }

        fn listener(&self) -> std::os::unix::net::UnixListener {
            std::os::unix::net::UnixListener::bind(&self.socket).unwrap()
        }

        /// Serve exactly one request, then return the request head to the test.
        fn serve_once(&self, status: &str, body: &str) -> Receiver<String> {
            let listener = self.listener();
            let status = status.to_string();
            let body = body.to_string();
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let head = read_head(&stream);
                let _ = tx.send(head);
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            });
            rx
        }

        /// Accept one connection and never answer.
        fn serve_silence(&self) {
            let listener = self.listener();
            thread::spawn(move || {
                let (_stream, _) = listener.accept().unwrap();
                thread::sleep(Duration::from_secs(3));
            });
        }

        /// Accept one connection and hold it open far longer than any client deadline.
        fn hold_open(&self) {
            let listener = self.listener();
            thread::spawn(move || {
                let Ok((_stream, _)) = listener.accept() else {
                    return;
                };
                thread::sleep(Duration::from_secs(30));
            });
        }
    }

    fn read_head(stream: &UnixStream) -> String {
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 {
                break;
            }
            if line.trim().is_empty() {
                break;
            }
            head.push_str(&line);
        }
        head
    }

    fn recv_head(rx: Receiver<String>) -> String {
        rx.recv_timeout(Duration::from_secs(2))
            .expect("the client sent a request")
    }

    /// The uid this test process runs as; a socket must belong to it.
    fn own_uid() -> u32 {
        rustix::process::geteuid().as_raw()
    }

    #[test]
    fn a_socket_another_uid_owns_is_refused_before_any_token_is_sent() {
        let fx = Fixture::new();
        fx.write_token("tok-peer-do-not-send");
        let request = fx.serve_once("200 OK", "{}");
        let started = Instant::now();
        // The seam moves only the expected uid, so this runs unprivileged in CI.
        let err = fx
            .client()
            .expecting_uid(own_uid() + 1)
            .health()
            .unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "the refusal must not hang: {elapsed:?}"
        );
        match err {
            CoreClientError::PeerRefused {
                owner, expected, ..
            } => {
                assert_eq!(owner, own_uid());
                assert_eq!(expected, own_uid() + 1);
            }
            other => panic!("expected PeerRefused, got {other:?}"),
        }
        assert!(
            request
                .recv_timeout(Duration::from_millis(500))
                .map(|head| head.is_empty())
                .unwrap_or(true),
            "the client wrote to a socket it refused"
        );
    }

    #[test]
    fn a_foreign_socket_owner_is_refused_by_the_pure_decision() {
        let path = Path::new("/tmp/shards-abcdef.core.sock");
        let err = peer_decision(path, 65534, 1000).unwrap_err();
        match err {
            CoreClientError::PeerRefused {
                owner, expected, ..
            } => {
                assert_eq!(owner, 65534);
                assert_eq!(expected, 1000);
            }
            other => panic!("expected PeerRefused, got {other:?}"),
        }
        assert!(err.to_string().contains("uid 65534"), "{err}");
        assert!(peer_decision(path, 1000, 1000).is_ok());
    }

    #[test]
    fn a_socket_owned_by_another_uid_is_refused_without_hanging() {
        let fx = Fixture::new();
        fx.write_token("tok-peer");
        // Bind and drop so the filesystem entry exists but nobody answers.
        drop(fx.listener());
        let foreign = 65534;
        if std::os::unix::fs::chown(&fx.socket, Some(foreign), Some(foreign)).is_err() {
            eprintln!(
                "SKIP peer-uid refusal: cannot chown {} away from uid {} (needs root)",
                fx.socket.display(),
                rustix::process::geteuid().as_raw()
            );
            return;
        }
        let started = Instant::now();
        let err = fx.client().health().unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the refusal must not hang: {:?}",
            started.elapsed()
        );
        match err {
            CoreClientError::PeerRefused { owner, .. } => assert_eq!(owner, foreign),
            other => panic!("expected PeerRefused, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_or_rejected_token_is_typed_and_never_echoed() {
        // No socket at all means no core: that is unreachable, not a token problem.
        let absent = Fixture::new();
        assert!(
            matches!(
                absent.client().health().unwrap_err(),
                CoreClientError::Unreachable { .. }
            ),
            "a missing socket is an unreachable core, not a token problem"
        );

        // A core is listening but this vault has no token file.
        let waiting = Fixture::new();
        let _listening = waiting.listener();
        let missing = waiting.client().health().unwrap_err();
        assert!(
            matches!(missing, CoreClientError::TokenMissing { .. }),
            "expected TokenMissing, got {missing:?}"
        );

        let fx = Fixture::new();
        const SECRET: &str = "tok-secret-5f3a-do-not-leak";
        fx.write_token(SECRET);
        let request = fx.serve_once(
            "401 Unauthorized",
            r#"{"kind":"unauthorized","message":"missing or unknown token"}"#,
        );
        let err = fx.client().health().unwrap_err();
        assert!(
            matches!(err, CoreClientError::TokenRejected),
            "expected TokenRejected, got {err:?}"
        );
        assert!(
            !err.to_string().contains(SECRET),
            "the message leaked the token: {err}"
        );
        assert!(
            !format!("{err:?}").contains(SECRET),
            "the debug form leaked the token: {err:?}"
        );
        let head = recv_head(request).to_ascii_lowercase();
        assert!(
            head.contains(&format!("x-shards-token: {}", SECRET.to_ascii_lowercase())),
            "{head}"
        );
    }

    #[test]
    fn a_409_version_mismatch_carries_both_protocol_versions() {
        let fx = Fixture::new();
        fx.write_token("tok");
        let request = fx.serve_once(
            "409 Conflict",
            r#"{"kind":"version_mismatch","message":"core 0.4.0 (protocol 2), client 0.3.0 (protocol 1)","next_action":"run shards core stop, then retry","core_version":"0.4.0","core_protocol":2,"client_version":"0.3.0","client_protocol":1}"#,
        );
        let err = fx.client().health().unwrap_err();
        match err {
            CoreClientError::VersionMismatch {
                core_version,
                core_protocol,
                client_version,
                client_protocol,
            } => {
                assert_eq!(core_version, "0.4.0");
                assert_eq!(core_protocol, 2);
                assert_eq!(client_version, "0.3.0");
                assert_eq!(client_protocol, 1);
            }
            other => panic!("expected VersionMismatch, got {other:?}"),
        }
        let head = recv_head(request).to_ascii_lowercase();
        assert!(
            head.contains(&format!("x-shards-protocol: {PROTOCOL}")),
            "{head}"
        );
    }

    #[test]
    fn a_health_reply_for_another_protocol_major_or_vault_is_refused() {
        let protocol = Fixture::new();
        protocol.write_token("tok");
        let body = format!(
            r#"{{"status":"ok","version":"0.4.0","protocol":2,"vault":"{}","pid":1,"idle_exit_in":30}}"#,
            protocol.digest
        );
        let _ = protocol.serve_once("200 OK", &body);
        match protocol.client().health().unwrap_err() {
            CoreClientError::VersionMismatch {
                core_version,
                core_protocol,
                client_protocol,
                ..
            } => {
                assert_eq!(core_version, "0.4.0");
                assert_eq!(core_protocol, 2);
                assert_eq!(client_protocol, PROTOCOL);
            }
            other => panic!("expected VersionMismatch, got {other:?}"),
        }

        // A semver major mismatch is refused even at the same protocol integer.
        let major = Fixture::new();
        major.write_token("tok");
        let body = format!(
            r#"{{"status":"ok","version":"1.0.0","protocol":1,"vault":"{}","pid":1,"idle_exit_in":30}}"#,
            major.digest
        );
        let _ = major.serve_once("200 OK", &body);
        assert!(
            matches!(
                major.client().health().unwrap_err(),
                CoreClientError::VersionMismatch {
                    core_protocol: 1,
                    ..
                }
            ),
            "a semver major mismatch must be refused"
        );

        let vault = Fixture::new();
        vault.write_token("tok");
        let body = "{\"status\":\"ok\",\"version\":\"0.3.0\",\"protocol\":1,\"vault\":\"ffffffffffff\",\"pid\":1,\"idle_exit_in\":30}";
        let _ = vault.serve_once("200 OK", body);
        match vault.client().health().unwrap_err() {
            CoreClientError::VaultMismatch { expected, answered } => {
                assert_eq!(expected, vault.digest);
                assert_eq!(answered, "ffffffffffff");
            }
            other => panic!("expected VaultMismatch, got {other:?}"),
        }
    }

    #[test]
    fn a_silent_core_is_cut_off_at_the_five_second_wall_clock() {
        // No injected deadline: this is the default every consumer gets.
        let fx = Fixture::new();
        fx.write_token("tok");
        fx.hold_open();
        let started = Instant::now();
        let err = fx.client().health().unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            matches!(err, CoreClientError::Timeout { .. }),
            "expected Timeout, got {err:?}"
        );
        assert!(
            elapsed >= Duration::from_secs(4),
            "the default wall clock returned too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(8),
            "the default wall clock did not apply: {elapsed:?}"
        );
    }

    #[test]
    fn a_silent_core_hits_the_wall_clock_and_the_default_is_five_seconds() {
        assert_eq!(DEFAULT_DEADLINE, Duration::from_secs(5));
        let fx = Fixture::new();
        fx.write_token("tok");
        fx.serve_silence();
        assert_eq!(fx.client().deadline(), Duration::from_secs(5));

        let client = fx.client().with_deadline(Duration::from_millis(150));
        assert_eq!(client.deadline(), Duration::from_millis(150));
        let started = Instant::now();
        let err = client.health().unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            matches!(err, CoreClientError::Timeout { .. }),
            "expected Timeout, got {err:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(100),
            "returned too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "the injected deadline did not apply: {elapsed:?}"
        );
    }

    #[test]
    fn a_stub_core_answers_health_with_version_and_protocol() {
        let fx = Fixture::new();
        fx.write_token("tok-good");
        let body = format!(
            r#"{{"status":"ok","version":"0.3.0","protocol":1,"vault":"{}","pid":4321,"idle_exit_in":300}}"#,
            fx.digest
        );
        let request = fx.serve_once("200 OK", &body);
        let health = fx.client().health().expect("health parses");
        assert_eq!(
            health,
            Health {
                status: "ok".to_string(),
                version: "0.3.0".to_string(),
                protocol: 1,
                vault: fx.digest.clone(),
                pid: 4321,
                idle_exit_in: 300,
            }
        );
        let head = recv_head(request).to_ascii_lowercase();
        assert!(head.starts_with("get /api/health "), "{head}");
        assert!(
            head.contains(&format!("x-shards-protocol: {PROTOCOL}")),
            "{head}"
        );
        assert!(
            head.contains(&format!("x-shards-vault: {}", fx.digest)),
            "{head}"
        );
        // The client identifies itself with its own crate version, so this must not hardcode a
        // literal: a version bump is not a behaviour change and must not redden the suite.
        assert!(
            head.contains(&format!("x-shards-client: {}", env!("CARGO_PKG_VERSION"))),
            "{head}"
        );
        assert!(head.contains("x-shards-token: tok-good"), "{head}");
    }

    #[test]
    fn a_cli_call_sends_the_shape_and_the_actor_and_reads_the_rendered_bytes() {
        let fx = Fixture::new();
        fx.write_token("tok-call");
        let request = fx.serve_once(
            "200 OK",
            r#"{"value":{"tasks":[],"total":0},"list":false,"shape":"cli","stdout":"{\"tasks\":[],\"total\":0}\n","stderr":"note\n","exit":0}"#,
        );
        let reply = fx
            .client()
            .call_shaped(
                "shards_task_list",
                &serde_json::json!({"limit": 20}),
                Shape::Cli,
                Some("bob smith/ü"),
            )
            .unwrap();
        assert_eq!(reply.value, serde_json::json!({"tasks": [], "total": 0}));
        assert_eq!(
            reply.stdout.as_deref(),
            Some("{\"tasks\":[],\"total\":0}\n")
        );
        assert_eq!(reply.stderr, "note\n");
        assert_eq!(reply.exit, 0);
        let head = recv_head(request);
        let lower = head.to_ascii_lowercase();
        assert!(
            lower.starts_with("post /api/call/shards_task_list?shape=cli "),
            "{head}"
        );
        assert!(lower.contains("content-type: application/json"), "{head}");
        assert!(
            lower.contains(&format!("x-shards-vault: {}", fx.digest)),
            "{head}"
        );
        assert!(
            lower.contains(&format!("x-shards-client: {VERSION}")),
            "{head}"
        );
        assert!(lower.contains("x-shards-protocol: 1"), "{head}");
        assert!(lower.contains("x-shards-token: tok-call"), "{head}");
        assert!(
            head.contains("x-shards-actor: bob%20smith%2F%C3%BC"),
            "the actor is percent-encoded: {head}"
        );
        assert_eq!(
            decode_actor("bob%20smith%2F%C3%BC").as_deref(),
            Some("bob smith/ü")
        );
        assert_eq!(decode_actor("bad%zz"), None);
        assert_eq!(decode_actor("%FF"), None, "not UTF-8");
    }

    #[test]
    fn an_mcp_call_returns_the_value_and_a_core_without_the_cli_shape_is_refused() {
        let fx = Fixture::new();
        fx.write_token("tok");
        let request = fx.serve_once("200 OK", r#"{"value":[1,2],"list":true}"#);
        let value = fx
            .client()
            .call("shards_task_list", &serde_json::json!({}))
            .unwrap();
        assert_eq!(value, serde_json::json!([1, 2]));
        let head = recv_head(request).to_ascii_lowercase();
        assert!(
            head.starts_with("post /api/call/shards_task_list "),
            "{head}"
        );
        assert!(!head.contains("x-shards-actor"), "{head}");

        let old = Fixture::new();
        old.write_token("tok");
        let _ = old.serve_once("200 OK", r#"{"value":[],"list":true}"#);
        let err = old
            .client()
            .call_shaped("shards_task_list", &serde_json::json!({}), Shape::Cli, None)
            .unwrap_err();
        assert!(matches!(err, CoreClientError::Protocol(_)), "{err:?}");

        let err = fx
            .client()
            .call("../health", &serde_json::json!({}))
            .unwrap_err();
        assert!(matches!(err, CoreClientError::Protocol(_)), "{err:?}");
    }

    #[test]
    fn the_desktop_and_mcp_shapes_carry_their_query_actor_and_principal() {
        let fx = Fixture::new();
        fx.write_token("tok");
        let request = fx.serve_once("200 OK", r#"{"value":{"tasks":[]},"list":false}"#);
        fx.client()
            .call_shaped(
                "shards_task_list",
                &serde_json::json!({}),
                Shape::Desktop,
                None,
            )
            .unwrap();
        let head = recv_head(request).to_ascii_lowercase();
        assert!(
            head.starts_with("post /api/call/shards_task_list?shape=desktop "),
            "{head}"
        );

        let agent = Fixture::new();
        agent.write_token("tok");
        let request = agent.serve_once("200 OK", r#"{"value":{},"list":false}"#);
        agent
            .client()
            .call_as_principal(
                "shards_task_list",
                &serde_json::json!({}),
                "bot",
                r#"{"actor":"bot"}"#,
            )
            .unwrap();
        let head = recv_head(request);
        assert!(
            head.starts_with("POST /api/call/shards_task_list "),
            "{head}"
        );
        assert!(head.contains("x-shards-actor: bot\r\n"), "{head}");
        assert!(
            head.contains("x-shards-principal: %7B%22actor%22%3A%22bot%22%7D"),
            "{head}"
        );

        // A pinned TCP endpoint never carries a principal: refused before a connect.
        let tcp = CoreClient::loopback(
            "127.0.0.1",
            9,
            Some("tok".to_string()),
            PathBuf::from("/nonexistent"),
            "abc".to_string(),
        );
        let err = tcp
            .call_as_principal("shards_task_list", &serde_json::json!({}), "bot", "{}")
            .unwrap_err();
        assert!(matches!(err, CoreClientError::Protocol(_)), "{err:?}");
    }

    #[test]
    fn a_422_domain_reply_yields_the_nested_envelope_and_its_code() {
        let fx = Fixture::new();
        fx.write_token("tok");
        let inner = r#"{"kind":"not_found","message":"task not found: t-x","next_action":"check the id","task_id":"t-x"}"#;
        let body = serde_json::json!({"kind": "domain", "message": inner, "code": 3}).to_string();
        let _ = fx.serve_once("422 Unprocessable Entity", &body);
        let err = fx
            .client()
            .call_shaped(
                "shards_task_get",
                &serde_json::json!({"id": "t-x"}),
                Shape::Cli,
                None,
            )
            .unwrap_err();
        match err {
            CoreClientError::Refused {
                status,
                envelope,
                code,
            } => {
                assert_eq!(status, 422);
                assert_eq!(
                    envelope,
                    serde_json::from_str::<serde_json::Value>(inner).unwrap()
                );
                assert_eq!(code, Some(3));
            }
            other => panic!("expected Refused, got {other:?}"),
        }

        let busy = Fixture::new();
        busy.write_token("tok");
        let _ = busy.serve_once(
            "503 Service Unavailable",
            r#"{"kind":"core_busy","code":1,"message":"core has 1 call(s) in flight"}"#,
        );
        match busy
            .client()
            .call("shards_task_get", &serde_json::json!({}))
            .unwrap_err()
        {
            CoreClientError::Refused { envelope, code, .. } => {
                assert_eq!(envelope["kind"], "core_busy");
                assert_eq!(code, Some(1));
            }
            other => panic!("expected Refused, got {other:?}"),
        }

        let big = Fixture::new();
        big.write_token("tok");
        let _ = big.serve_once("413 Payload Too Large", "");
        match big
            .client()
            .call("shards_task_new", &serde_json::json!({"title": "t"}))
            .unwrap_err()
        {
            CoreClientError::Refused { envelope, code, .. } => {
                assert_eq!(envelope["kind"], "payload_too_large");
                assert_eq!(code, Some(2));
            }
            other => panic!("expected Refused, got {other:?}"),
        }
    }

    #[test]
    fn only_a_failure_before_any_byte_was_written_is_safe_to_resend() {
        let fx = Fixture::new();
        fx.write_token("tok");
        // No socket: the connect fails, nothing was sent.
        let err = fx
            .client()
            .call("shards_task_new", &serde_json::json!({}))
            .unwrap_err();
        assert!(err.before_send(), "{err:?}");
        // A core that accepted the request and went silent may have acted on it.
        fx.serve_silence();
        let err = fx
            .client()
            .with_deadline(Duration::from_millis(150))
            .call("shards_task_new", &serde_json::json!({}))
            .unwrap_err();
        assert!(matches!(err, CoreClientError::Timeout { .. }), "{err:?}");
        assert!(!err.before_send());
    }
}
