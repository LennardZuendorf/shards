//! What the `--service` integration tests share: a private temp environment, the real
//! binary as a child killed on drop, the manifest, and raw HTTP/1.1 over either transport.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

pub const DEADLINE: Duration = Duration::from_secs(5);
pub const POLL: Duration = Duration::from_millis(20);

pub struct Env {
    _dir: tempfile::TempDir,
    _xdg_dir: tempfile::TempDir,
    _home_dir: tempfile::TempDir,
    pub root: PathBuf,
    pub vault: PathBuf,
    pub config: PathBuf,
    pub xdg: PathBuf,
    pub home: PathBuf,
}

pub fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let vault = root.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    // Both the state dir ($XDG_RUNTIME_DIR) and the client's run dir ($HOME/.shards/run) live
    // under a short base, not $TMPDIR: macOS's /private/var/folders/…/T/ pushes
    // `~/.shards/run/shards-<hash12>.core.sock` past its 104-byte sun_path, and the core would
    // then (correctly) fall back to loopback TCP.
    let xdg_dir = tempfile::Builder::new()
        .prefix("sh-xdg-")
        .tempdir_in("/tmp")
        .unwrap();
    let xdg = std::fs::canonicalize(xdg_dir.path()).unwrap();
    let home_dir = tempfile::Builder::new()
        .prefix("sh-home-")
        .tempdir_in("/tmp")
        .unwrap();
    let home = std::fs::canonicalize(home_dir.path()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let digest = shards::core_client::vault_digest(&vault).unwrap();
    let default_socket = home
        .join(".shards")
        .join("run")
        .join(format!("shards-{digest}.core.sock"));
    assert!(
        shards_host::uds::fits(&default_socket),
        "the default socket path must fit sun_path ({} bytes): {} is {} bytes",
        shards_host::uds::SUN_PATH_LEN,
        default_socket.display(),
        default_socket.as_os_str().len()
    );
    let config = root.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[core]\nvault_path = \"{}\"\nagent = \"tester\"\n\n[tasks]\ncollections = [\"tester\"]\n",
            vault.display()
        ),
    )
    .unwrap();
    Env {
        _dir: dir,
        _xdg_dir: xdg_dir,
        _home_dir: home_dir,
        root,
        vault,
        config,
        xdg,
        home,
    }
}

/// The child's `$HOME/.shards/run`: where the client contract puts the socket and its token.
pub fn run_dir(_env: &Env) -> PathBuf {
    shards::core_client::default_run_dir()
}

/// The per-vault digest the client and the core share.
pub fn vault_digest(env: &Env) -> String {
    shards::core_client::vault_digest(&env.vault).unwrap()
}

/// `~/.shards/run/shards-<hash12>.core.sock` for this env's vault.
pub fn run_socket(env: &Env) -> PathBuf {
    run_dir(env).join(format!("shards-{}.core.sock", vault_digest(env)))
}

/// `~/.shards/run/shards-<hash12>.core.token` for this env's vault.
pub fn run_token(env: &Env) -> PathBuf {
    run_dir(env).join(format!("shards-{}.core.token", vault_digest(env)))
}

/// A child process killed on drop, with its stdout/stderr captured to files.
pub struct Proc {
    pub child: Child,
    pub out: PathBuf,
    pub err: PathBuf,
}

impl Proc {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn output(&self) -> String {
        format!(
            "--- stdout ---\n{}\n--- stderr ---\n{}",
            std::fs::read_to_string(&self.out).unwrap_or_default(),
            std::fs::read_to_string(&self.err).unwrap_or_default()
        )
    }

    /// Wait for exit within the deadline; panics with the captured output on timeout.
    pub fn wait(&mut self) -> std::process::ExitStatus {
        self.wait_within(DEADLINE)
    }

    /// Wait for exit within `within`; panics with the captured output on timeout.
    pub fn wait_within(&mut self, within: Duration) -> std::process::ExitStatus {
        let until = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            if Instant::now() > until {
                let _ = self.child.kill();
                panic!("process did not exit within {within:?}\n{}", self.output());
            }
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn run(env: &Env, label: &str, args: &[&str]) -> Proc {
    run_with(env, label, args, &[])
}

/// [`run`] with extra environment variables.
pub fn run_with(env: &Env, label: &str, args: &[&str], vars: &[(&str, &OsStr)]) -> Proc {
    let out = env.root.join(format!("{label}.out"));
    let err = env.root.join(format!("{label}.err"));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_shards-host"));
    cmd.args(args)
        .arg("--config")
        .arg(&env.config)
        .arg("--vault")
        .arg(&env.vault)
        .env("XDG_RUNTIME_DIR", &env.xdg)
        .env("HOME", &env.home)
        // No test reads or writes the developer's keychain.
        .env("SHARDS_KEYCHAIN", "none")
        .env_remove("SHARDS_KEYCHAIN_FAKE_DIR")
        .env_remove("SHARDS_HOST_PORT")
        .env_remove("SHARDS_HOST_TOKEN_FILE")
        .env_remove("SHARDS_CONFIG_PATH")
        .env_remove("SHARDS_VAULT")
        .env_remove("SHARDS_AGENT")
        .env_remove("SHARDS_CORE_SOCKET")
        .env_remove("SHARDS_CORE_IDLE_TIMEOUT")
        .env_remove("SHARDS_CORE_BIND")
        .env_remove("SHARDS_CORE_EXPOSE");
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let child = cmd
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out).unwrap())
        .stderr(std::fs::File::create(&err).unwrap())
        .spawn()
        .unwrap();
    Proc { child, out, err }
}

pub fn service(env: &Env, label: &str) -> Proc {
    run(env, label, &["--service"])
}

/// The authoritative state directory, precreated so a test can plant earlier service state.
pub fn planted_state_dir(env: &Env) -> PathBuf {
    let dir = state_dir(env);
    shards_host::core_service::ensure_private_dir(&dir).unwrap();
    dir
}

/// The one key directory a service creates for the canonical vault.
pub fn state_dir(env: &Env) -> PathBuf {
    shards_host::core_service::state_dir(&env.vault).unwrap()
}

pub fn read_manifest(env: &Env) -> Option<Value> {
    let dir = state_dir(env);
    let text = std::fs::read_to_string(dir.join("core.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Wait until `core.json` names `proc`'s pid; panics with the captured output on timeout.
pub fn wait_manifest(env: &Env, proc: &mut Proc, within: Duration) -> Value {
    let until = Instant::now() + within;
    loop {
        if let Some(m) = read_manifest(env) {
            if m["pid"].as_u64() == Some(u64::from(proc.pid())) {
                return m;
            }
        }
        if let Some(status) = proc.child.try_wait().unwrap() {
            panic!("service exited early ({status})\n{}", proc.output());
        }
        if Instant::now() > until {
            panic!(
                "no manifest for pid {} within {within:?}\n{}",
                proc.pid(),
                proc.output()
            );
        }
        std::thread::sleep(POLL);
    }
}

/// Where a client connects.
#[derive(Debug, Clone)]
pub enum Endpoint {
    Unix(PathBuf),
    Tcp(u16),
}

/// The port of a loopback `listener` URL.
pub fn listener_port(manifest: &Value) -> u16 {
    let listener = manifest["listener"].as_str().unwrap();
    listener
        .strip_prefix("http://127.0.0.1:")
        .unwrap_or_else(|| panic!("listener is a loopback URL: {listener}"))
        .parse()
        .unwrap()
}

/// The endpoint a client resolves from the manifest: `socket` when set, else the loopback
/// `listener`.
pub fn endpoint(manifest: &Value) -> Endpoint {
    match manifest["socket"].as_str() {
        Some(socket) => Endpoint::Unix(PathBuf::from(socket)),
        None => Endpoint::Tcp(listener_port(manifest)),
    }
}

/// One raw HTTP/1.1 request; answers the status code and the body parsed as JSON.
pub fn http(
    ep: &Endpoint,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, Value) {
    match ep {
        Endpoint::Tcp(port) => {
            let stream = TcpStream::connect(("127.0.0.1", *port)).unwrap();
            stream.set_read_timeout(Some(DEADLINE)).unwrap();
            exchange(
                stream,
                &format!("127.0.0.1:{port}"),
                method,
                path,
                headers,
                body,
            )
        }
        Endpoint::Unix(socket) => {
            let stream = UnixStream::connect(socket)
                .unwrap_or_else(|e| panic!("connect {}: {e}", socket.display()));
            stream.set_read_timeout(Some(DEADLINE)).unwrap();
            exchange(stream, "localhost", method, path, headers, body)
        }
    }
}

/// Write one request on `stream` and read the whole response.
pub fn exchange<S: Read + Write>(
    mut stream: S,
    host: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, Value) {
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    if path.starts_with("/api/call") || path == "/api/capabilities" {
        if !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-shards-protocol"))
        {
            req.push_str(&format!(
                "x-shards-protocol: {}\r\n",
                shards::core_client::PROTOCOL
            ));
        }
        if !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-shards-version"))
        {
            req.push_str(&format!(
                "x-shards-version: {}\r\n",
                env!("CARGO_PKG_VERSION")
            ));
        }
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    parse_response(&raw)
}

pub fn parse_response(raw: &str) -> (u16, Value) {
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {raw}"));
    let json = serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.to_string()));
    (status, json)
}

pub fn health(ep: &Endpoint) -> (u16, Value) {
    http(ep, "GET", "/api/health", &[], "")
}

pub fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777
}

pub fn task_files(env: &Env) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "md") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&env.vault.join("tasks"), &mut out);
    out
}
