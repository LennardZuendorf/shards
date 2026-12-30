//! The daemon's background sync through the real binaries against an in-process fake hub. One
//! loop second is 100 ms here: fallback 6 s, or 60 s while the stream is up and nothing waits to
//! be sent again, ping 3 s, silence 9 s. The merge itself is tested with the hub. Needs
//! `cargo build -p shards --bins`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output, Stdio};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;
use tokio_tungstenite::tungstenite::{self, Message};

#[derive(Default)]
struct Hub {
    rev: u64,
    records: BTreeMap<String, (u64, String)>,
    vault: Option<Value>,
    requests: usize,
    /// Requests fail and sockets close.
    down: bool,
    /// `/sync` answers only after this long.
    stall: Duration,
    /// Claims by `tester` go to this agent.
    winner: Option<String>,
    syncs: usize,
    todoist_runs: usize,
    streams: usize,
    /// The stream upgrade is answered with this HTTP status.
    refuse_stream: Option<u16>,
    refused: usize,
    /// Streams up to this number stay open and say nothing.
    silent: usize,
    /// A change whose text holds this is never taken.
    unwanted: Option<(&'static str, Rejection)>,
    /// `/sync` requests that carried such a change.
    unwanted_seen: usize,
    /// Pause a vault setup after the local config revision has been captured.
    pause_vault_put: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

#[derive(Clone, Copy)]
enum Rejection {
    /// The whole request is turned down and nothing is stored.
    Refused,
    /// The change alone is answered `invalid`.
    Invalid,
}

impl Hub {
    fn put(&mut self, key: &str, text: String) {
        self.rev += 1;
        self.records.insert(key.to_string(), (self.rev, text));
    }

    fn text(&self, key: &str) -> String {
        self.records
            .get(key)
            .map_or_else(String::new, |(_, t)| t.clone())
    }

    fn respond(&mut self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        self.requests += 1;
        match (method, path) {
            ("GET", "/health") => (200, json!({})),
            ("GET", "/admin/vault") => (200, self.vault.clone().unwrap_or(Value::Null)),
            ("PUT", "/admin/vault") => {
                self.vault = Some(body.clone());
                (200, body.clone())
            }
            ("GET", "/admin/tokens") => (200, json!([])),
            ("POST", "/admin/tokens") => (201, json!({ "id": "1", "token": "device-secret" })),
            ("PUT", "/sync/todoist") => (200, json!({})),
            ("PUT", "/admin/todoist/credential") => {
                assert_eq!(body["token"], "fixture-todoist-secret");
                (
                    200,
                    json!({"present":true,"source":"managed","writable":true}),
                )
            }
            ("POST", "/sync/todoist/run") => {
                self.todoist_runs += 1;
                (202, json!({}))
            }
            ("POST", "/sync") => {
                self.syncs += 1;
                let unwanted = self.unwanted;
                let is_unwanted = |change: &Value| {
                    let text = change["text"].as_str().unwrap_or_default();
                    unwanted.is_some_and(|(mark, _)| text.contains(mark))
                };
                let carried = body["changes"].as_array().into_iter().flatten();
                if carried.clone().any(is_unwanted) {
                    self.unwanted_seen += 1;
                    if let Some((_, Rejection::Refused)) = unwanted {
                        return (400, json!({}));
                    }
                }
                let mut results = Vec::new();
                for change in body["changes"].as_array().into_iter().flatten() {
                    let key = change["key"].as_str().unwrap();
                    let text = change["text"].as_str().unwrap_or_default().to_string();
                    let claim = "claimed_by: tester";
                    if is_unwanted(change) {
                        results.push(json!({ "key": key, "status": "invalid", "message": "no" }));
                        continue;
                    }
                    match &self.winner {
                        Some(winner) if text.contains(claim) => {
                            let winner = winner.clone();
                            let theirs = text.replace(claim, &format!("claimed_by: {winner}"));
                            self.put(key, theirs);
                            results.push(
                                json!({ "key": key, "status": "claim_lost", "holder": winner }),
                            );
                        }
                        _ => {
                            self.put(key, text);
                            results.push(json!({ "key": key, "status": "accepted" }));
                        }
                    }
                }
                let since = body["since"].as_u64().unwrap();
                let mut records: Vec<Value> = self
                    .records
                    .iter()
                    .filter(|(_, (rev, _))| *rev > since)
                    .map(|(key, (rev, text))| json!({ "key": key, "rev": rev, "text": text }))
                    .collect();
                records.sort_by_key(|r| r["rev"].as_u64());
                (
                    200,
                    json!({ "rev": self.rev, "epoch": "e1", "results": results,
                            "records": records }),
                )
            }
            _ => (404, json!({})),
        }
    }
}

#[derive(Clone)]
struct FakeHub {
    url: String,
    state: Arc<Mutex<Hub>>,
}

impl FakeHub {
    fn new() -> FakeHub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state: Arc<Mutex<Hub>> = Arc::default();
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        FakeHub { url, state }
    }

    fn state(&self) -> MutexGuard<'_, Hub> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn serve(stream: TcpStream, state: &Mutex<Hub>) {
    let lock = || state.lock().unwrap_or_else(|e| e.into_inner());
    if lock().down {
        return;
    }
    let mut head = [0u8; 64];
    let Ok(n) = stream.peek(&mut head) else {
        return;
    };
    if head[..n].starts_with(b"GET /sync/stream") {
        return socket(stream, state);
    }
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut bytes = vec![0; length];
    if reader.read_exact(&mut bytes).is_err() {
        return;
    }
    let stall = lock().stall;
    if path == "/sync" {
        std::thread::sleep(stall);
    }
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if method == "PUT" && path == "/admin/vault" {
        let pause = lock().pause_vault_put.take();
        if let Some((started, resume)) = pause {
            started.send(()).unwrap();
            resume.recv_timeout(DEADLINE).unwrap();
        }
    }
    let (status, reply) = lock().respond(&method, &path, &body);
    let text = reply.to_string();
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{text}",
        text.len()
    );
}

fn socket(stream: TcpStream, state: &Mutex<Hub>) {
    use tungstenite::handshake::server::{ErrorResponse, Request, Response};
    let lock = || state.lock().unwrap_or_else(|e| e.into_inner());
    // The large error type is the library's callback signature.
    #[allow(clippy::result_large_err)]
    let check = |request: &Request, response: Response| {
        let mut hub = lock();
        if let Some(status) = hub.refuse_stream {
            hub.refused += 1;
            let mut refusal = ErrorResponse::new(None);
            *refusal.status_mut() = tungstenite::http::StatusCode::from_u16(status).unwrap();
            return Err(refusal);
        }
        match request.headers().get("authorization") {
            Some(value) if value.as_bytes() == b"Bearer device-secret" => Ok(response),
            _ => Err(ErrorResponse::new(None)),
        }
    };
    let Ok(mut socket) = tungstenite::accept_hdr(stream, check) else {
        return;
    };
    socket
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let me = {
        let mut hub = lock();
        hub.streams += 1;
        hub.streams
    };
    let mut announced = None;
    loop {
        let (down, silent, rev) = {
            let hub = lock();
            (hub.down, me <= hub.silent, hub.rev)
        };
        if down {
            return;
        }
        if silent {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        if announced != Some(rev) {
            announced = Some(rev);
            let text = json!({ "rev": rev }).to_string();
            if socket.send(Message::text(text)).is_err() {
                return;
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) if text.as_str() == "ping" => {
                let _ = socket.send(Message::text("pong"));
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    }
}

/// A command that waits for something that never comes fails its test, not the whole job.
const CLI_LIMIT: Duration = Duration::from_secs(60);

struct Laptop {
    daemon: Proc,
    hub: FakeHub,
    env: Env,
}

impl Laptop {
    fn unlinked(vars: &[(&str, &str)]) -> Laptop {
        let env = env();
        std::fs::write(
            &env.config,
            format!(
                "[core]\nvault_path = \"{}\"\nme = \"tester\"\nagent = \"tester\"\n\
                 timezone = \"UTC\"\n\n[tasks]\ncollections = [\"tester\", \"other\"]\n",
                env.vault.display()
            ),
        )
        .unwrap();
        let mut all = vec![("SHARDS_SYNC_UNIT_MS", "100"), ("SHARDS_TRASH", "vault")];
        all.extend_from_slice(vars);
        let all: Vec<(&str, &OsStr)> = all.iter().map(|(k, v)| (*k, OsStr::new(*v))).collect();
        let mut daemon = run_with(&env, "daemon", &["--service"], &all);
        wait_manifest(&env, &mut daemon, DEADLINE);
        Laptop {
            daemon,
            hub: FakeHub::new(),
            env,
        }
    }

    /// Linked, with the stream up.
    fn new() -> Laptop {
        let laptop = Laptop::unlinked(&[]);
        laptop.link();
        laptop
    }

    /// Linked, with a loop second of 20 ms: fallback 1.2 s or 12 s, silence 1.8 s.
    fn quick() -> Laptop {
        let laptop = Laptop::unlinked(&[("SHARDS_SYNC_UNIT_MS", "20")]);
        laptop.link();
        laptop
    }

    fn link(&self) {
        let url = self.hub.url.clone();
        self.ok(&["sync", "setup", "--hub", &url, "--device", "air"]);
        until("the stream to connect", 3, || self.hub.state().streams > 0);
    }

    fn cli(&self, args: &[&str]) -> Output {
        let exe = std::env::current_exe().unwrap();
        let bin = exe.parent().unwrap().parent().unwrap().join("shards");
        let mut child = Command::new(bin)
            .args(args)
            .env("HOME", &self.env.home)
            .env("XDG_RUNTIME_DIR", &self.env.xdg)
            .env("SHARDS_CONFIG_PATH", &self.env.config)
            .env("SHARDS_VAULT", &self.env.vault)
            .env("SHARDS_HUB_ADMIN_SECRET", "admin")
            .env_remove("SHARDS_AGENT")
            .env_remove("SHARDS_SYNC_TOKEN")
            // With no keychain in this `HOME`, macOS would open a dialog and wait for an answer.
            .env("SHARDS_KEYCHAIN", "none")
            .env_remove("SHARDS_KEYCHAIN_FAKE_DIR")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run the real shards CLI");
        let deadline = Instant::now() + CLI_LIMIT;
        while child.try_wait().expect("wait for the CLI").is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("{args:?} did not finish\n{}", self.daemon.output());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        child.wait_with_output().expect("read the CLI's output")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.cli(args);
        assert!(
            out.status.success(),
            "{args:?}: {}{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
            self.daemon.output()
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn new_task(&self, title: &str) -> String {
        self.ok(&["--quiet", "task", "new", title])
            .trim()
            .to_string()
    }

    fn file(&self, id: &str) -> String {
        let path = self.env.vault.join("tasks/open").join(format!("{id}.md"));
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// A task both sides already hold.
    fn synced_task(&self, title: &str) -> String {
        let id = self.new_task(title);
        until("the new task to reach the hub", 3, || {
            !self.hub.state().text(&id).is_empty()
        });
        id
    }

    /// `/sync` requests made during a quiet `window`.
    fn syncs_during(&self, window: Duration) -> usize {
        let before = self.hub.state().syncs;
        std::thread::sleep(window);
        self.hub.state().syncs - before
    }

    fn settle(&self) {
        self.quiet_for(Duration::from_millis(600));
    }

    fn quiet_for(&self, window: Duration) {
        until("the passes to stop", 10, || self.syncs_during(window) == 0);
    }
}

fn until(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

fn task(id: &str, title: &str) -> String {
    let line = format!("- [ ] {title} 🆔 {id}");
    let digest = shards::domain::taskline::digest(&line);
    format!(
        "---\nid: {id}\ntype: task\ntitle: {title}\ntags: []\ncreated: 2026-01-01T00:00:00Z\n\
         updated: 2026-01-02T00:00:00Z\nrelated: []\nstatus: open\nline_digest: {digest}\n\
         ---\n\n{line}\n"
    )
}

#[test]
fn changes_travel_both_ways_without_a_command_and_passes_stop() {
    let laptop = Laptop::new();
    laptop.settle();

    let announced = Instant::now();
    laptop.hub.state().put("t-HUB1", task("t-HUB1", "Cloud"));
    until("the announced task", 2, || {
        laptop.file("t-HUB1").contains("Cloud")
    });
    // Well before the 60 s fallback: the stream brought it.
    assert!(announced.elapsed() < Duration::from_secs(2));
    // The pass wrote a file the watcher sees. One more empty pass, then quiet.
    assert!(laptop.syncs_during(Duration::from_secs(2)) <= 2);

    let path = laptop.env.vault.join("tasks/open/t-HUB1.md");
    let edited = laptop.file("t-HUB1").replace("Cloud", "Edited here");
    std::fs::write(path, edited).unwrap();
    until("the local edit", 3, || {
        laptop.hub.state().text("t-HUB1").contains("Edited here")
    });
    laptop.settle();
}

#[test]
fn a_hub_that_was_down_gets_the_edits_when_it_returns() {
    let laptop = Laptop::new();
    laptop.settle();
    laptop.hub.state().down = true;
    let id = laptop.new_task("Made while the hub was down");
    std::thread::sleep(Duration::from_secs(1));
    assert!(laptop.hub.state().text(&id).is_empty());
    laptop.hub.state().down = false;
    until("the retry", 9, || !laptop.hub.state().text(&id).is_empty());
    until("the stream to return", 9, || laptop.hub.state().streams > 1);
}

#[test]
fn a_stream_that_dies_silently_is_replaced() {
    let laptop = Laptop::new();
    {
        let mut hub = laptop.hub.state();
        hub.silent = hub.streams;
    }
    // 9 s of silence, then a reconnect.
    until("a new stream", 14, || laptop.hub.state().streams > 1);
    laptop.settle();
    laptop.hub.state().put("t-HUB1", task("t-HUB1", "Cloud"));
    until("the task over the new stream", 2, || {
        !laptop.file("t-HUB1").is_empty()
    });
}

#[test]
fn a_stream_failure_is_logged_once_per_reason_and_so_is_the_recovery() {
    let laptop = Laptop::unlinked(&[]);
    laptop.hub.state().refuse_stream = Some(426);
    let url = laptop.hub.url.clone();
    laptop.ok(&["sync", "setup", "--hub", &url, "--device", "air"]);
    let log = || std::fs::read_to_string(&laptop.daemon.err).unwrap_or_default();
    let lines = |what: &str| log().lines().filter(|l| l.contains(what)).count();
    // Waits grow from 100 ms, so several retries fail the same way.
    until("repeated refusals", 9, || laptop.hub.state().refused >= 3);
    assert_eq!(lines("sync stream: HTTP 426"), 1, "{}", log());

    laptop.hub.state().refuse_stream = Some(429);
    let seen = laptop.hub.state().refused;
    until("the new reason", 14, || {
        laptop.hub.state().refused >= seen + 2
    });
    assert_eq!(lines("sync stream: HTTP 429"), 1, "{}", log());

    laptop.hub.state().refuse_stream = None;
    until("the stream", 14, || laptop.hub.state().streams > 0);
    until("the recovery line", 3, || {
        lines("sync stream: connected again") == 1
    });
    assert_eq!(lines("sync stream:"), 3, "{}", log());
    assert!(!log().contains("device-secret"), "{}", log());
}

#[test]
fn linking_and_unlinking_apply_at_once_and_only_a_linked_daemon_stays() {
    let mut laptop = Laptop::unlinked(&[("SHARDS_CORE_IDLE_TIMEOUT", "2")]);
    laptop.link();
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        laptop.daemon.child.try_wait().unwrap().is_none(),
        "a linked daemon idled out\n{}",
        laptop.daemon.output()
    );
    laptop.ok(&["sync", "unlink"]);
    laptop.hub.state().put("t-HUB1", task("t-HUB1", "Cloud"));
    assert_eq!(laptop.syncs_during(Duration::from_secs(1)), 0);
    assert!(laptop.file("t-HUB1").is_empty());
    let exit = laptop.daemon.wait_within(Duration::from_secs(5));
    assert!(exit.success(), "{exit}");
}

#[test]
fn a_linked_daemon_stops_when_asked_even_mid_pass() {
    let mut laptop = Laptop::new();
    laptop.settle();
    laptop.hub.state().stall = Duration::from_secs(20);
    let before = laptop.hub.state().syncs;
    laptop.hub.state().put("t-HUB1", task("t-HUB1", "Cloud"));
    // The request is in the fake hub's stall, so it is not counted yet.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(laptop.hub.state().syncs, before);
    let asked = Instant::now();
    laptop.ok(&["daemon", "stop"]);
    laptop.daemon.wait();
    assert!(asked.elapsed() < Duration::from_secs(4));
}

#[test]
fn a_claim_is_put_to_the_hub_and_can_be_won_or_lost() {
    let laptop = Laptop::new();
    let won = laptop.synced_task("Won");
    let reply: Value =
        serde_json::from_str(&laptop.ok(&["task", "claim", &won, "--json"])).unwrap();
    assert!(reply.get("claim").is_none(), "{reply}");
    // Already on the hub when the command returns.
    assert!(laptop.hub.state().text(&won).contains("claimed_by: tester"));

    let lost = laptop.synced_task("Lost");
    laptop.hub.state().winner = Some("other".to_string());
    let out = laptop.cli(&["task", "claim", &lost, "--json"]);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(4), "{said}");
    assert!(said.contains("claim_conflict"), "{said}");
    assert!(said.contains("\"existing_owner\":\"other\""), "{said}");
    assert!(laptop.file(&lost).contains("claimed_by: other"));

    // The MCP dispatch the stdio server and the desktop use answers the same.
    let id = laptop.synced_task("Lost over MCP");
    let manifest = read_manifest(&laptop.env).unwrap();
    let (status, reply) = http(
        &endpoint(&manifest),
        "POST",
        "/api/call/shards_task_claim",
        &[("x-shards-client", "1")],
        &json!({ "task_id": id, "claimer": "tester" }).to_string(),
    );
    assert_eq!(status, 422, "{reply}");
    let message = reply["message"].as_str().unwrap();
    assert!(message.contains("claim_conflict"), "{message}");
    assert!(message.contains("other"), "{message}");
}

#[test]
fn a_claim_the_hub_cannot_answer_is_tentative_within_the_limit() {
    let laptop = Laptop::new();
    let slow = laptop.synced_task("Slow hub");
    laptop.settle();

    laptop.hub.state().stall = Duration::from_secs(30);
    let asked = Instant::now();
    let reply: Value =
        serde_json::from_str(&laptop.ok(&["task", "claim", &slow, "--json"])).unwrap();
    let took = asked.elapsed();
    assert_eq!(reply["claim"], "tentative", "{reply}");
    assert!(
        took > Duration::from_millis(2900) && took < Duration::from_secs(6),
        "{took:?}"
    );
    assert!(laptop.file(&slow).contains("claimed_by: tester"));
    // Nothing else waits for the hub.
    let asked = Instant::now();
    laptop.new_task("Not held up");
    assert!(asked.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_claim_with_no_hub_to_reach_is_tentative() {
    let laptop = Laptop::new();
    let id = laptop.synced_task("No hub");
    laptop.hub.state().down = true;
    let reply: Value = serde_json::from_str(&laptop.ok(&["task", "claim", &id, "--json"])).unwrap();
    assert_eq!(reply["claim"], "tentative", "{reply}");
    assert!(laptop.file(&id).contains("claimed_by: tester"));
}

fn admit_desktop(laptop: &Laptop, ep: &Endpoint) -> String {
    use shards_host::ui_session::{BOOTSTRAP_FILE, BOOTSTRAP_HEADER};
    let bootstrap = std::fs::read_to_string(state_dir(&laptop.env).join(BOOTSTRAP_FILE)).unwrap();
    let protocol = shards::core_client::PROTOCOL.to_string();
    let version = ("x-shards-version", env!("CARGO_PKG_VERSION"));
    let (_, reply) = http(
        ep,
        "POST",
        "/api/ui/session",
        &[
            (BOOTSTRAP_HEADER, &bootstrap),
            ("x-shards-protocol", &protocol),
            version,
        ],
        "{}",
    );
    reply["session"].as_str().unwrap().to_string()
}

#[test]
fn admitted_desktop_settings_and_cli_share_the_remote_server_link() {
    use shards_host::ui_session::SESSION_HEADER;
    let laptop = Laptop::unlinked(&[]);
    let ep = endpoint(&read_manifest(&laptop.env).unwrap());
    let session = admit_desktop(&laptop, &ep);
    let call = |tool: &str, body: Value| {
        let (status, reply) = http(
            &ep,
            "POST",
            &format!("/api/call/{tool}"),
            &[("x-shards-client", "1"), (SESSION_HEADER, &session)],
            &body.to_string(),
        );
        assert_eq!(status, 200, "{reply}");
        reply["value"].clone()
    };
    let url = &laptop.hub.url;
    let vault = &laptop.env.vault;
    assert_eq!(
        call("host_hub_check", json!({"url":url})),
        json!({"health":"healthy","authorization":"unknown"})
    );
    assert_eq!(
        call(
            "host_hub_link",
            json!({
                "url": url, "vault": vault, "device": "air", "expected_owner": "tester",
                "admin_secret": "admin", "todoist_configured": false,
            })
        )["device"],
        "air"
    );
    let cli: Value = serde_json::from_str(&laptop.ok(&["sync", "status", "--json"])).unwrap();
    let desktop = call("host_hub_status", json!({}));
    for key in ["linked", "hub", "device", "unsynced"] {
        assert_eq!(desktop[key], cli[key], "{key}");
    }
    assert_eq!(
        call("host_hub_check", json!({})),
        json!({"health":"healthy","authorization":"authorized"})
    );
    assert_eq!(
        call("host_hub_sync_now", json!({"url":url,"vault":vault}))["unsynced"],
        0
    );
    assert_eq!(
        call(
            "host_hub_todoist_set_credential",
            json!({
                "url":url,"vault":vault,"admin_secret":"admin","token":"fixture-todoist-secret",
            })
        ),
        json!({"present":true,"source":"managed","writable":true})
    );
    assert_eq!(call("host_todoist_status", json!({}))["source"], "hub");
    assert_eq!(
        call("host_todoist_sync", json!({})),
        json!({ "busy": false, "report": null })
    );
    assert_eq!(laptop.hub.state().todoist_runs, 1);
}

#[test]
fn desktop_link_rejects_an_owner_changed_since_review_without_contacting_the_hub() {
    use shards_host::ui_session::SESSION_HEADER;
    let laptop = Laptop::unlinked(&[]);
    let ep = endpoint(&read_manifest(&laptop.env).unwrap());
    let session = admit_desktop(&laptop, &ep);
    let headers = [("x-shards-client", "1"), (SESSION_HEADER, session.as_str())];
    let (status, reviewed) = http(&ep, "POST", "/api/call/host_hub_status", &headers, "{}");
    assert_eq!(status, 200, "{reviewed}");
    assert_eq!(reviewed["value"]["owner"], "tester");
    let config = std::fs::read_to_string(&laptop.env.config).unwrap();
    let replacement = config.replace("me = \"tester\"", "me = \"other\"");
    shards::storage::atomic_write(&laptop.env.config, &replacement).unwrap();
    let body = json!({
        "url": laptop.hub.url, "vault": laptop.env.vault, "device": "air",
        "expected_owner": reviewed["value"]["owner"],
        "admin_secret": "admin", "todoist_configured": false,
    });
    let (status, reply) = http(
        &ep,
        "POST",
        "/api/call/host_hub_link",
        &headers,
        &body.to_string(),
    );
    assert_ne!(status, 200, "{reply}");
    assert!(reply.to_string().contains("hub_owner_changed"), "{reply}");
    let (status, current) = http(&ep, "POST", "/api/call/host_hub_status", &headers, "{}");
    assert_eq!(status, 200, "{current}");
    assert_eq!(current["value"]["owner"], "other");
    assert_eq!(current["value"]["linked"], false);
    assert_eq!(laptop.hub.state().requests, 0);
    assert_eq!(
        std::fs::read_to_string(&laptop.env.config).unwrap(),
        replacement
    );
}

#[test]
fn an_in_flight_desktop_link_cannot_write_into_a_new_vaults_config() {
    use shards_host::ui_session::SESSION_HEADER;
    let laptop = Laptop::unlinked(&[]);
    let ep = endpoint(&read_manifest(&laptop.env).unwrap());
    let session = admit_desktop(&laptop, &ep);
    let (started, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    laptop.hub.state().pause_vault_put = Some((started, paused));
    let body = json!({
        "url":laptop.hub.url,"vault":laptop.env.vault,"device":"air","expected_owner":"tester",
        "admin_secret":"admin","todoist_configured":false,
    });
    let link = std::thread::spawn(move || {
        http(
            &ep,
            "POST",
            "/api/call/host_hub_link",
            &[("x-shards-client", "1"), (SESSION_HEADER, &session)],
            &body.to_string(),
        )
    });
    waiting.recv_timeout(DEADLINE).unwrap();
    let other = tempfile::tempdir().unwrap();
    let previous = std::fs::read_to_string(&laptop.env.config).unwrap();
    let replacement = previous.replace(
        laptop.env.vault.to_str().unwrap(),
        other.path().to_str().unwrap(),
    );
    shards::storage::atomic_write(&laptop.env.config, &replacement).unwrap();
    resume.send(()).unwrap();
    let (status, reply) = link.join().unwrap();
    assert_ne!(status, 200, "{reply}");
    assert!(
        reply.to_string().contains("configuration changed"),
        "{reply}"
    );
    assert_eq!(
        std::fs::read_to_string(&laptop.env.config).unwrap(),
        replacement
    );
    assert!(laptop.hub.state().records.is_empty());
}

/// Otherwise the daemon of a deleted vault would run until the machine restarts.
#[test]
fn a_linked_daemon_whose_config_is_gone_idles_out() {
    let mut laptop = Laptop::unlinked(&[
        ("SHARDS_SYNC_UNIT_MS", "10"),
        ("SHARDS_CORE_IDLE_TIMEOUT", "1"),
    ]);
    laptop.link();
    std::fs::remove_file(&laptop.env.config).unwrap();
    // A pass that is still running can write into the folder while it is being deleted.
    until("the vault to be deleted", 10, || {
        std::fs::remove_dir_all(&laptop.env.vault).is_ok() || !laptop.env.vault.exists()
    });
    until("the daemon to exit", 10, || {
        laptop.daemon.child.try_wait().unwrap().is_some()
    });
}

/// Longer than the short fallback of a quick laptop, so only the long one leaves it quiet.
const SLOWED: Duration = Duration::from_millis(1800);

#[test]
fn the_fallback_slows_while_the_stream_is_up() {
    let laptop = Laptop::quick();
    laptop.quiet_for(SLOWED);
    assert_eq!(laptop.syncs_during(Duration::from_secs(4)), 0);
    {
        let mut hub = laptop.hub.state();
        hub.refuse_stream = Some(503);
        hub.silent = hub.streams;
    }
    std::thread::sleep(SLOWED);
    assert!(laptop.syncs_during(Duration::from_secs(4)) >= 2);
}

/// The change stays on the laptop, and only a later pass sends it again.
fn a_change_the_hub_will_not_take_is_sent_again_soon(rejection: Rejection) {
    let laptop = Laptop::quick();
    laptop.quiet_for(SLOWED);
    laptop.hub.state().unwanted = Some(("Unwanted", rejection));
    laptop.new_task("Unwanted");
    until("the change to be sent", 3, || {
        laptop.hub.state().unwanted_seen > 0
    });
    let first = laptop.hub.state().unwanted_seen;
    std::thread::sleep(Duration::from_secs(4));
    assert!(laptop.hub.state().unwanted_seen >= first + 2);
}

#[test]
fn a_refused_change_keeps_the_short_fallback() {
    a_change_the_hub_will_not_take_is_sent_again_soon(Rejection::Refused);
}

#[test]
fn an_invalid_change_keeps_the_short_fallback() {
    a_change_the_hub_will_not_take_is_sent_again_soon(Rejection::Invalid);
}

#[test]
fn a_changed_conflicts_folder_syncs_within_the_short_fallback() {
    let laptop = Laptop::quick();
    // Made while the laptop is still settling: creating it is a change the watcher does report.
    let dir = laptop.env.vault.join("tasks/.conflicts");
    std::fs::create_dir_all(&dir).unwrap();
    laptop.quiet_for(SLOWED);
    let kept = dir.join("t-KEPT.0123456789ab.md");
    std::fs::write(&kept, task("t-KEPT", "A losing version")).unwrap();
    assert!(laptop.syncs_during(Duration::from_secs(3)) >= 1);
    // `sync conflicts resolve` drops the copy.
    laptop.quiet_for(SLOWED);
    std::fs::remove_file(&kept).unwrap();
    assert!(laptop.syncs_during(Duration::from_secs(3)) >= 1);
}
