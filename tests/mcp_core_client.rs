//! The stdio MCP as a resident-core consumer, proven with the real `shards-mcp`, `shards` and
//! `shards-host` binaries on a cold state: own `HOME`, own `XDG_RUNTIME_DIR`, `shards-host`
//! found beside `shards-mcp`.
//!
//! Every test drives child processes only and stops the cores it caused when it drops.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};
use shards::core_client::vault_digest;
use tempfile::TempDir;

/// `shards-host` beside the binaries under test, built once when absent: `cargo test -p shards`
/// does not build another package's binary.
fn host_bin() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let host = common::host_bin();
            if !host.is_file() {
                let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
                    .parent()
                    .expect("CARGO_TARGET_TMPDIR is <target-dir>/tmp")
                    .to_path_buf();
                let profile = host.parent().unwrap().to_path_buf();
                let mut cmd = Command::new(env!("CARGO"));
                cmd.args([
                    "build",
                    "--locked",
                    "-q",
                    "-p",
                    "shards-host",
                    "--bin",
                    "shards-host",
                ])
                .arg("--target-dir")
                .arg(&target)
                .current_dir(env!("CARGO_MANIFEST_DIR"));
                if profile.file_name().and_then(|n| n.to_str()) == Some("release") {
                    cmd.arg("--release");
                }
                if let Some(triple) = profile.parent().filter(|dir| *dir != target) {
                    if let Some(name) = triple.file_name() {
                        cmd.arg("--target").arg(name);
                    }
                }
                assert!(cmd.status().unwrap().success(), "build shards-host");
            }
            assert!(host.is_file(), "no shards-host at {}", host.display());
            host
        })
        .clone()
}

struct Fixture {
    root: TempDir,
    vault: PathBuf,
    config: PathBuf,
    home: PathBuf,
    runtime: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        host_bin();
        // A short root under `/tmp`: the core socket must fit `sun_path`.
        let root = tempfile::Builder::new()
            .prefix("mc-")
            .tempdir_in("/tmp")
            .unwrap();
        let vault = root.path().join("vault");
        let home = root.path().join("home");
        let runtime = root.path().join("rt");
        for dir in [&vault, &home, &runtime] {
            std::fs::create_dir(dir).unwrap();
        }
        let config = root.path().join("config.toml");
        std::fs::write(
            &config,
            format!(
                "[core]\nvault_path = {:?}\nagent = \"test-agent\"\n\n[tasks]\ncollections = []\n",
                vault.to_str().unwrap()
            ),
        )
        .unwrap();
        Self {
            root,
            vault,
            config,
            home,
            runtime,
        }
    }

    fn env(&self, cmd: &mut Command, mode: &str) {
        cmd.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_DATA_HOME", self.root.path().join("xdg-data"))
            .env("SHARDS_KEYCHAIN", "none")
            .env("SHARDS_CONFIG_PATH", &self.config)
            .env("SHARDS_CORE", mode);
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            cmd.env("LLVM_PROFILE_FILE", profile);
        }
    }

    /// `shards-mcp` under `mode`, with stdin and stdout piped.
    fn mcp(&self, mode: &str) -> Session {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_shards-mcp"));
        self.env(&mut cmd, mode);
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut session = Session {
            child,
            stdin,
            stdout,
            next: 0,
        };
        let init = session.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
        );
        assert!(init["result"]["serverInfo"].is_object(), "{init}");
        session
    }

    /// One linked `shards --json` verb.
    fn linked(&self, args: &[&str]) -> Json {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_shards"));
        self.env(&mut cmd, "off");
        let out = cmd.args(args).arg("--json").output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn run_dir(&self) -> PathBuf {
        self.home.join(".shards").join("run")
    }

    fn digest(&self) -> String {
        vault_digest(&self.vault).unwrap()
    }

    fn manifest(&self) -> Option<Json> {
        let entries = std::fs::read_dir(self.runtime.join("shards")).ok()?;
        entries
            .flatten()
            .find_map(|e| std::fs::read_to_string(e.path().join("core.json")).ok())
            .map(|text| serde_json::from_str(&text).unwrap())
    }

    fn core_pid(&self) -> u32 {
        let manifest = self.manifest().expect("a core manifest");
        u32::try_from(manifest["pid"].as_u64().unwrap()).unwrap()
    }

    /// The core's own `GET /api/health`, read raw over its socket so the legacy activity fields
    /// (`idle_ms`, `uptime_ms`) are visible.
    fn health(&self) -> Json {
        let digest = self.digest();
        let run = self.run_dir();
        let token =
            std::fs::read_to_string(run.join(format!("shards-{digest}.core.token"))).unwrap();
        let mut stream =
            UnixStream::connect(run.join(format!("shards-{digest}.core.sock"))).unwrap();
        write!(
            stream,
            "GET /api/health HTTP/1.1\r\nhost: localhost\r\nx-shards-protocol: 1\r\n\
             x-shards-client: {}\r\nx-shards-vault: {digest}\r\nx-shards-token: {}\r\n\
             connection: close\r\n\r\n",
            env!("CARGO_PKG_VERSION"),
            token.trim()
        )
        .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (_, body) = reply.split_once("\r\n\r\n").expect("an HTTP reply");
        serde_json::from_str(body).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if !self.runtime.join("shards").exists() {
            return;
        }
        let _ = Command::new(host_bin())
            .env_clear()
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .arg("--shutdown")
            .arg("--config")
            .arg(&self.config)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: i64,
}

impl Session {
    /// Send one request and return its response line, raw.
    fn raw(&mut self, method: &str, params: Json) -> String {
        self.next += 1;
        let line = json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
        let mut reply = String::new();
        self.stdout.read_line(&mut reply).unwrap();
        assert!(!reply.is_empty(), "the server closed stdout");
        reply
    }

    fn request(&mut self, method: &str, params: Json) -> Json {
        serde_json::from_str(&self.raw(method, params)).unwrap()
    }

    fn tool(&mut self, name: &str, arguments: Json) -> Json {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }

    fn finish(mut self) -> String {
        drop(self.stdin);
        let mut rest = String::new();
        let _ = self.stdout.read_to_string(&mut rest);
        let out = self.child.wait_with_output().unwrap();
        assert!(out.status.success(), "the server exited {}", out.status);
        String::from_utf8_lossy(&out.stderr).into_owned()
    }
}

fn alive(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .output()
        .is_ok_and(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            out.status.success() && !stat.trim().is_empty() && !stat.trim().starts_with('Z')
        })
}

fn wait_for(what: &str, budget: Duration, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + budget;
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

/// (1) A `tools/call` succeeds through `shards-mcp` against the core it spawned at
/// `initialize`.
#[test]
fn a_tools_call_succeeds_through_the_resident_core() {
    let fx = Fixture::new();
    assert!(fx.manifest().is_none(), "cold state");
    let mut session = fx.mcp("auto");
    let pid = fx.core_pid();
    assert!(alive(pid), "initialize spawned the core");

    let created = session.tool("shards_task_new", json!({"title": "through the core"}));
    assert!(created["result"].get("isError").is_none(), "{created}");
    let id = created["result"]["structuredContent"]["id"]
        .as_str()
        .unwrap();
    let listed = session.tool("shards_task_list", json!({}));
    assert!(
        listed["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(id),
        "{listed}"
    );
    assert_eq!(fx.core_pid(), pid, "one core served the session");
    assert_eq!(session.finish(), "", "a reachable core prints nothing");
}

/// (2) The core executed the call, not the MCP process: the core's own activity clock moved,
/// and the reply is byte-identical to the linked (`SHARDS_CORE=off`) reply for the same vault.
#[test]
fn the_core_serves_the_call_and_its_bytes_match_the_linked_reply() {
    let fx = Fixture::new();
    fx.linked(&["task", "new", "first"]);
    fx.linked(&["task", "new", "second"]);
    fx.linked(&["note", "new", "a note", "--body", "note body"]);

    let mut linked = fx.mcp("off");
    assert!(fx.manifest().is_none(), "SHARDS_CORE=off spawns no core");
    let linked_list = linked.raw(
        "tools/call",
        json!({"name": "shards_task_list", "arguments": {}}),
    );
    let linked_notes = linked.raw(
        "tools/call",
        json!({"name": "shards_note_list", "arguments": {}}),
    );
    let linked_missing = linked.raw(
        "tools/call",
        json!({"name": "shards_task_get", "arguments": {"id": "t-missing"}}),
    );
    linked.finish();
    assert!(fx.manifest().is_none(), "SHARDS_CORE=off spawns no core");

    let mut session = fx.mcp("auto");
    let pid = fx.core_pid();
    // Let the core's idle clock run, then prove a call resets it: only `/api/call` (or an
    // events subscriber, which nothing opens here) counts as core activity.
    std::thread::sleep(Duration::from_millis(1500));
    let before = fx.health();
    assert!(before["idle_ms"].as_u64().unwrap() >= 1400, "{before}");

    let core_list = session.raw(
        "tools/call",
        json!({"name": "shards_task_list", "arguments": {}}),
    );
    let after = fx.health();
    assert!(
        after["idle_ms"].as_u64().unwrap() < 1000,
        "the core served the call: {before} -> {after}"
    );
    let core_notes = session.raw(
        "tools/call",
        json!({"name": "shards_note_list", "arguments": {}}),
    );
    let core_missing = session.raw(
        "tools/call",
        json!({"name": "shards_task_get", "arguments": {"id": "t-missing"}}),
    );
    assert_eq!(fx.core_pid(), pid);
    session.finish();

    assert_eq!(core_list, linked_list, "task list bytes");
    assert_eq!(core_notes, linked_notes, "note list bytes");
    assert_eq!(core_missing, linked_missing, "domain error bytes");
    let missing: Json = serde_json::from_str(&core_missing).unwrap();
    assert_eq!(missing["result"]["isError"], true, "{missing}");
}

/// (3) A core killed mid-session makes the next `tools/call` answer `core_unavailable`,
/// naming the socket, without resending it; the following call reaches the respawned core.
#[test]
fn a_killed_core_fails_one_call_and_the_next_reaches_the_respawned_core() {
    let fx = Fixture::new();
    let mut session = fx.mcp("auto");
    let first = session.tool("shards_task_list", json!({}));
    assert!(first["result"].get("isError").is_none(), "{first}");

    let pid = fx.core_pid();
    let status = Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    wait_for("the killed core to exit", Duration::from_secs(5), || {
        !alive(pid)
    });

    let failed = session.tool("shards_task_new", json!({"title": "never resent"}));
    assert_eq!(failed["result"]["isError"], true, "{failed}");
    let envelope: Json =
        serde_json::from_str(failed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(envelope["kind"], "core_unavailable", "{envelope}");
    let message = envelope["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("shards-{}.core.sock", fx.digest())),
        "the envelope names the socket: {message}"
    );

    let next = session.tool("shards_task_list", json!({}));
    assert!(next["result"].get("isError").is_none(), "{next}");
    assert!(
        !next["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("never resent"),
        "the failed write was never resent: {next}"
    );
    let respawned = fx.core_pid();
    assert_ne!(respawned, pid, "a new core serves the vault");
    assert!(alive(respawned));
    session.finish();
}
