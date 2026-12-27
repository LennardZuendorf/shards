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

pub mod ui;

pub mod text_frame;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::mcp::ToolProfile;
use crate::VERSION;

/// The wire protocol integer this client speaks. Additive fields do not bump it.
pub const PROTOCOL: u32 = 2;

pub const MCP_PROFILE_HEADER: &str = "x-shards-mcp-profile";
pub const MCP_NAME_HEADER: &str = "x-shards-mcp-client";

pub fn input_capability(tool: &str, key: &str) -> String {
    format!("{tool}.input.{key}")
}

fn profile_header(profile: ToolProfile) -> String {
    let name = match profile {
        ToolProfile::All => "all",
        ToolProfile::Memory => "memory",
    };
    format!("{MCP_PROFILE_HEADER}: {name}\r\n")
}

/// The header naming the acting identity of a `shape=cli` call, percent-encoded.
pub const ACTOR_HEADER: &str = "x-shards-actor";

/// The header carrying a gateway-resolved principal (`Principal::to_wire`), percent-encoded.
/// The core admits it only on its loopback listener, from a request bearing the network token.
pub const PRINCIPAL_HEADER: &str = "x-shards-principal";

/// A wedged core must fail a consumer instead of hanging it.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);

/// A legal 4 MiB record can expand sixfold in JSON. CLI machine output then quotes that
/// JSON once inside its stdout field. Leave room for metadata while bounding every reply.
pub const MAX_REPLY_BYTES: usize = 32 * 1024 * 1024;

/// The daemon's refusal when it had no free slot. Nothing was started, so sending the call
/// again is safe, mutations included.
pub const OVERLOADED: &str = "daemon is busy with other operations; nothing was started, try again";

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
        "no resident core token at {}; start the core or run `shards daemon status`",
        path.display()
    )]
    TokenMissing { path: PathBuf },
    /// The core answered 401: the token is unknown or belongs to another vault.
    #[error("resident core rejected the token for this vault; restart the core to mint a new one")]
    TokenRejected,
    /// The core and the client disagree on the protocol integer or the semver major.
    #[error(
        "resident core version mismatch: core {core_version} (protocol {core_protocol}), \
         client {client_version} (protocol {client_protocol}); run `shards daemon stop`, then retry"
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
        "resident core did not answer within {deadline:?}; run `shards daemon stop`, then retry"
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
    /// The peer is reachable, but has a different effective configuration or management state.
    #[error("{0}")]
    Binding(String),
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

    /// An admitted write may already have landed when its reply is lost or unreadable.
    pub fn uncertain_reply(&self) -> bool {
        matches!(
            self,
            Self::Timeout { .. }
                | Self::Unreachable { sent: true, .. }
                | Self::Protocol(_)
                | Self::Http {
                    status: 500..=599,
                    ..
                }
        )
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
trait Duplex: Read + Write + Send {}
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
    #[serde(default)]
    pub config_path: Option<PathBuf>,
    #[serde(default)]
    pub binding_id: Option<String>,
    #[serde(default)]
    pub instance_id: Option<String>,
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
    ui_session: Option<Secret>,
    binding: std::sync::Arc<std::sync::OnceLock<String>>,
    instance: std::sync::Arc<std::sync::OnceLock<String>>,
    vault: String,
    /// The uid a socket must belong to. Only tests move it, to prove the refusal without root.
    peer_uid: u32,
    deadline: Duration,
}

impl CoreClient {
    /// Bind to `vault` under the default `~/.shards/run/` directory.
    pub fn new(vault: &Path) -> Result<Self, CoreClientError> {
        let run = default_run_dir();
        if !run.is_absolute() {
            return Err(CoreClientError::Protocol(
                "cannot resolve the daemon OS account home".to_string(),
            ));
        }
        let mut client = Self::in_run_dir(vault, run)?;
        let canonical = canonical_vault(vault)?;
        let dir = crate::core_spawn::state_dir(&canonical).ok_or_else(|| {
            CoreClientError::Protocol("unavailable daemon runtime directory".into())
        })?;
        crate::core_spawn::verify_state_path(&dir, false)
            .map_err(|error| CoreClientError::Protocol(error.to_string()))?;
        if let Some(socket) = std::env::var_os("SHARDS_CORE_SOCKET").filter(|p| !p.is_empty()) {
            client.socket = PathBuf::from(socket);
        }
        let manifest = dir.join("core.json");
        match std::fs::read(&manifest) {
            Ok(raw) => {
                let info: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| {
                    CoreClientError::Protocol(format!(
                        "invalid daemon manifest {}: {e}",
                        manifest.display()
                    ))
                })?;
                if info["vault"].as_str().map(Path::new) != Some(canonical.as_path()) {
                    return Err(CoreClientError::Protocol(
                        "daemon manifest identifies a different vault".into(),
                    ));
                }
                if let Some(path) = info["socket"].as_str() {
                    client.socket = PathBuf::from(path);
                } else if let Some(url) = info["listener"].as_str() {
                    let (host, port) = crate::core_connection::parse_url(url).ok_or_else(|| {
                        CoreClientError::Protocol(
                            "daemon manifest has a non-loopback listener".into(),
                        )
                    })?;
                    return Ok(Self::loopback(
                        &host,
                        port,
                        None,
                        dir.join("core.http-token"),
                        client.vault,
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(CoreClientError::Protocol(format!(
                    "read daemon manifest {}: {error}",
                    manifest.display()
                )))
            }
        }
        Ok(client)
    }

    /// Bind to `vault` under an explicit run directory (embedded use and tests).
    pub fn in_run_dir(vault: &Path, run_dir: PathBuf) -> Result<Self, CoreClientError> {
        let digest = vault_digest(vault)?;
        Ok(Self {
            socket: run_dir.join(format!("shards-{digest}.core.sock")),
            token: run_dir.join(format!("shards-{digest}.core.token")),
            tcp: None,
            inline_token: None,
            ui_session: None,
            binding: Default::default(),
            instance: Default::default(),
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
            ui_session: None,
            binding: Default::default(),
            instance: Default::default(),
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

    /// Verify that joining a warm daemon cannot switch the caller's effective configuration.
    pub fn health_for_config(&self, config: &Path) -> Result<Health, CoreClientError> {
        let health = self.health()?;
        self.check_config(&health, config)?;
        Ok(health)
    }

    /// Pin authority from the caller's effective roots, including explicit vault overrides.
    pub fn health_for_binding(
        &self,
        config: &Path,
        vault: &Path,
    ) -> Result<Health, CoreClientError> {
        let health = self.health_for_config(config)?;
        let source = health.config_path.as_deref().ok_or_else(|| {
            CoreClientError::Protocol("missing daemon configuration source".into())
        })?;
        let cfg = crate::config::load_config(Some(source), Some(vault))
            .map_err(|error| CoreClientError::Protocol(error.to_string()))?;
        let authority = cfg.binding_id(source);
        if health
            .binding_id
            .as_ref()
            .is_some_and(|id| id != &authority)
            || self.binding.get_or_init(|| authority.clone()) != &authority
        {
            return Err(CoreClientError::Binding("daemon configuration mismatch: effective vault roots or authority differ; rebind before continuing".into()));
        }
        if let Some(id) = &health.instance_id {
            if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(CoreClientError::Protocol(
                    "invalid daemon instance id".into(),
                ));
            }
            if self.instance.get_or_init(|| id.clone()) != id {
                return Err(CoreClientError::Binding(
                    "daemon restarted; reconnect to the current binding".into(),
                ));
            }
        }
        Ok(health)
    }

    fn check_config(&self, health: &Health, config: &Path) -> Result<(), CoreClientError> {
        let expected = std::fs::canonicalize(config).map_err(|error| {
            CoreClientError::Protocol(format!("resolve config {}: {error}", config.display()))
        })?;
        if health.config_path.as_ref() != Some(&expected) {
            return Err(CoreClientError::Binding(format!(
                "daemon configuration mismatch for this vault (expected {}); check --config or stop the running daemon",
                expected.display()
            )));
        }
        Ok(())
    }

    /// The stable local management path verifies the destination even after a binary upgrade.
    pub(crate) fn management_health(&self, config: &Path) -> Result<Health, CoreClientError> {
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let token = self.read_token()?;
        let (mut status, mut body) = self.send("GET", "/api/daemon/status", &token, "", &[])?;
        if status == 404 {
            (status, body) = self.send("GET", "/api/health?management=1", &token, "", &[])?;
        }
        if status != 200 {
            return Err(CoreClientError::Http {
                status,
                kind: body_kind(&body),
            });
        }
        let health: Health =
            serde_json::from_slice(&body).map_err(|e| CoreClientError::Protocol(e.to_string()))?;
        if health.vault != self.vault {
            return Err(CoreClientError::Protocol(
                "management endpoint serves another vault".into(),
            ));
        }
        self.check_config(&health, config)?;
        Ok(health)
    }

    /// Manage the already discovered local service. A management request is never replayed.
    pub(crate) fn set_running(&self, keep: bool, pid: u32) -> Result<(), CoreClientError> {
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let token = self.read_token()?;
        let path = if keep {
            "/api/keep-alive"
        } else {
            "/api/shutdown"
        };
        let (status, body) = self.send(
            "POST",
            path,
            &token,
            &format!("content-type: application/json\r\nx-shards-expected-pid: {pid}\r\n"),
            b"{}",
        )?;
        // Both a busy and a draining core answer `core_busy`; only the message tells them apart.
        let refusal: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        if status == 503 && (refusal["kind"] == "core_busy" || refusal["reason"] == "busy") {
            if refusal["message"] == "daemon is shutting down" {
                return Err(CoreClientError::Protocol("daemon is shutting down".into()));
            }
            return Err(CoreClientError::Binding(
                "daemon is busy; wait for its active operations before stopping it".into(),
            ));
        }
        if status != 200 {
            return Err(CoreClientError::Http {
                status,
                kind: body_kind(&body),
            });
        }
        Ok(())
    }

    /// `GET /api/health`, parsed and checked against this client's protocol and vault.
    pub fn health(&self) -> Result<Health, CoreClientError> {
        // The socket gate runs before the token is read: a socket this process does not own is
        // refused without the secret ever being loaded, and a missing socket reports the more
        // actionable `Unreachable` rather than a token problem.
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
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

    pub fn with_ui_session(mut self, token: &str) -> Self {
        self.ui_session = Some(Secret(token.to_owned()));
        self
    }

    pub fn capabilities(&self) -> Result<BTreeSet<String>, CoreClientError> {
        self.discover("")
    }

    pub fn capabilities_for_cli(&self) -> Result<BTreeSet<String>, CoreClientError> {
        self.discover("x-shards-surface: cli\r\n")
    }

    pub fn mcp_capabilities(
        &self,
        profile: ToolProfile,
    ) -> Result<BTreeSet<String>, CoreClientError> {
        self.discover(&profile_header(profile))
    }

    fn discover(&self, headers: &str) -> Result<BTreeSet<String>, CoreClientError> {
        #[derive(Deserialize)]
        struct Discovery {
            capabilities: BTreeSet<String>,
        }
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let (status, body) = self.send(
            "GET",
            "/api/capabilities",
            &self.read_token()?,
            headers,
            &[],
        )?;
        match status {
            200 => serde_json::from_slice::<Discovery>(&body)
                .map(|d| d.capabilities)
                .map_err(|e| {
                    CoreClientError::Protocol(format!("invalid daemon capability list: {e}"))
                }),
            401 => Err(CoreClientError::TokenRejected),
            404 => Err(CoreClientError::Protocol(
                "daemon lacks required capability discovery".into(),
            )),
            _ => Err(refusal(status, &body)),
        }
    }

    pub fn call_mcp(
        &self,
        tool: &str,
        args: &serde_json::Value,
        actor: Option<&str>,
        profile: ToolProfile,
        client_name: Option<&str>,
    ) -> Result<CallReply, CoreClientError> {
        let mut headers = profile_header(profile);
        if let Some(name) = client_name {
            headers.push_str(&format!("{MCP_NAME_HEADER}: {}\r\n", encode_actor(name)));
        }
        self.call_with_headers(tool, args, Shape::Mcp, actor, headers, true)
    }

    /// An agent-MCP call restricted to `principal` (its wire form), acting as `actor`. Only a
    /// loopback listener client may send it, and the call never becomes a job: the network
    /// token does not authorize job polls, so the reply arrives on this connection.
    pub fn call_as_principal(
        &self,
        tool: &str,
        args: &serde_json::Value,
        actor: &str,
        principal: &str,
    ) -> Result<CallReply, CoreClientError> {
        if self.tcp.is_none() {
            return Err(CoreClientError::Protocol(
                "a principal travels only over the loopback listener".into(),
            ));
        }
        let headers = format!(
            "{}{PRINCIPAL_HEADER}: {}\r\n",
            profile_header(ToolProfile::All),
            encode_actor(principal)
        );
        self.call_with_headers(tool, args, Shape::Mcp, Some(actor), headers, false)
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

    /// `POST /api/call/{tool}` in either shape. `actor` is the acting identity of a
    /// `shape=cli` call: the core runs the verb as it, never as the identity it was spawned with.
    pub fn call_shaped(
        &self,
        tool: &str,
        args: &serde_json::Value,
        shape: Shape,
        actor: Option<&str>,
    ) -> Result<CallReply, CoreClientError> {
        self.call_with_headers(tool, args, shape, actor, String::new(), true)
    }

    fn call_with_headers(
        &self,
        tool: &str,
        args: &serde_json::Value,
        shape: Shape,
        actor: Option<&str>,
        mut extra: String,
        jobs: bool,
    ) -> Result<CallReply, CoreClientError> {
        if !(shape == Shape::Cli && tool == "cli.v1")
            && (tool.is_empty() || !tool.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        {
            return Err(CoreClientError::Protocol(format!(
                "not a tool name: '{tool}'"
            )));
        }
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let token = self.read_token()?;
        let json = text_frame::bounded_json(args).map_err(|error| {
            CoreClientError::Protocol(format!("arguments do not serialise: {error}"))
        })?;
        if jobs {
            extra.push_str("x-shards-jobs: 1\r\n");
        }
        let mut path = format!("/api/call/{tool}");
        let body = if let Some(body) = json {
            extra.push_str("content-type: application/json\r\n");
            body
        } else {
            let frame_error = |message: String| CoreClientError::Refused {
                status: 413,
                code: Some(2),
                envelope: serde_json::json!({"kind":"payload_too_large","code":2,"message":message}),
            };
            if shape != Shape::Cli || tool != crate::cli::daemon_request::CAPABILITY {
                return Err(frame_error(
                    "request body exceeds the 16 MiB wire limit".into(),
                ));
            }
            if !self
                .capabilities_for_cli()?
                .contains(crate::cli::daemon_capabilities::TEXT_FRAME)
            {
                return Err(frame_error(
                    "daemon lacks the bounded CLI text transfer capability".into(),
                ));
            }
            extra.push_str(&format!("content-type: {}\r\n", text_frame::MIME));
            text_frame::encode(args).map_err(frame_error)?
        };
        if shape == Shape::Cli {
            path.push_str("?shape=cli");
            extra.push_str("x-shards-surface: cli\r\n");
        }
        if let Some(actor) = actor {
            extra.push_str(&format!("{ACTOR_HEADER}: {}\r\n", encode_actor(actor)));
        }
        let (status, reply) = self.send("POST", &path, &token, &extra, &body)?;
        let (status, reply) = if status == 202 {
            self.wait_for_job(tool, &token, &extra, &reply)?
        } else {
            (status, reply)
        };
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
                let (stdout, stderr, exit) = if shape == Shape::Cli {
                    let stdout = value.get("stdout").and_then(|v| v.as_str());
                    let stderr = value.get("stderr").and_then(|v| v.as_str());
                    let exit = value
                        .get("exit")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| u8::try_from(n).ok());
                    let (Some(stdout), Some(stderr), Some(exit)) = (stdout, stderr, exit) else {
                        return Err(CoreClientError::Protocol(
                            "invalid CLI output streams or exit status".into(),
                        ));
                    };
                    (Some(stdout.to_owned()), stderr.to_owned(), i32::from(exit))
                } else {
                    (None, String::new(), 0)
                };
                Ok(CallReply {
                    value: result.clone(),
                    list: value
                        .get("list")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    stdout,
                    stderr,
                    exit,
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

    /// Once the daemon accepts a job, only status reads may be retried. A client cannot
    /// infer from a failed poll whether a write landed.
    fn wait_for_job(
        &self,
        tool: &str,
        token: &str,
        headers: &str,
        admission: &[u8],
    ) -> Result<(u16, Vec<u8>), CoreClientError> {
        let response = serde_json::from_slice::<serde_json::Value>(admission).ok();
        let mutation = response
            .as_ref()
            .and_then(|v| v.get("mutation"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let unavailable = || {
            if mutation {
                CoreClientError::Refused {
                    status: 504,
                    code: Some(1),
                    envelope: serde_json::json!({"kind":"outcome_unknown","code":1,"message":"the admitted job result is unavailable; re-read the vault before retrying"}),
                }
            } else {
                CoreClientError::Protocol("the admitted read result is unavailable".into())
            }
        };
        let response = response.ok_or_else(unavailable)?;
        let handle = response
            .get("job")
            .and_then(|v| v.as_str())
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(unavailable)?;
        let path = format!("/api/jobs/{tool}/{handle}");
        let mut delay = Duration::from_millis(20);
        loop {
            let poll = || self.send("GET", &path, token, headers, &[]);
            let (status, reply) = poll().or_else(|_| poll()).map_err(|_| unavailable())?;
            match status {
                202 => {
                    let result: serde_json::Value =
                        serde_json::from_slice(&reply).map_err(|_| unavailable())?;
                    if result.get("job").and_then(|v| v.as_str()) != Some(handle) {
                        return Err(unavailable());
                    }
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_millis(250));
                }
                503 if body_kind(&reply).as_deref() == Some("core_busy") => {
                    return Err(unavailable())
                }
                401 | 403 | 404 | 409
                    if !matches!(
                        body_kind(&reply).as_deref(),
                        Some("claim_conflict" | "lock_conflict" | "blocked")
                    ) =>
                {
                    return Err(unavailable())
                }
                _ => return Ok((status, reply)),
            }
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
        let mut stream = self.open_request(method, path, token, extra_headers, body)?;
        self.read_reply(&mut *stream, started)
    }

    fn binding_header(&self) -> String {
        let mut headers = String::new();
        if let Some(binding) = self.binding.get() {
            headers.push_str(&format!("x-shards-binding: {binding}\r\n"));
        }
        if let Some(instance) = self.instance.get() {
            headers.push_str(&format!("x-shards-instance: {instance}\r\n"));
        }
        headers
    }

    fn open_request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        extra_headers: &str,
        body: &[u8],
    ) -> Result<Box<dyn Duplex>, CoreClientError> {
        let mut stream = self.connect()?;
        // The loopback TCP guard admits exactly `x-shards-client: 1`; the socket has no guard
        // and takes the client version, which a 409 names back.
        let ui_header = match &self.ui_session {
            Some(Secret(token))
                if !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                format!("x-shards-ui-session: {token}\r\n")
            }
            Some(_) => return Err(CoreClientError::Protocol("invalid UI session token".into())),
            None => String::new(),
        };
        let length = if method == "GET" {
            String::new()
        } else {
            format!("content-length: {}\r\n", body.len())
        };
        let version = if path == "/api/health?management=1" {
            String::new()
        } else {
            format!("x-shards-protocol: {PROTOCOL}\r\nx-shards-version: {VERSION}\r\n")
        };
        let binding_header = self.binding_header();
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\n\
             host: localhost\r\n\
             {version}\
             x-shards-client: 1\r\n\
             x-shards-vault: {}\r\n\
             x-shards-token: {token}\r\n\
             {binding_header}{ui_header}{extra_headers}{length}\
             connection: close\r\n\
             \r\n",
            self.vault
        )
        .into_bytes();
        request.extend_from_slice(body);
        stream
            .write_all(&request)
            .map_err(|source| self.io_failure("write", source))?;
        Ok(stream)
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

/// The open response socket keeps one MCP session registered. Dropping it releases the lease.
pub struct CoreLease {
    _stream: Box<dyn Duplex>,
}

impl CoreClient {
    pub fn lease(&self) -> Result<CoreLease, CoreClientError> {
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let started = Instant::now();
        let token = self.read_token()?;
        let mut stream = self.open_request(
            "GET",
            "/api/lease",
            &token,
            "accept: text/event-stream\r\n",
            &[],
        )?;
        let mut headers = BufReader::new((&mut stream).take(16 * 1024));
        let mut line = String::new();
        headers
            .read_line(&mut line)
            .map_err(|e| self.io_failure("lease status", e))?;
        let status = line
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<u16>().ok());
        match status {
            Some(200) => {}
            Some(status) => return Err(CoreClientError::Http { status, kind: None }),
            None => return Err(CoreClientError::Protocol("invalid lease response".into())),
        }
        let mut events = false;
        loop {
            self.ensure_time_left(started)?;
            line.clear();
            if headers
                .read_line(&mut line)
                .map_err(|e| self.io_failure("lease headers", e))?
                == 0
            {
                return Err(CoreClientError::Protocol("incomplete lease headers".into()));
            }
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-type") {
                    events = value.split(';').next().is_some_and(|media| {
                        media.trim().eq_ignore_ascii_case("text/event-stream")
                    });
                }
            }
        }
        if !events {
            return Err(CoreClientError::Protocol(
                "lease did not return an event stream".into(),
            ));
        }
        Ok(CoreLease { _stream: stream })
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
        && matches!(
            value.get("kind").and_then(serde_json::Value::as_str),
            Some("version_mismatch" | "protocol_mismatch" | "core_version_mismatch")
        )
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
            | "claim_conflict"
            | "lock_conflict"
            | "blocked"
            | "rate_limited"
            | "core_busy"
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

/// Resolve an absent vault through its nearest existing ancestor. Inspecting its
/// status must not create it, and its identity survives a later first write.
pub(crate) fn canonical_vault(vault: &Path) -> Result<PathBuf, CoreClientError> {
    let path = std::path::absolute(vault).map_err(|source| CoreClientError::VaultUnreadable {
        path: vault.to_owned(),
        source,
    })?;
    match std::fs::canonicalize(&path) {
        Ok(resolved) => Ok(resolved),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(crate::storage::realpath(&path))
        }
        Err(source) => Err(CoreClientError::VaultUnreadable { path, source }),
    }
}

/// The first 12 hex characters of SHA-256 over the canonical vault path.
pub fn vault_digest(vault: &Path) -> Result<String, CoreClientError> {
    let canonical = canonical_vault(vault)?;
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_os_str().as_bytes());
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(hex.chars().take(12).collect())
}

/// OS account home of the effective uid. Login shells, GUI applications and agent
/// launchers can have different HOME or XDG_RUNTIME_DIR values.
fn account_home() -> Option<PathBuf> {
    let uid = rustix::process::geteuid().as_raw().to_string();
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("/usr/bin/dscacheutil")
        .args(["-q", "user", "-a", "uid", &uid])
        .output()
        .ok()?;
    #[cfg(not(target_os = "macos"))]
    let output = std::process::Command::new("/usr/bin/getent")
        .args(["passwd", &uid])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let record = std::str::from_utf8(&output.stdout).ok()?;
    #[cfg(target_os = "macos")]
    let home = record.lines().find_map(|line| line.strip_prefix("dir: "))?;
    #[cfg(not(target_os = "macos"))]
    let home = record.trim_end().split(':').nth(5)?;
    let path = PathBuf::from(home);
    path.is_absolute().then_some(path)
}

/// Private rendezvous shared by all launchers of the same uid.
pub fn default_run_dir() -> PathBuf {
    static RUN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    RUN.get_or_init(|| {
        account_home()
            .map(|home| home.join(".shards").join("run"))
            .unwrap_or_default()
    })
    .clone()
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
            r#"{"kind":"version_mismatch","message":"core 0.4.0 (protocol 2), client 0.3.0 (protocol 1)","next_action":"run shards daemon stop, then retry","core_version":"0.4.0","core_protocol":2,"client_version":"0.3.0","client_protocol":1}"#,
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
            r#"{{"status":"ok","version":"0.4.0","protocol":3,"vault":"{}","pid":1,"idle_exit_in":30}}"#,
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
                assert_eq!(core_protocol, 3);
                assert_eq!(client_protocol, PROTOCOL);
            }
            other => panic!("expected VersionMismatch, got {other:?}"),
        }

        // A semver major mismatch is refused even at the same protocol integer.
        let major = Fixture::new();
        major.write_token("tok");
        let body = format!(
            r#"{{"status":"ok","version":"1.0.0","protocol":{PROTOCOL},"vault":"{}","pid":1,"idle_exit_in":30}}"#,
            major.digest
        );
        let _ = major.serve_once("200 OK", &body);
        assert!(
            matches!(
                major.client().health().unwrap_err(),
                CoreClientError::VersionMismatch {
                    core_protocol: PROTOCOL,
                    ..
                }
            ),
            "a semver major mismatch must be refused"
        );

        let vault = Fixture::new();
        vault.write_token("tok");
        let body = "{\"status\":\"ok\",\"version\":\"0.3.0\",\"protocol\":2,\"vault\":\"ffffffffffff\",\"pid\":1,\"idle_exit_in\":30}";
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
    fn discovery_requires_a_well_formed_list_and_keeps_auth_refusals() {
        for (status, body, expected) in [
            (
                "200 OK",
                r#"{"capabilities":["future.addition","shards_task_list"]}"#,
                "allowed",
            ),
            (
                "200 OK",
                r#"{"capabilities":"shards_task_list"}"#,
                "protocol",
            ),
            ("404 Not Found", "{}", "protocol"),
            ("401 Unauthorized", "{}", "auth"),
        ] {
            let fx = Fixture::new();
            fx.write_token("tok");
            let request = fx.serve_once(status, body);
            match fx.client().mcp_capabilities(ToolProfile::Memory) {
                Ok(list) => {
                    assert_eq!(expected, "allowed");
                    assert!(list.contains("future.addition"));
                }
                Err(CoreClientError::Protocol(_)) => assert_eq!(expected, "protocol"),
                Err(CoreClientError::TokenRejected) => assert_eq!(expected, "auth"),
                other => panic!("unexpected discovery result: {other:?}"),
            }
            assert!(recv_head(request)
                .to_ascii_lowercase()
                .contains("x-shards-mcp-profile: memory"));
        }
    }

    #[test]
    fn a_stub_core_answers_health_with_version_and_protocol() {
        let fx = Fixture::new();
        fx.write_token("tok-good");
        let body = format!(
            r#"{{"status":"ok","version":"0.3.0","protocol":{PROTOCOL},"vault":"{}","pid":4321,"idle_exit_in":300}}"#,
            fx.digest
        );
        let request = fx.serve_once("200 OK", &body);
        let health = fx.client().health().expect("health parses");
        assert_eq!(
            health,
            Health {
                status: "ok".to_string(),
                version: "0.3.0".to_string(),
                protocol: PROTOCOL,
                vault: fx.digest.clone(),
                pid: 4321,
                idle_exit_in: 300,
                config_path: None,
                binding_id: None,
                instance_id: None,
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
            head.contains(&format!("x-shards-version: {}", env!("CARGO_PKG_VERSION"))),
            "{head}"
        );
        assert!(head.contains("x-shards-token: tok-good"), "{head}");
    }

    #[test]
    fn cli_success_requires_the_exit_status_and_both_output_streams() {
        for body in [
            r#"{"value":null,"shape":"cli","stderr":"","exit":0}"#,
            r#"{"value":null,"shape":"cli","stdout":"","exit":0}"#,
            r#"{"value":null,"shape":"cli","stdout":"","stderr":"","exit":"oops"}"#,
        ] {
            let fx = Fixture::new();
            fx.write_token("tok");
            let request = fx.serve_once("200 OK", body);
            let result =
                fx.client()
                    .call_shaped("cli.v1", &serde_json::json!({}), Shape::Cli, None);
            assert!(
                matches!(result, Err(CoreClientError::Protocol(_))),
                "{result:?}"
            );
            recv_head(request);
        }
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
            lower.contains(&format!("x-shards-version: {VERSION}")),
            "{head}"
        );
        assert!(
            lower.contains(&format!("x-shards-protocol: {PROTOCOL}")),
            "{head}"
        );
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

        for (message, stopping) in [
            ("core has 1 call(s) in flight", false),
            ("daemon is shutting down", true),
        ] {
            let core = Fixture::new();
            core.write_token("tok");
            let body = serde_json::json!({"kind":"core_busy","code":1,"message":message});
            let _ = core.serve_once("503 Service Unavailable", &body.to_string());
            let error = core.client().set_running(false, 1).unwrap_err().to_string();
            assert_eq!(error.contains("shutting down"), stopping, "{error}");
            assert_eq!(error.contains("daemon is busy"), !stopping, "{error}");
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
