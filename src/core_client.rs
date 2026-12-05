//! Shared client for the resident core over its per-vault Unix socket.
//!
//! Phase 0 of the resident-core rollout: connect to `~/.shards/run/shards-<hash12>.core.sock`,
//! prove the peer before a token is read or sent, speak HTTP/1.1 over the socket, carry the
//! `x-shards-protocol` handshake and parse the `GET /api/health` reply. One typed error
//! ([`CoreClientError`]) covers a foreign peer, a missing or rejected token, a version mismatch
//! and the 5 s wall clock, so every later consumer maps the same outcomes the same way instead
//! of re-deriving them per surface.
//!
//! What this module deliberately does not do: it spawns no process, starts no binary and
//! switches no consumer. Demand-spawn, the singleton lock, idle exit and the `--pin` lifecycle
//! are later phases ([rollout plan]). `src/cli/forward.rs` (the opt-in `SHARDS_HOST_URL` TCP
//! client) is untouched; a later phase may fold it onto this module.
//!
//! [rollout plan]: ../docs/spec/flows/delivery/plan-resident-core-rollout.md

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::net::sockopt::socket_peercred;
use serde::Deserialize;
use sha2::Digest;

use crate::VERSION;

/// The wire protocol integer this client speaks. Additive fields and new tools do not bump it;
/// a renamed tool, a new required argument or a changed envelope does.
pub const PROTOCOL: u32 = 1;

/// A wedged core must fail a consumer instead of hanging it.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);

/// The largest reply this client will read. The core never sends more than its wire cap
/// (`crates/shards-gateway` pins the same 16 MiB above the 4 MiB document limit), so a bigger
/// body is a protocol violation rather than a payload to buffer.
const MAX_REPLY_BYTES: usize = 16 * 1024 * 1024;

/// Every failure the shared core client can report. Machines key on the variant, never the text.
#[derive(Debug, thiserror::Error)]
pub enum CoreClientError {
    /// The peer on the socket is not this uid; the client refuses before any token is read.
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
    /// No readable token file for this vault, or an empty one.
    #[error(
        "no resident core token at {}; start the core or run `shards core status`",
        path.display()
    )]
    TokenMissing { path: PathBuf },
    /// The token on disk is not a usable bearer token; its value never reaches the message.
    #[error(
        "the resident core token for this vault is malformed; restart the core to mint a new one"
    )]
    TokenInvalid,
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
    /// The socket is missing, not connectable or not readable.
    #[error("resident core at {} is unreachable: {source}", path.display())]
    Unreachable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The vault path cannot be canonicalised for the per-vault digest.
    #[error("cannot resolve vault {}: {source}", path.display())]
    VaultUnreadable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// No home directory to derive `~/.shards/run/` from.
    #[error("cannot locate the home directory for the resident core's run directory")]
    NoRunDir,
    /// The reply is not the HTTP/JSON shape the protocol promises.
    #[error("resident core sent a malformed reply: {0}")]
    Protocol(String),
    /// Any other HTTP refusal, carrying the envelope `kind` when the core sent one.
    #[error(
        "resident core returned HTTP {status}{}",
        kind.as_deref().map(|k| format!(" ({k})")).unwrap_or_default()
    )]
    Http { status: u16, kind: Option<String> },
}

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

/// The uid this process runs as — the identity every peer check compares against.
fn own_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// A client bound to one vault and its per-vault socket and token.
#[derive(Debug, Clone)]
pub struct CoreClient {
    socket: PathBuf,
    token: PathBuf,
    vault: String,
    peer_uid: u32,
    deadline: Duration,
}

impl CoreClient {
    /// Bind to `vault` under the default `~/.shards/run/` directory.
    pub fn new(vault: &Path) -> Result<Self, CoreClientError> {
        Self::in_run_dir(vault, default_run_dir()?)
    }

    /// Bind to `vault` under an explicit run directory (embedded use and tests).
    pub fn in_run_dir(vault: &Path, run_dir: PathBuf) -> Result<Self, CoreClientError> {
        let digest = vault_digest(vault)?;
        Ok(Self {
            socket: run_dir.join(format!("shards-{digest}.core.sock")),
            token: run_dir.join(format!("shards-{digest}.core.token")),
            vault: digest,
            peer_uid: own_uid(),
            deadline: DEFAULT_DEADLINE,
        })
    }

    /// Replace the wall clock. Tests inject a short one; every consumer uses the default.
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// Test-only seam: act as though this process expected another uid *on the connected peer*,
    /// so the `SO_PEERCRED` refusal is exercised without a second user. The socket-file gate
    /// still compares against the real uid, so the two gates are covered independently.
    #[cfg(test)]
    fn expecting_peer(mut self, uid: u32) -> Self {
        self.peer_uid = uid;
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
        let mut stream = self.connect()?;
        // Only now, with the peer proven to be this uid, is the token read and sent.
        let token = self.read_token()?;
        let (status, body) = self.exchange(&mut stream, &token)?;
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

    /// Refuse anything at the socket path that is not a plain Unix socket this uid owns.
    fn check_socket(&self) -> Result<(), CoreClientError> {
        let metadata = std::fs::symlink_metadata(&self.socket).map_err(|source| {
            CoreClientError::Unreachable {
                path: self.socket.clone(),
                source,
            }
        })?;
        // A symlink in the run directory would let another uid's socket answer in our name.
        if metadata.file_type().is_symlink() {
            return Err(CoreClientError::Protocol(format!(
                "{} is a symlink, not a resident core socket",
                self.socket.display()
            )));
        }
        if !metadata.file_type().is_socket() {
            return Err(CoreClientError::Protocol(format!(
                "{} is not a Unix socket",
                self.socket.display()
            )));
        }
        Ok(())
    }

    /// Gate two: the socket file itself must belong to this uid, so a socket another user
    /// placed in the run directory is refused even if the peer check could not see it.
    fn check_owner(&self) -> Result<(), CoreClientError> {
        let metadata = std::fs::symlink_metadata(&self.socket).map_err(|source| {
            CoreClientError::Unreachable {
                path: self.socket.clone(),
                source,
            }
        })?;
        let owner = metadata.uid();
        if owner != own_uid() {
            return Err(CoreClientError::PeerRefused {
                path: self.socket.clone(),
                owner,
                expected: own_uid(),
            });
        }
        Ok(())
    }

    /// Connect, then prove the peer with `SO_PEERCRED` before anything is written to it, then
    /// confirm the socket file itself belongs to this uid.
    fn connect(&self) -> Result<UnixStream, CoreClientError> {
        self.check_socket()?;
        let stream =
            UnixStream::connect(&self.socket).map_err(|source| self.connect_failure(source))?;
        self.check_peer(&stream)?;
        self.check_owner()?;
        Ok(stream)
    }

    /// The authoritative peer check: the kernel reports the uid on the other end of this
    /// connection, so a socket swapped between the stat and the connect cannot slip through.
    fn check_peer(&self, stream: &UnixStream) -> Result<(), CoreClientError> {
        let credentials = socket_peercred(stream).map_err(|errno| {
            self.io_failure(
                "peer credentials",
                std::io::Error::from_raw_os_error(errno.raw_os_error()),
            )
        })?;
        let owner = credentials.uid.as_raw();
        if owner != self.peer_uid {
            return Err(CoreClientError::PeerRefused {
                path: self.socket.clone(),
                owner,
                expected: self.peer_uid,
            });
        }
        Ok(())
    }

    /// A socket this uid owns but cannot write to is a permissions problem, not a foreign peer.
    fn connect_failure(&self, source: std::io::Error) -> CoreClientError {
        if source.kind() == std::io::ErrorKind::PermissionDenied {
            if let Ok(metadata) = std::fs::symlink_metadata(&self.socket) {
                let owner = metadata.uid();
                if owner != own_uid() {
                    return CoreClientError::PeerRefused {
                        path: self.socket.clone(),
                        owner,
                        expected: own_uid(),
                    };
                }
            }
        }
        CoreClientError::Unreachable {
            path: self.socket.clone(),
            source,
        }
    }

    /// Read the per-vault token. Its value never enters an error message.
    fn read_token(&self) -> Result<String, CoreClientError> {
        let text =
            std::fs::read_to_string(&self.token).map_err(|_| CoreClientError::TokenMissing {
                path: self.token.clone(),
            })?;
        let token = text.trim();
        if token.is_empty() {
            return Err(CoreClientError::TokenMissing {
                path: self.token.clone(),
            });
        }
        // Printable ASCII only: a control character could inject a header into the request.
        if !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err(CoreClientError::TokenInvalid);
        }
        Ok(token.to_string())
    }

    /// One bounded `GET /api/health` over the socket, returning the status and body bytes.
    fn exchange(
        &self,
        stream: &mut UnixStream,
        token: &str,
    ) -> Result<(u16, Vec<u8>), CoreClientError> {
        let started = Instant::now();
        // One timeout, set while the peer is still open: macOS rejects a later `SO_RCVTIMEO`
        // once the peer has closed, so the option is never re-written mid-reply. The wall clock
        // is then checked at each stage boundary.
        stream
            .set_read_timeout(Some(self.deadline))
            .and_then(|()| stream.set_write_timeout(Some(self.deadline)))
            .map_err(|source| self.io_failure("socket timeout", source))?;

        let request = format!(
            "GET /api/health HTTP/1.1\r\n\
             host: localhost\r\n\
             x-shards-protocol: {PROTOCOL}\r\n\
             x-shards-client: {VERSION}\r\n\
             x-shards-vault: {}\r\n\
             x-shards-token: {token}\r\n\
             connection: close\r\n\
             \r\n",
            self.vault
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|source| self.io_failure("write", source))?;
        self.read_reply(stream, started)
    }

    /// HTTP/1.1 status line, headers and a body capped at [`MAX_REPLY_BYTES`].
    fn read_reply(
        &self,
        stream: &mut UnixStream,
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

    /// Fail when the one wall clock has run out between reads. The socket option is not
    /// re-written here: macOS rejects a later `SO_RCVTIMEO` once the peer has closed, and the
    /// option set before the send already bounds each individual read.
    fn ensure_time_left(&self, started: Instant) -> Result<(), CoreClientError> {
        if started.elapsed() >= self.deadline {
            return Err(CoreClientError::Timeout {
                deadline: self.deadline,
            });
        }
        Ok(())
    }

    /// Map an IO failure onto the wall clock or an unreachable socket, naming the stage.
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
            },
        }
    }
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
    let mut hasher = sha2::Sha256::new();
    hasher.update(canonical.as_os_str().as_bytes());
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(hex.chars().take(12).collect())
}

/// `~/.shards/run/`, where the core keeps its socket and token.
pub fn default_run_dir() -> Result<PathBuf, CoreClientError> {
    dirs::home_dir()
        .map(|home| home.join(".shards").join("run"))
        .ok_or(CoreClientError::NoRunDir)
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
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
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

        fn listener(&self) -> UnixListener {
            UnixListener::bind(&self.socket).unwrap()
        }

        /// Serve exactly one request, then return the request head to the test.
        fn serve_once(&self, status: &str, body: &str) -> Receiver<String> {
            let listener = self.listener();
            let status = status.to_string();
            let body = body.to_string();
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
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

        /// Accept one connection and hold it open without answering.
        fn serve_silence(&self) {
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
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.trim().is_empty() {
                break;
            }
            head.push_str(&line);
        }
        head
    }

    fn recv_head(rx: &Receiver<String>) -> String {
        rx.recv_timeout(Duration::from_secs(2))
            .expect("the client sent a request")
    }

    /// True when the served connection carried no request at all: the client refused to write.
    fn head_is_empty(rx: &Receiver<String>) -> bool {
        rx.recv_timeout(Duration::from_secs(2))
            .map(|head| head.is_empty())
            .unwrap_or(true)
    }

    #[test]
    fn a_socket_owned_by_another_uid_is_refused_before_any_token_is_sent() {
        let fx = Fixture::new();
        fx.write_token("tok-peer-do-not-send");
        let request = fx.serve_once("200 OK", "{}");
        let started = Instant::now();
        let err = fx
            .client()
            .expecting_peer(own_uid() + 1)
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
            head_is_empty(&request),
            "the client wrote to a socket it refused"
        );
    }

    #[test]
    fn a_socket_another_uid_owns_on_disk_is_named_in_the_refusal() {
        let fx = Fixture::new();
        fx.write_token("tok-peer");
        let listener = fx.listener();
        std::fs::set_permissions(&fx.socket, std::fs::Permissions::from_mode(0o777)).unwrap();
        let foreign = 65534;
        if std::os::unix::fs::chown(&fx.socket, Some(foreign), Some(foreign)).is_err() {
            eprintln!(
                "SKIP: cannot chown {} to uid {foreign} without root; covering the peer check \
                 with the injected-uid test instead",
                fx.socket.display()
            );
            return;
        }
        let err = fx.client().health().unwrap_err();
        drop(listener);
        assert!(
            matches!(err, CoreClientError::PeerRefused { owner, .. } if owner == foreign),
            "expected PeerRefused for uid {foreign}, got {err:?}"
        );
    }

    #[test]
    fn a_socket_this_uid_cannot_write_to_is_unreachable_not_peer_refused() {
        let fx = Fixture::new();
        fx.write_token("tok");
        let listener = fx.listener();
        std::fs::set_permissions(&fx.socket, std::fs::Permissions::from_mode(0o000)).unwrap();
        let err = fx.client().health().unwrap_err();
        drop(listener);
        assert!(
            matches!(
                err,
                CoreClientError::Unreachable { ref source, .. }
                    if source.kind() == std::io::ErrorKind::PermissionDenied
            ),
            "expected Unreachable(PermissionDenied), got {err:?}"
        );
    }

    #[test]
    fn a_missing_or_rejected_token_is_typed_and_never_echoed() {
        // No socket at all means no core, which is unreachable rather than unauthorised.
        let absent = Fixture::new();
        assert!(
            matches!(
                absent.client().health().unwrap_err(),
                CoreClientError::Unreachable { .. }
            ),
            "a missing socket is an unreachable core, not a token problem"
        );

        let waiting = Fixture::new();
        let _listening = waiting.listener();
        let missing = waiting.client().health().unwrap_err();
        assert!(
            matches!(missing, CoreClientError::TokenMissing { .. }),
            "expected TokenMissing, got {missing:?}"
        );

        let fx = Fixture::new();

        const SECRET: &str =
            "v1.deadbeefcafe.5f3a9c0d1e2b3a4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4";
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
        let head = recv_head(&request).to_ascii_lowercase();
        assert!(
            head.contains(&format!("x-shards-token: {}", SECRET.to_ascii_lowercase())),
            "the request did not carry the token: {head}"
        );
    }

    #[test]
    fn a_malformed_token_file_is_typed_and_never_echoed() {
        let fx = Fixture::new();
        let _listening = fx.listener();
        fx.write_token("   \n");
        assert!(
            matches!(
                fx.client().health().unwrap_err(),
                CoreClientError::TokenMissing { .. }
            ),
            "an empty token file is a missing token"
        );
        const BAD: &str = "tok-injected\r\nx-shards-token: forged";
        fx.write_token(BAD);
        let err = fx.client().health().unwrap_err();
        assert!(
            matches!(err, CoreClientError::TokenInvalid),
            "expected TokenInvalid, got {err:?}"
        );
        assert!(
            !err.to_string().contains("tok-injected"),
            "the message leaked the token: {err}"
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
        let head = recv_head(&request).to_ascii_lowercase();
        assert!(
            head.contains(&format!("x-shards-protocol: {PROTOCOL}")),
            "the handshake header is missing: {head}"
        );
    }

    #[test]
    fn a_healthy_core_on_another_protocol_major_or_vault_is_refused() {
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
        let body = format!(
            r#"{{"status":"ok","version":"{}","protocol":1,"vault":"ffffffffffff","pid":1,"idle_exit_in":30}}"#,
            env!("CARGO_PKG_VERSION")
        );
        let _ = vault.serve_once("200 OK", &body);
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
        assert_eq!(DEFAULT_DEADLINE, Duration::from_secs(5));
        let fx = Fixture::new();
        fx.write_token("tok");
        fx.serve_silence();
        assert_eq!(fx.client().deadline(), Duration::from_secs(5));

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
    fn an_injected_deadline_is_honoured() {
        let fx = Fixture::new();
        fx.write_token("tok");
        fx.serve_silence();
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
            elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(2),
            "the injected deadline did not apply: {elapsed:?}"
        );
    }

    #[test]
    fn a_stub_core_answers_health_with_version_and_protocol() {
        let fx = Fixture::new();
        fx.write_token("tok-good");
        let body = format!(
            r#"{{"status":"ok","version":"{}","protocol":1,"vault":"{}","pid":4321,"idle_exit_in":300}}"#,
            env!("CARGO_PKG_VERSION"),
            fx.digest
        );
        let request = fx.serve_once("200 OK", &body);
        let health = fx.client().health().expect("health parses");
        assert_eq!(
            health,
            Health {
                status: "ok".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                protocol: 1,
                vault: fx.digest.clone(),
                pid: 4321,
                idle_exit_in: 300,
            }
        );
        let head = recv_head(&request).to_ascii_lowercase();
        assert!(head.starts_with("get /api/health "), "{head}");
        assert!(
            head.contains(&format!("x-shards-protocol: {PROTOCOL}")),
            "{head}"
        );
        assert!(
            head.contains(&format!("x-shards-vault: {}", fx.digest)),
            "{head}"
        );
        assert!(
            head.contains(&format!("x-shards-client: {}", env!("CARGO_PKG_VERSION"))),
            "{head}"
        );
        assert!(head.contains("x-shards-token: tok-good"), "{head}");
    }
}
