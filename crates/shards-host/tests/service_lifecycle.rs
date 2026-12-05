//! The `--service` lifecycle through the real binary: one core per vault under a kernel flock,
//! a manifest that names the live endpoint, the JSON health probe and the protocol header.
//!
//! Every test runs in its own temp dir with its own `$XDG_RUNTIME_DIR` and `$HOME`, an
//! ephemeral port, and explicit `--config` / `--vault`, so it never touches `~/.shards` or 7878.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

const DEADLINE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    vault: PathBuf,
    config: PathBuf,
    xdg: PathBuf,
    home: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let vault = root.join("vault");
    let xdg = root.join("xdg");
    let home = root.join("home");
    for d in [&vault, &xdg, &home] {
        std::fs::create_dir_all(d).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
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
        root,
        vault,
        config,
        xdg,
        home,
    }
}

/// A child process killed on drop, with its stdout/stderr captured to files.
struct Proc {
    child: Child,
    out: PathBuf,
    err: PathBuf,
}

impl Proc {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn output(&self) -> String {
        format!(
            "--- stdout ---\n{}\n--- stderr ---\n{}",
            std::fs::read_to_string(&self.out).unwrap_or_default(),
            std::fs::read_to_string(&self.err).unwrap_or_default()
        )
    }

    /// Wait for exit within the deadline; panics with the captured output on timeout.
    fn wait(&mut self) -> std::process::ExitStatus {
        let until = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            if Instant::now() > until {
                let _ = self.child.kill();
                panic!(
                    "process did not exit within {DEADLINE:?}\n{}",
                    self.output()
                );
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

fn run(env: &Env, label: &str, args: &[&str]) -> Proc {
    let out = env.root.join(format!("{label}.out"));
    let err = env.root.join(format!("{label}.err"));
    let child = Command::new(env!("CARGO_BIN_EXE_shards-host"))
        .args(args)
        .arg("--config")
        .arg(&env.config)
        .arg("--vault")
        .arg(&env.vault)
        .env("XDG_RUNTIME_DIR", &env.xdg)
        .env("HOME", &env.home)
        .env_remove("SHARDS_HOST_PORT")
        .env_remove("SHARDS_HOST_TOKEN_FILE")
        .env_remove("SHARDS_CONFIG_PATH")
        .env_remove("SHARDS_VAULT")
        .env_remove("SHARDS_AGENT")
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out).unwrap())
        .stderr(std::fs::File::create(&err).unwrap())
        .spawn()
        .unwrap();
    Proc { child, out, err }
}

fn service(env: &Env, label: &str) -> Proc {
    run(env, label, &["--service"])
}

/// `$XDG_RUNTIME_DIR/shards/<key>/`: the one key directory a service created.
fn state_dir(env: &Env) -> PathBuf {
    let base = env.xdg.join("shards");
    let dirs: Vec<PathBuf> = std::fs::read_dir(&base)
        .map(|it| it.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    assert_eq!(dirs.len(), 1, "one state dir per vault: {dirs:?}");
    dirs.into_iter().next().unwrap()
}

fn read_manifest(env: &Env) -> Option<Value> {
    let base = env.xdg.join("shards");
    let dir = std::fs::read_dir(&base).ok()?.flatten().next()?.path();
    let text = std::fs::read_to_string(dir.join("core.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Wait until `core.json` names `proc`'s pid; panics with the captured output on timeout.
fn wait_manifest(env: &Env, proc: &mut Proc, within: Duration) -> Value {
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

/// The endpoint a client resolves from the manifest: `socket` when set (card 2), else the
/// port of the loopback `listener`.
fn endpoint_port(manifest: &Value) -> u16 {
    assert!(
        manifest["socket"].is_null(),
        "no socket listener yet: {manifest}"
    );
    let listener = manifest["listener"].as_str().unwrap();
    listener
        .strip_prefix("http://127.0.0.1:")
        .unwrap_or_else(|| panic!("listener is a loopback URL: {listener}"))
        .parse()
        .unwrap()
}

/// One raw HTTP/1.1 request; answers the status code and the body parsed as JSON.
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(DEADLINE)).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {raw}"));
    let json = serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.to_string()));
    (status, json)
}

fn health(port: u16) -> (u16, Value) {
    http(port, "GET", "/api/health", &[], "")
}

fn task_files(env: &Env) -> Vec<PathBuf> {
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

#[test]
fn a_second_service_on_the_same_vault_names_the_owner_and_exits_0() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let port = endpoint_port(&manifest);
    assert_eq!(health(port).0, 200);

    let mut b = service(&env, "b");
    let status = b.wait();
    assert!(
        status.success(),
        "the loser exits 0: {status}\n{}",
        b.output()
    );
    let said = b.output();
    assert!(
        said.contains(&format!("pid {}", a.pid())) && said.contains("already running"),
        "the loser names the owner's pid:\n{said}"
    );
    assert!(
        a.child.try_wait().unwrap().is_none(),
        "the owner keeps running"
    );
    assert_eq!(health(port).0, 200, "the owner still answers");
    assert_eq!(
        read_manifest(&env).unwrap()["pid"].as_u64(),
        Some(u64::from(a.pid())),
        "the loser touched nothing"
    );
}

#[test]
fn a_sigkilled_core_is_replaced_without_a_ttl_wait() {
    let env = env();
    let mut a = service(&env, "a");
    wait_manifest(&env, &mut a, DEADLINE);
    let old = a.pid();
    a.child.kill().unwrap();
    a.wait();

    let mut c = service(&env, "c");
    let manifest = wait_manifest(&env, &mut c, Duration::from_secs(1));
    assert_ne!(manifest["pid"].as_u64(), Some(u64::from(old)));
    assert_eq!(health(endpoint_port(&manifest)).0, 200);
}

#[test]
fn health_is_json_naming_the_core() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let (status, h) = health(endpoint_port(&manifest));
    assert_eq!(status, 200, "{h}");
    assert_eq!(h["ok"], true, "{h}");
    assert_eq!(h["version"], env!("CARGO_PKG_VERSION"), "{h}");
    assert_eq!(h["protocol"], 1, "{h}");
    assert_eq!(h["pid"].as_u64(), Some(u64::from(a.pid())), "{h}");
    assert_eq!(
        h["vault"].as_str().map(PathBuf::from),
        Some(std::fs::canonicalize(&env.vault).unwrap()),
        "{h}"
    );
    assert!(
        h["started_at"].as_str().is_some_and(|s| !s.is_empty()),
        "{h}"
    );
    assert!(h["uptime_ms"].is_u64(), "{h}");
    assert_eq!(h["in_flight"], 0, "{h}");
    assert!(h["idle_ms"].is_u64(), "{h}");

    // The manifest carries exactly the documented keys, in order.
    let keys: Vec<&str> = manifest
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "pid",
            "version",
            "protocol",
            "socket",
            "listener",
            "started_at",
            "vault",
            "in_flight"
        ]
    );
    assert_eq!(manifest["vault"], h["vault"]);
    assert_eq!(manifest["started_at"], h["started_at"]);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = state_dir(&env);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        for f in ["core.lock", "core.json", "core.http-token"] {
            assert_eq!(mode(&dir.join(f)), 0o600, "{f}");
        }
        assert!(!dir.join("core.token").exists(), "no network bearer yet");
    }
}

#[test]
fn a_foreign_protocol_is_refused_before_dispatch() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let port = endpoint_port(&manifest);
    let token = std::fs::read_to_string(state_dir(&env).join("core.http-token")).unwrap();
    let body = r#"{"title":"Never written"}"#;
    let call = |protocol: &str| {
        http(
            port,
            "POST",
            "/api/call/shards_task_new",
            &[
                ("x-shards-client", "1"),
                ("x-shards-token", token.trim()),
                ("x-shards-protocol", protocol),
            ],
            body,
        )
    };

    let (status, refusal) = call("2");
    assert_eq!(status, 409, "{refusal}");
    assert_eq!(refusal["kind"], "protocol_mismatch", "{refusal}");
    assert_eq!(refusal["code"], 1, "{refusal}");
    assert_eq!(
        refusal["message"], "core speaks protocol 1, client 2",
        "{refusal}"
    );
    assert!(
        task_files(&env).is_empty(),
        "not dispatched: {:?}",
        task_files(&env)
    );

    let (status, ok) = call("1");
    assert_eq!(status, 200, "{ok}");
    assert_eq!(task_files(&env).len(), 1, "{ok}");
}

#[test]
fn shutdown_stops_the_core_and_leaves_nothing_behind() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let dir = state_dir(&env);

    let mut ep = run(&env, "endpoint", &["--print-endpoint"]);
    assert!(ep.wait().success(), "{}", ep.output());
    let printed = std::fs::read_to_string(&ep.out).unwrap();
    assert_eq!(printed.trim(), manifest["listener"].as_str().unwrap());

    let mut stop = run(&env, "stop", &["--shutdown"]);
    assert!(stop.wait().success(), "{}", stop.output());
    let status = a.wait();
    assert!(status.success(), "a clean exit: {status}\n{}", a.output());
    assert!(!dir.join("core.json").exists(), "manifest removed");
    assert!(!dir.join("core.http-token").exists(), "token removed");

    // Idempotent: no core, nothing to stop.
    let mut again = run(&env, "again", &["--shutdown"]);
    assert!(again.wait().success(), "{}", again.output());
    assert!(
        again.output().contains("no core running"),
        "{}",
        again.output()
    );

    let mut none = run(&env, "none", &["--print-endpoint"]);
    assert_eq!(none.wait().code(), Some(1), "{}", none.output());
    assert!(
        none.output().contains("no core running"),
        "{}",
        none.output()
    );
}

#[test]
fn sigterm_exits_cleanly_and_releases_everything() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let port = endpoint_port(&manifest);
    let dir = state_dir(&env);

    // Shutdown is guarded like a call: no client header or token, no shutdown.
    let (status, _) = http(port, "POST", "/api/shutdown", &[], "");
    assert_eq!(status, 403);
    let (status, _) = http(
        port,
        "POST",
        "/api/shutdown",
        &[("x-shards-client", "1")],
        "",
    );
    assert_eq!(status, 401);
    assert_eq!(health(port).0, 200, "still serving");

    let term = Command::new("kill")
        .args(["-TERM", &a.pid().to_string()])
        .status()
        .unwrap();
    assert!(term.success());
    let status = a.wait();
    assert!(status.success(), "a clean exit: {status}\n{}", a.output());
    assert!(!dir.join("core.json").exists(), "manifest removed");
    assert!(!dir.join("core.http-token").exists(), "token removed");

    let mut next = service(&env, "next");
    wait_manifest(&env, &mut next, Duration::from_secs(1));
}

#[test]
fn shutdown_clears_a_sigkilled_cores_manifest() {
    let env = env();
    let mut a = service(&env, "a");
    wait_manifest(&env, &mut a, DEADLINE);
    let dir = state_dir(&env);
    a.child.kill().unwrap();
    a.wait();
    assert!(
        dir.join("core.json").exists(),
        "SIGKILL leaves the manifest"
    );

    let mut stop = run(&env, "stop", &["--shutdown"]);
    assert!(stop.wait().success(), "{}", stop.output());
    assert!(
        stop.output().contains("removed stale core manifest"),
        "{}",
        stop.output()
    );
    assert!(!dir.join("core.json").exists());
    assert!(!dir.join("core.http-token").exists());
}

#[test]
fn a_service_without_a_config_reports_it_and_exits_2() {
    let env = env();
    let missing = env.root.join("missing.toml");
    let out = Command::new(env!("CARGO_BIN_EXE_shards-host"))
        .args(["--service", "--config"])
        .arg(&missing)
        .env("XDG_RUNTIME_DIR", &env.xdg)
        .env("HOME", &env.home)
        .env_remove("SHARDS_VAULT")
        .env_remove("SHARDS_CONFIG_PATH")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("no config found at"), "{err}");
    assert!(
        std::fs::read_dir(&env.xdg).unwrap().next().is_none(),
        "no state dir keyed on a guess"
    );
}
