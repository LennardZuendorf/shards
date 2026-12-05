//! Phase 1 of the resident-core rollout: `shards-host` answers the protocol the phase-0 client
//! already speaks, over the per-vault Unix socket.
//!
//! Phase 0 shipped the client (`src/core_client.rs`, #176); phase 1 shipped the server half
//! (#180). This suite began red-first, before the server bound anything, and now holds the two
//! halves together: the real client parses the real host, on the path and body the transport
//! spec pins. It fails only on a contract break, never on a missing symbol.
//!
//! Spec: `docs/spec/tech/architecture/tech-resident-core-transport.md` (socket path, modes, peer
//! proof), `tech-resident-core-api.md` (health route, error envelope) and
//! `tech-resident-core-lifecycle.md` (single instance, clean exit), with the phase table in
//! `docs/spec/flows/delivery/plan-resident-core-rollout.md`.
//!
//! ## Spawn contract these tests pin
//!
//! The decided contract is **opt-in**: only a host started as the vault's core binds the
//! per-vault socket and takes the vault lock
//! (`docs/spec/tech/architecture/tech-resident-core-lifecycle/binding-contract.md`). So a host
//! started with `--service --config <tmp>/config.toml --vault <tmp vault> --port 0` must expose
//! the per-vault socket the phase-0 client dials, and a plain start — no `--service` — must not
//! create one while still answering on loopback TCP. `a_plain_start_creates_no_core_socket`
//! holds that second half from both sides: no socket, and a real `GET /api/health` over TCP;
//! every other test holds the core half.
//!
//! ## What these tests deliberately do not prove
//!
//! The server-side uid check cannot be exercised from an unprivileged integration test: dropping
//! to a second uid needs root, and a socket created 0600 is refused by the kernel before the
//! server sees the peer at all. So the peer test skips with that reason and pins what is
//! observable, and the decision itself must be unit-tested inside `shards-host` against an
//! injected peer uid — exactly how phase 0 proved `peer_decision` in `core_client.rs` with
//! `expecting_uid`. That unit test is part of the implementation, not of this file.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use shards::core_client::{
    default_run_dir, vault_digest, CoreClient, CoreClientError, Health, PROTOCOL,
};
use shards::VERSION;

/// How long a freshly spawned host gets to create its socket and answer health. Generous enough
/// for a loaded CI runner, short enough that a red run still reports quickly.
const READY: Duration = Duration::from_secs(15);

/// The protocol integer a mismatch probe claims. Any integer but [`PROTOCOL`] must be refused.
const FOREIGN_PROTOCOL: u32 = PROTOCOL + 1;

/// The numeric uid a root-only probe drops to. `nobody` on Linux; setuid to a bare number works
/// the same way on macOS, and the branch only runs as root.
const NOBODY: u32 = 65534;

// ---------------------------------------------------------------------------------------------
// The host under test
// ---------------------------------------------------------------------------------------------

/// One `shards-host` process over a throwaway vault, plus the paths it must own.
///
/// The run directory is the real `~/.shards/run/`: the card is about the *default* path, and a
/// per-vault digest keeps every test's socket and token unique, so parallel tests cannot collide.
/// Dropping the host kills it and unlinks whatever it left behind, so a failed run does not leave
/// a stale socket in the developer's home.
struct Host {
    child: Child,
    /// Owns the vault, config, log and TCP token file of this process.
    dir: tempfile::TempDir,
    vault: PathBuf,
    run: PathBuf,
    digest: String,
    socket: PathBuf,
    token: PathBuf,
    log: PathBuf,
    /// False for a second host on a vault this test already owns: it must never unlink run files
    /// it did not create (least of all the live socket).
    owns_run_files: bool,
}

impl Host {
    /// Start a host as the vault's core (`--service`): the mode that binds the per-vault socket.
    fn start() -> Host {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::fs::canonicalize(dir.path()).unwrap().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let config = write_config(dir.path(), &vault);
        Host::launch(dir, vault, config, true, true)
    }

    /// Start a plain host (no `--service`): the standalone TCP host, which is not a core.
    fn start_plain() -> Host {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::fs::canonicalize(dir.path()).unwrap().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let config = write_config(dir.path(), &vault);
        Host::launch(dir, vault, config, false, true)
    }

    /// Start a second core on an existing host's vault: same socket path, so it must lose.
    fn start_on_same_vault(&self) -> Host {
        let dir = tempfile::tempdir().unwrap();
        let config = write_config(dir.path(), &self.vault);
        Host::launch(dir, self.vault.clone(), config, true, false)
    }

    fn launch(
        dir: tempfile::TempDir,
        vault: PathBuf,
        config: PathBuf,
        core: bool,
        owns_run_files: bool,
    ) -> Host {
        let digest = vault_digest(&vault).unwrap();
        let run = default_run_dir();
        let socket = run.join(format!("shards-{digest}.core.sock"));
        let token = run.join(format!("shards-{digest}.core.token"));
        let log = dir.path().join("shards-host.log");
        let log_out = std::fs::File::create(&log).unwrap();

        let mut command = Command::new(env!("CARGO_BIN_EXE_shards-host"));
        if core {
            command.arg("--service");
        }
        let child = command
            .arg("--config")
            .arg(&config)
            .arg("--vault")
            .arg(&vault)
            // Phase 1 does not touch TCP: keep its listener off every well-known port, and give
            // each process its own TCP token file so tests never race on `~/.shards/run/host-*`.
            .arg("--port")
            .arg("0")
            .env("SHARDS_HOST_TOKEN_FILE", dir.path().join("host.token"))
            .env_remove("SHARDS_VAULT")
            .env_remove("SHARDS_CONFIG_PATH")
            .env_remove("SHARDS_AGENT")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_out.try_clone().unwrap()))
            .stderr(Stdio::from(log_out))
            .spawn()
            .expect("the shards-host binary from this package runs");

        Host {
            child,
            dir,
            vault,
            run,
            digest,
            socket,
            token,
            log,
            owns_run_files,
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The uid this suite runs as, read back from a file it owns — no extra dependency needed
    /// just to call `geteuid`.
    fn uid(&self) -> u32 {
        let probe = self.dir.path().join("uid.probe");
        if !probe.exists() {
            std::fs::write(&probe, b"").unwrap();
        }
        std::fs::metadata(&probe).unwrap().uid()
    }

    /// Block until the per-vault socket exists, or fail naming what is missing and what the host
    /// printed. This is the first thing every test does, so it is the failure a red run reports:
    /// "no socket at `~/.shards/run/shards-<digest>.core.sock`".
    fn wait_for_socket(&mut self) {
        let deadline = Instant::now() + READY;
        loop {
            if let Ok(meta) = std::fs::symlink_metadata(&self.socket) {
                assert!(
                    meta.file_type().is_socket(),
                    "{} exists but is not a Unix socket (mode {:o}); the core must bind a socket \
                     here, not a regular file or a symlink",
                    self.socket.display(),
                    meta.permissions().mode() & 0o777,
                );
                return;
            }
            self.assert_still_running("waiting for the per-vault socket");
            assert!(
                Instant::now() < deadline,
                "no per-vault socket at {} after {READY:?}; shards-host is up but never bound \
                 the resident-core socket\n{}",
                self.socket.display(),
                self.diagnostics(),
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The `0600` per-vault token the phase-0 client reads, once the host has written it.
    fn wait_for_token(&mut self) -> String {
        let deadline = Instant::now() + READY;
        loop {
            if let Ok(value) = std::fs::read_to_string(&self.token) {
                if !value.trim().is_empty() {
                    return value.trim().to_string();
                }
            }
            self.assert_still_running("waiting for the per-vault token");
            assert!(
                Instant::now() < deadline,
                "no resident-core token at {} after {READY:?}; the client must find the per-vault \
                 token the server minted or every call fails with TokenMissing\n{}",
                self.token.display(),
                self.diagnostics(),
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// `CoreClient::health()` against this host, retried until the route answers or the clock runs
    /// out. The socket can exist before the listener is ready to route, so tests wait for the
    /// answer, not just the file.
    fn wait_for_health(&mut self) -> Health {
        let client =
            CoreClient::new(&self.vault).expect("the phase-0 client binds to a real vault");
        self.wait_for_health_with(&client)
    }

    fn wait_for_health_with(&mut self, client: &CoreClient) -> Health {
        let deadline = Instant::now() + READY;
        loop {
            match client.health() {
                Ok(health) => return health,
                Err(error) => {
                    self.assert_still_running("asking GET /api/health over the socket");
                    if Instant::now() >= deadline {
                        panic!(
                            "GET /api/health over {} never answered as the phase-0 client expects \
                             after {READY:?}; last error: {error}\n{}",
                            self.socket.display(),
                            self.diagnostics(),
                        );
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    /// Send a health request with an explicit protocol integer and return the raw HTTP answer.
    /// A hand-written probe, not a client: `CoreClient` pins [`PROTOCOL`], so a foreign integer can
    /// only be expressed on the wire — see the mismatch test for why that is the honest split.
    fn probe_health(&mut self, protocol: u32) -> (u16, Vec<u8>) {
        let token = self.wait_for_token();
        let mut stream = UnixStream::connect(&self.socket).unwrap_or_else(|error| {
            panic!(
                "cannot connect to {}: {error}\n{}",
                self.socket.display(),
                self.diagnostics()
            )
        });
        let request = format!(
            "GET /api/health HTTP/1.1\r\n\
             host: localhost\r\n\
             x-shards-protocol: {protocol}\r\n\
             x-shards-client: {VERSION}\r\n\
             x-shards-vault: {}\r\n\
             x-shards-token: {token}\r\n\
             connection: close\r\n\
             \r\n",
            self.digest
        );
        stream.write_all(request.as_bytes()).unwrap();
        read_reply(&mut stream)
    }

    /// Block until a plain host has bound its loopback listener. The listening URL is printed only
    /// after the bind succeeds, so "no socket" is then observed on a host that is demonstrably up.
    fn wait_for_plain_ready(&mut self) {
        let deadline = Instant::now() + READY;
        loop {
            if self.tcp_url().is_some() {
                return;
            }
            self.assert_still_running("waiting for the plain host's loopback listener");
            assert!(
                Instant::now() < deadline,
                "the plain host never printed its listening URL after {READY:?}\n{}",
                self.diagnostics()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The loopback URL the host printed once its TCP listener was bound, if it is printed yet.
    /// A core host also prints its socket path, so only the `http://` line is the TCP surface.
    fn tcp_url(&self) -> Option<String> {
        self.log_text()
            .lines()
            .filter_map(|line| line.strip_prefix("shards-host listening on "))
            .map(str::trim)
            .find(|endpoint| endpoint.starts_with("http://"))
            .map(str::to_string)
    }

    /// `GET /api/health` over the plain host's loopback listener, retried until the host has
    /// printed its URL and answers.
    ///
    /// Health needs no client token on this route (`check` demands `x-shards-token` only for
    /// `/api/call`, `/api/shutdown` and `/api/events`), so this is exactly the surface a browser
    /// or the desktop app gets from a standalone host.
    fn tcp_health(&mut self) -> (u16, serde_json::Value) {
        let deadline = Instant::now() + READY;
        loop {
            if let Some(url) = self.tcp_url() {
                let addr = url.trim_start_matches("http://").to_string();
                if let Ok(mut stream) = TcpStream::connect(&addr) {
                    let request = format!(
                        "GET /api/health HTTP/1.1\r\n\
                         host: {addr}\r\n\
                         x-shards-protocol: {PROTOCOL}\r\n\
                         connection: close\r\n\
                         \r\n"
                    );
                    stream.write_all(request.as_bytes()).unwrap();
                    let (status, body) = read_tcp_reply(&mut stream);
                    let health = serde_json::from_slice(&body).unwrap_or_else(|error| {
                        panic!(
                            "the plain host's TCP health body is not JSON ({error}): {}",
                            String::from_utf8_lossy(&body)
                        )
                    });
                    return (status, health);
                }
            }
            self.assert_still_running("asking GET /api/health over TCP");
            assert!(
                Instant::now() < deadline,
                "the plain host never answered GET /api/health on its loopback listener after \
                 {READY:?}; listening URL seen: {:?}\n{}",
                self.tcp_url(),
                self.diagnostics()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Ask the host to shut down the way `shards core stop` will: SIGTERM.
    fn terminate(&mut self) {
        let status = Command::new("kill")
            .arg("-TERM")
            .arg(self.pid().to_string())
            .status()
            .expect("`kill` signals the host");
        assert!(
            status.success(),
            "kill -TERM {} failed: {status:?}",
            self.pid()
        );
    }

    fn wait_for_exit(&mut self, limit: Duration) -> ExitStatus {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "shards-host (pid {}) was still running {limit:?} after it should have exited\n{}",
                self.pid(),
                self.diagnostics(),
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Fail fast when the host died instead of letting every wait run to its deadline.
    fn assert_still_running(&mut self, what: &str) {
        if let Some(status) = self.child.try_wait().unwrap() {
            panic!(
                "shards-host exited ({status:?}) while {what}\n{}",
                self.diagnostics(),
            );
        }
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn diagnostics(&self) -> String {
        let socket = match std::fs::symlink_metadata(&self.socket) {
            Ok(meta) => format!("present, mode {:o}", meta.permissions().mode() & 0o777),
            Err(error) => format!("absent ({error})"),
        };
        let token = if self.token.exists() {
            "present"
        } else {
            "absent"
        };
        format!(
            "  socket {}: {socket}\n  token  {}: {token}\n  --- shards-host log ({}) ---\n{}\n  --- end log ---",
            self.socket.display(),
            self.token.display(),
            self.log.display(),
            self.log_text().trim_end(),
        )
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // A test that failed mid-flight must not leave a socket or a secret behind for the next
        // run to trip over. Only this vault's two files, never anyone else's.
        if self.owns_run_files {
            let _ = std::fs::remove_file(&self.socket);
            let _ = std::fs::remove_file(&self.token);
        }
    }
}

/// A config the host loads cleanly: the vault is named, and nothing points at a real vault.
fn write_config(dir: &Path, vault: &Path) -> PathBuf {
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        format!("[core]\nvault_path = \"{}\"\n", vault.display()),
    )
    .unwrap();
    config
}

/// The status line, headers and body of one HTTP/1.1 reply, read from any buffered stream.
fn read_http_reply<R: BufRead>(reader: &mut R) -> (u16, Vec<u8>) {
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .expect("the core answered the probe with a status line");
    assert!(
        status_line.starts_with("HTTP/1.1 "),
        "the core must speak HTTP/1.1 over the socket, got {status_line:?}"
    );
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("bad HTTP status line: {status_line:?}"));

    let mut content_length = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap() == 0 {
            break;
        }
        let header = header.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let mut body = vec![0u8; content_length.unwrap_or(0)];
    if !body.is_empty() {
        reader
            .read_exact(&mut body)
            .expect("the core sent the body its content-length promised");
    }
    (status, body)
}

/// [`read_http_reply`] over the per-vault Unix socket.
fn read_reply(stream: &mut UnixStream) -> (u16, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    read_http_reply(&mut BufReader::new(stream))
}

/// [`read_http_reply`] over the plain host's loopback TCP listener.
fn read_tcp_reply(stream: &mut TcpStream) -> (u16, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    read_http_reply(&mut BufReader::new(stream))
}

/// The socket files the run directory holds for one vault digest.
fn sockets_for(run: &Path, digest: &str) -> Vec<PathBuf> {
    let prefix = format!("shards-{digest}");
    let mut found: Vec<PathBuf> = std::fs::read_dir(run)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".sock"))
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// A one-shot Unix listener at a client's own socket path, replaying a fixed reply.
///
/// This is a *server*, which is allowed: the ban on hand-rolled pieces is about the client, so the
/// wire-agreement test cannot fake the parsing. Here the fixture exists to prove that the exact
/// bytes the live host just sent map to the typed error later consumers match on — phase 0's
/// `core_client.rs` tests use the same shape.
struct Replay {
    _dir: tempfile::TempDir,
    vault: PathBuf,
    run: PathBuf,
}

impl Replay {
    fn serve(status_line: &str, body: &[u8]) -> Replay {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir(&run).unwrap();
        let digest = vault_digest(&vault).unwrap();
        std::fs::write(
            run.join(format!("shards-{digest}.core.token")),
            "tok-replay",
        )
        .unwrap();
        let listener = UnixListener::bind(run.join(format!("shards-{digest}.core.sock"))).unwrap();

        let status_line = status_line.to_string();
        let body = body.to_vec();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            if let Ok(reader_stream) = stream.try_clone() {
                let mut reader = BufReader::new(reader_stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                }
            }
            let head = format!(
                "HTTP/1.1 {status_line}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });

        Replay {
            _dir: dir,
            vault,
            run,
        }
    }

    fn client(&self) -> CoreClient {
        CoreClient::in_run_dir(&self.vault, self.run.clone()).unwrap()
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Wire agreement: the real phase-0 client parses the real host's health reply
// ---------------------------------------------------------------------------------------------

#[test]
fn the_phase_zero_client_parses_the_health_of_the_real_host() {
    let mut host = Host::start();
    host.wait_for_socket();

    // The real client, not a hand-rolled HTTP call: the point of this test is that the two halves
    // agree on the wire, so anything the client refuses — protocol integer, semver major, vault
    // digest — fails here rather than later in a consumer.
    let client = CoreClient::new(&host.vault).expect("the client binds to a real vault");
    let health = host.wait_for_health_with(&client);

    assert_eq!(
        health.status, "ok",
        "the health reply must say the core is up, got {health:?}"
    );
    assert_eq!(
        health.version, VERSION,
        "the core must report the version it was built from ({VERSION}), got {health:?}"
    );
    assert_eq!(
        health.protocol, PROTOCOL,
        "the core must speak protocol {PROTOCOL}, the integer the phase-0 client sends"
    );
    assert_eq!(
        health.vault,
        client.vault(),
        "every reply states the vault it served; the client's digest is {}",
        client.vault()
    );
    assert_eq!(
        health.pid,
        host.pid(),
        "health must name the process that answered, so a stale socket cannot pass for a live core"
    );
    assert!(
        health.idle_exit_in > 0,
        "idle_exit_in must be a positive countdown (phase 2 enforces it; phase 1 must still report \
         the field the client parses), got {}",
        health.idle_exit_in
    );
}

// ---------------------------------------------------------------------------------------------
// 2. Protocol mismatch: the typed answer the client maps to VersionMismatch
// ---------------------------------------------------------------------------------------------

#[test]
fn a_client_with_another_protocol_integer_gets_the_typed_version_mismatch() {
    let mut host = Host::start();
    host.wait_for_socket();

    // `CoreClient` pins PROTOCOL, so a "client configured with another protocol" can only be one
    // on the wire: send protocol N+1 by hand and take the server's answer.
    let (status, body) = host.probe_health(FOREIGN_PROTOCOL);
    let rendered = String::from_utf8_lossy(&body).into_owned();
    assert_eq!(
        status, 409,
        "a foreign protocol integer must be refused with 409 version_mismatch, got {status}: {rendered}"
    );
    let value: serde_json::Value =
        serde_json::from_slice(&body).expect("the refusal is the JSON error envelope");
    assert_eq!(
        value.get("kind").and_then(|kind| kind.as_str()),
        Some("version_mismatch"),
        "machines key on `kind`, got {rendered}"
    );
    assert_eq!(
        value.get("core_protocol").and_then(|v| v.as_u64()),
        Some(u64::from(PROTOCOL)),
        "the refusal must name the protocol the core speaks, got {rendered}"
    );
    assert_eq!(
        value.get("client_protocol").and_then(|v| v.as_u64()),
        Some(u64::from(FOREIGN_PROTOCOL)),
        "the refusal must name the protocol the caller claimed, got {rendered}"
    );

    // And the real client maps exactly those bytes to the variant later consumers match on. This
    // is the assertion the card asks for: the error variant, not a raw status code.
    let replay = Replay::serve("409 Conflict", &body);
    match replay.client().health().unwrap_err() {
        CoreClientError::VersionMismatch {
            core_protocol,
            client_protocol,
            ..
        } => {
            assert_eq!(
                core_protocol, PROTOCOL,
                "the client must read the core's protocol out of the refusal it just received"
            );
            assert_eq!(
                client_protocol, FOREIGN_PROTOCOL,
                "the client must read the claimed protocol out of the same refusal"
            );
        }
        other => panic!(
            "the host's 409 must map to CoreClientError::VersionMismatch, got {other:?} \
             (body: {rendered})"
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// 0. Opt-in: a plain start is the standalone TCP host, not a core
// ---------------------------------------------------------------------------------------------

#[test]
fn a_plain_start_creates_no_core_socket() {
    // binding-contract.md: "A plain `shards-host` — no core mode requested — ... creates no
    // socket, takes no core lock and writes no core state." That is what makes opt-in different
    // from default-bind, so it is asserted, not assumed.
    let mut plain = Host::start_plain();
    plain.wait_for_plain_ready();
    // A beat longer than the 150 ms watcher tick, so a late bind would have happened.
    std::thread::sleep(Duration::from_millis(500));

    assert!(
        std::fs::symlink_metadata(&plain.socket).is_err(),
        "a plain `shards-host` must not bind the per-vault socket at {}; only --service is a \
         core\n{}",
        plain.socket.display(),
        plain.diagnostics()
    );
    assert!(
        sockets_for(&plain.run, &plain.digest).is_empty(),
        "a plain start must leave no socket behind for its vault, got {:?}",
        sockets_for(&plain.run, &plain.digest)
    );
    assert!(
        !plain.token.exists(),
        "a plain start must not mint the per-vault core token at {}",
        plain.token.display()
    );

    // The other half of the contract, and the half the old assertion was missing: "no socket"
    // must mean *the standalone TCP host*, not a host that quietly came up serving nothing.
    // Ask the listener it advertised, over the transport a browser or the desktop app uses, and
    // require the same health body the socket serves. If a plain start ever starts binding the
    // core socket — or stops answering TCP after a transport change — one of these two halves
    // fails, which is exactly how the two-worker divergence should have been caught.
    let (status, health) = plain.tcp_health();
    assert_eq!(
        status, 200,
        "a plain shards-host must answer GET /api/health over its loopback listener, got \
         {status}: {health}"
    );
    assert_eq!(
        health["status"], "ok",
        "the plain host's TCP health must report status \"ok\", got {health}"
    );
    assert_eq!(
        health["protocol"],
        serde_json::json!(PROTOCOL),
        "the plain host must state the same protocol integer as the core, got {health}"
    );
    assert_eq!(
        health["vault"], plain.digest,
        "the plain host must name the same vault digest the client computes, got {health}"
    );
    assert_eq!(
        health["pid"],
        serde_json::json!(plain.pid()),
        "the health reply must come from the host this test started, got {health}"
    );

    // And it keeps the existing clean shutdown on SIGTERM.
    plain.terminate();
    let status = plain.wait_for_exit(Duration::from_secs(10));
    assert!(
        status.success(),
        "a plain host must keep its existing clean shutdown, got {status:?}\n{}",
        plain.diagnostics()
    );
}

// ---------------------------------------------------------------------------------------------
// 3a. Socket hygiene: private, vault-named, and gone after SIGTERM
// ---------------------------------------------------------------------------------------------

#[test]
fn the_socket_is_private_vault_named_and_dies_with_the_host() {
    let mut host = Host::start();
    host.wait_for_socket();

    // Named by the vault digest: two vaults must never collide on one socket path.
    let name = host
        .socket
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap()
        .to_string();
    assert_eq!(
        name,
        format!("shards-{}.core.sock", host.digest),
        "the socket must be named by the canonical vault digest, not a fixed or global name"
    );
    let other_vault = tempfile::tempdir().unwrap();
    let other = std::fs::canonicalize(other_vault.path()).unwrap();
    assert_ne!(
        vault_digest(&other).unwrap(),
        host.digest,
        "two different vaults must hash to different socket names"
    );

    // Mode 0600, set explicitly by the server rather than inherited from a umask, and owned by
    // this user: the kernel is the first barrier, before any request is parsed.
    let meta = std::fs::symlink_metadata(&host.socket).unwrap();
    assert!(
        meta.file_type().is_socket(),
        "{} must be a Unix socket",
        host.socket.display()
    );
    assert_eq!(
        meta.permissions().mode() & 0o777,
        0o600,
        "the socket must be created 0600 (spec: transport), got {:o}",
        meta.permissions().mode() & 0o777
    );
    assert_eq!(
        meta.uid(),
        host.uid(),
        "the socket must belong to the uid that runs the host"
    );

    // The run directory holds a socket and a secret, so it must not be writable by anyone else.
    // (The spec says 0700; a directory an older shards already created is not this test's to
    // police, but a group- or world-writable one would let a peer plant a socket or read the
    // token, so that is the property asserted.)
    let run_mode = std::fs::metadata(&host.run).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        run_mode & 0o022,
        0,
        "the run directory {} must not be group/world writable, got {run_mode:o}",
        host.run.display()
    );

    // The bearer token is a secret too, and the phase-0 client reads it before every call.
    let token = host.wait_for_token();
    let token_meta = std::fs::metadata(&host.token).unwrap();
    assert_eq!(
        token_meta.permissions().mode() & 0o777,
        0o600,
        "the per-vault token must be written 0600, got {:o}",
        token_meta.permissions().mode() & 0o777
    );

    // A clean SIGTERM: exit 0 and leave no socket behind. A stale socket is worse than none —
    // the next consumer would dial a file nobody listens on.
    host.terminate();
    let status = host.wait_for_exit(Duration::from_secs(10));
    assert!(
        status.success(),
        "SIGTERM must be a clean shutdown (exit 0), got {status:?}\n{}",
        host.diagnostics()
    );
    assert!(
        !host.socket.exists(),
        "a clean shutdown must unlink the socket at {}\n{}",
        host.socket.display(),
        host.diagnostics()
    );
    assert!(
        !host.token.exists(),
        "a clean shutdown must remove the per-vault token at {} (lifecycle: \"On exit the core \
         removes socket, token and lock\"); the {} byte token must not outlive the process that \
         honoured it\n{}",
        host.token.display(),
        token.len(),
        host.diagnostics()
    );
}

// ---------------------------------------------------------------------------------------------
// 3b. One instance per vault: a second host fails cleanly instead of binding elsewhere
// ---------------------------------------------------------------------------------------------

#[test]
fn a_second_core_on_the_same_vault_steps_aside_without_stealing_the_socket() {
    let mut host = Host::start();
    host.wait_for_socket();
    let before = std::fs::symlink_metadata(&host.socket).unwrap();
    let inode = (before.dev(), before.ino());

    let mut second = host.start_on_same_vault();
    let status = second.wait_for_exit(Duration::from_secs(15));
    let log = second.log_text();
    // Decided contract: a second core loses the lock, names the owner and exits cleanly without
    // ever binding a second socket. It must not serve half a vault or steal the live one.
    assert!(
        status.success(),
        "a second core on a vault that already has one must step aside cleanly (exit 0), got \
         {status:?}\n--- second host log ---\n{log}"
    );
    let lower = log.to_ascii_lowercase();
    let named = lower.contains(&format!("shards-{}.core.sock", host.digest))
        || lower.contains("already running")
        || lower.contains("in use")
        || lower.contains("eaddrinuse");
    assert!(
        named,
        "the failure must name the socket or say it is already in use, so a user can act on it; \
         the second host said:\n{log}"
    );

    // It must not have created a second socket, and it must not have replaced the live one.
    let sockets = sockets_for(&host.run, &host.digest);
    assert_eq!(
        sockets,
        vec![host.socket.clone()],
        "exactly one socket may exist for a vault, got {sockets:?}"
    );
    let after = std::fs::symlink_metadata(&host.socket).unwrap();
    assert_eq!(
        (after.dev(), after.ino()),
        inode,
        "the second host replaced or stole the live socket: inode was {inode:?}, now {:?}",
        (after.dev(), after.ino())
    );

    // And the host that won is still the one answering.
    let health = host.wait_for_health();
    assert_eq!(
        health.pid,
        host.pid(),
        "the original host must still own the socket and answer on it"
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Peer refusal: server-side, as far as an unprivileged sandbox can prove it
// ---------------------------------------------------------------------------------------------

#[test]
fn a_connection_from_another_uid_is_refused_by_the_server() {
    let mut host = Host::start();
    host.wait_for_socket();
    // The accepted-connection seam is live and admits this uid: the request below is served by
    // the same path that has to consult the peer's credentials.
    let health = host.wait_for_health();
    assert_eq!(health.pid, host.pid(), "the host answered its own client");

    // A socket is the only local transport that carries peer credentials, and 0600 is the first
    // barrier; both must hold for the server-side check to mean anything.
    let meta = std::fs::symlink_metadata(&host.socket).unwrap();
    assert!(
        meta.file_type().is_socket(),
        "peer credentials only exist on a Unix socket, got {:?}",
        host.socket.display()
    );
    assert_eq!(
        meta.permissions().mode() & 0o777,
        0o600,
        "a 0600 socket makes the kernel refuse every other uid before the server sees the peer"
    );

    if host.uid() != 0 {
        // Dropping to a second uid needs CAP_SETUID, and this suite has to run unprivileged in CI
        // and on a developer machine. Mirror phase 0: skip with the exact reason, and prove the
        // decision where it can be proved — `shards-host` must unit-test its uid-decision function
        // against an injected peer uid (phase 0 did that with `peer_decision`/`expecting_uid` in
        // `core_client.rs`). The integration test cannot reach that seam without referencing code
        // that does not exist yet, which would turn this red-first suite into a compile error.
        eprintln!(
            "SKIP peer-uid refusal: running as uid {} (not root), so no second uid can dial {}; \
             the uid-decision unit test in shards-host covers the refusal",
            host.uid(),
            host.socket.display()
        );
        return;
    }

    // Root: dial as `nobody` with a *valid* token, so a 403 can only come from the peer check and
    // not from a bad credential. Two refusals are correct here: the kernel refuses a 0600 socket
    // (connect fails) and the server refuses a foreign peer (403 forbidden) when it is reachable.
    let token = host.wait_for_token();
    let body_path = host.dir.path().join("refusal.json");
    let probe = Command::new("curl")
        .args(["--silent", "--show-error", "--output"])
        .arg(&body_path)
        .args(["--write-out", "%{http_code}"])
        .args(["--unix-socket"])
        .arg(&host.socket)
        .arg("http://localhost/api/health")
        .args(["--header", &format!("x-shards-protocol: {PROTOCOL}")])
        .args(["--header", &format!("x-shards-client: {VERSION}")])
        .args(["--header", &format!("x-shards-vault: {}", host.digest)])
        .args(["--header", &format!("x-shards-token: {token}")])
        .uid(NOBODY)
        .gid(NOBODY)
        .output()
        .expect("curl runs as the second uid");
    let code = String::from_utf8_lossy(&probe.stdout).trim().to_string();
    let refusal = std::fs::read_to_string(&body_path).unwrap_or_default();
    assert_ne!(
        code, "200",
        "a foreign uid must not be served health; it got 200 with {refusal}"
    );
    if code == "403" {
        let value: serde_json::Value = serde_json::from_str(&refusal).unwrap_or_default();
        assert_eq!(
            value.get("kind").and_then(|kind| kind.as_str()),
            Some("forbidden"),
            "a peer refusal must be 403 forbidden, got {refusal}"
        );
    }
    assert!(
        !probe.status.success() || !code.is_empty(),
        "the probe as uid {NOBODY} must either reach the socket and be refused, or fail to \
         connect; curl exited {:?} with code {code:?}",
        probe.status.code()
    );
}
