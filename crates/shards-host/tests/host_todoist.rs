//! The four UI-only `host_todoist_*` tools against a throwaway vault and a local fake Todoist.
//!
//! The process-wide state a token touches (the keychain stand-in directory and `$HOME`, which
//! holds `~/.shards/secrets/todoist`) points inside a temp dir for the whole binary, and every
//! test holds one lock while it runs, so no test can touch a real keychain or `~/.shards`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use shards_host::{CallError, Host, HOST_TOOLS};

const TOKEN: &str = "sentinel-not-a-real-token-7f4a";

// ---------------------------------------------------------------------------------------
// process isolation
// ---------------------------------------------------------------------------------------

fn world() -> &'static (tempfile::TempDir, Mutex<()>) {
    static WORLD: OnceLock<(tempfile::TempDir, Mutex<()>)> = OnceLock::new();
    static INIT: Once = Once::new();
    let world = WORLD.get_or_init(|| (tempfile::tempdir().unwrap(), Mutex::new(())));
    INIT.call_once(|| {
        let home = world.0.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("HOME", &home);
        std::env::set_var("SHARDS_KEYCHAIN_FAKE_DIR", world.0.path().join("keychain"));
    });
    world
}

// ---------------------------------------------------------------------------------------
// a minimal fake Todoist API
// ---------------------------------------------------------------------------------------

struct Fake {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    status: Arc<Mutex<Option<u16>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Fake {
    fn new() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicUsize::new(0));
        let status = Arc::new(Mutex::new(None));
        let (s, r, f) = (stop.clone(), requests.clone(), status.clone());
        let handle = thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &r, &f),
                    Err(_) => thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Fake {
            addr,
            stop,
            requests,
            status,
            handle: Some(handle),
        }
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }

    /// Answer every request with this status; the body echoes the credential back.
    fn force(&self, status: u16) {
        *self.status.lock().unwrap() = Some(status);
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn serve(mut stream: TcpStream, requests: &AtomicUsize, forced: &Mutex<Option<u16>>) {
    stream.set_nonblocking(false).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let route = line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_string();
    let (mut auth, mut length) = (String::new(), 0usize);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "authorization" => auth = value.trim().to_string(),
                "content-length" => length = value.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    requests.fetch_add(1, Ordering::Relaxed);
    let (status, body) = if let Some(status) = *forced.lock().unwrap() {
        (
            status,
            json!({"error": "unauthorized", "echo": auth}).to_string(),
        )
    } else {
        match route.as_str() {
            "/api/v1/projects" => (200, json!([{"id": "p1", "name": "Work"}]).to_string()),
            "/api/v1/tasks" => (
                200,
                json!([{"id": "9001", "content": "Buy milk", "project_id": "p1"}]).to_string(),
            ),
            "/api/v1/sections" | "/api/v1/tasks/completed/by_completion_date" => {
                (200, "[]".to_string())
            }
            _ => (404, "{}".to_string()),
        }
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

// ---------------------------------------------------------------------------------------
// the fixture
// ---------------------------------------------------------------------------------------

struct Fx {
    _guard: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    root: PathBuf,
    host: Host,
}

/// `todoist` is the body of a `[todoist]` table, or `None` for a config without one.
fn fixture(todoist: Option<&str>) -> Fx {
    let world = world();
    let guard = world.1.lock().unwrap_or_else(|e| e.into_inner());
    // Start every test with no stored token: the stand-in keychain and the secrets file.
    let _ = std::fs::remove_dir_all(world.0.path().join("keychain"));
    let _ = std::fs::remove_dir_all(world.0.path().join("home").join(".shards"));
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    let cfg = dir.path().join("config.toml");
    let mut text = format!(
        "[core]\nvault_path = \"{}\"\nagent = \"lennard\"\n",
        root.display()
    );
    if let Some(body) = todoist {
        text.push_str(&format!("\n[todoist]\n{body}\n"));
    }
    std::fs::write(&cfg, text).unwrap();
    let host = Host::new(Some(cfg), Some(root.clone()));
    Fx {
        _guard: guard,
        _dir: dir,
        root,
        host,
    }
}

/// A `[todoist]` body that points at the fake and reads its env token from a name no one sets.
fn body_for(fake: &Fake) -> String {
    format!(
        "projects = [\"Work\"]\nbase_url = \"http://{}\"\ntoken_env = \"SHARDS_HOST_TEST_NO_SUCH_TOKEN\"",
        fake.addr
    )
}

impl Fx {
    fn value(&self, tool: &str, args: Value) -> Value {
        match self.host.call(tool, &args) {
            Ok(v) => {
                assert_eq!(v["list"], json!(false), "{tool} is an object tool");
                v["value"].clone()
            }
            Err(e) => panic!("{tool} failed: {e:?}"),
        }
    }

    /// The parsed core error envelope, and the raw message text, of a failing call.
    fn err(&self, tool: &str, args: Value) -> (Value, String) {
        match self.host.call(tool, &args) {
            Ok(v) => panic!("{tool} unexpectedly succeeded: {v}"),
            Err(CallError::Domain { message }) => {
                (serde_json::from_str(&message).unwrap(), message)
            }
            Err(other) => panic!("{tool}: unexpected error kind {other:?}"),
        }
    }

    fn status(&self) -> Value {
        self.value("host_todoist_status", json!({}))
    }

    fn set_token(&self, token: &str) -> Value {
        self.value("host_todoist_token_set", json!({ "token": token }))
    }

    fn status_file(&self) -> PathBuf {
        self.root.join(".shards/todoist/status.json")
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

// ---------------------------------------------------------------------------------------
// discovery
// ---------------------------------------------------------------------------------------

#[test]
fn the_five_todoist_tools_are_host_tools_and_never_agent_tools() {
    for tool in [
        "host_todoist_status",
        "host_todoist_token_set",
        "host_todoist_connect",
        "host_todoist_token_clear",
        "host_todoist_sync",
    ] {
        assert!(HOST_TOOLS.contains(&tool), "{tool}");
        assert!(shards::mcp::schema::find(tool).is_none(), "{tool}");
    }
}

// ---------------------------------------------------------------------------------------
// host_todoist_status
// ---------------------------------------------------------------------------------------

#[test]
fn status_with_no_section_and_no_token_is_a_default_idle_view() {
    let fx = fixture(None);
    let status = fx.status();
    assert_eq!(status["state"], "idle");
    for key in [
        "last_started",
        "last_ok",
        "last_error",
        "next_due",
        "last_report",
        "source",
    ] {
        assert_eq!(status[key], Value::Null, "{key}");
    }
    assert_eq!(status["consecutive_failures"], 0);
    assert_eq!(status["token"], json!({"present": false, "source": "none"}));
    assert_eq!(
        status["config"],
        json!({"configured": false, "interval_secs": 300, "background": true, "allow_list": []})
    );
    assert!(!fx.status_file().exists(), "reading writes nothing");
}

#[test]
fn status_reports_the_todoist_config() {
    let fx = fixture(Some(
        "projects = [\"Work\", \"Home\"]\ninterval_secs = 120\nbackground = false",
    ));
    assert_eq!(
        fx.status()["config"],
        json!({
            "configured": true,
            "interval_secs": 120,
            "background": false,
            "allow_list": ["Work", "Home"],
        })
    );
}

#[test]
fn status_reads_the_status_file_counts_and_source() {
    let fx = fixture(Some("projects = []"));
    std::fs::create_dir_all(fx.status_file().parent().unwrap()).unwrap();
    std::fs::write(
        fx.status_file(),
        json!({
            "state": "error", "last_ok": "2026-11-29T10:00:00Z", "last_error": "boom",
            "consecutive_failures": 2, "source": "watch",
            "last_report": {"pulled": 3, "pushed": 1, "conflicts": 0, "failed": 2},
        })
        .to_string(),
    )
    .unwrap();
    let status = fx.status();
    assert_eq!(status["state"], "error");
    assert_eq!(status["last_ok"], "2026-11-29T10:00:00Z");
    assert_eq!(status["last_error"], "boom");
    assert_eq!(status["consecutive_failures"], 2);
    assert_eq!(status["source"], "watch");
    assert_eq!(
        status["last_report"],
        json!({"pulled": 3, "pushed": 1, "conflicts": 0, "failed": 2})
    );
}

#[test]
fn a_linked_status_says_whether_the_hub_has_reported_a_todoist_run() {
    let fx = fixture(None);
    fx.set_token(TOKEN);
    assert_eq!(fx.status()["token"]["present"], true);
    assert_eq!(fx.status()["hub_reported"], Value::Null, "not linked");
    let cfg = fx._dir.path().join("config.toml");
    let linked = read(&cfg) + "\n[sync]\nhub = \"http://127.0.0.1:9\"\ndevice = \"air\"\n";
    std::fs::write(&cfg, &linked).unwrap();
    std::fs::create_dir_all(fx.status_file().parent().unwrap()).unwrap();
    // A run of this laptop's own, from before the link, is not the hub's.
    for (source, reported) in [("watch", false), ("hub", true)] {
        let file = json!({
            "state": "error", "source": source,
            "last_ok": "2026-11-29T10:00:00Z", "last_error": "fixture error",
        })
        .to_string();
        std::fs::write(fx.status_file(), file).unwrap();
        let status = fx.status();
        assert_eq!(status["source"], "hub", "{source}");
        assert_eq!(status["hub_reported"], reported, "{source}");
        assert_eq!(status["last_ok"].is_string(), reported, "{source}");
        assert_eq!(status["last_error"].is_string(), reported, "{source}");
        assert_eq!(status["token"], json!({"present": false, "source": "none"}));
    }

    // Unlinked: the mirrored file is still there, and the settings must offer the token field.
    std::fs::write(&cfg, linked.replace("hub = ", "# hub = ")).unwrap();
    let status = fx.status();
    assert_eq!(status["source"], Value::Null);
    assert_eq!(status["hub_reported"], Value::Null);
    assert_eq!(status["token"]["present"], true);
    assert_eq!(status["last_ok"], Value::Null);
    assert_eq!(status["last_error"], Value::Null);
}

#[test]
fn a_running_status_with_no_live_lock_reads_as_error() {
    let fx = fixture(Some("projects = []"));
    std::fs::create_dir_all(fx.status_file().parent().unwrap()).unwrap();
    std::fs::write(
        fx.status_file(),
        json!({"state": "running", "last_started": "2999-01-01T00:00:00Z"}).to_string(),
    )
    .unwrap();
    let status = fx.status();
    assert_eq!(status["state"], "error");
    assert!(status["last_error"]
        .as_str()
        .unwrap()
        .contains("did not finish"));
}

#[test]
fn a_corrupt_status_file_still_answers_so_the_token_can_be_fixed() {
    let fx = fixture(Some("projects = []"));
    fx.set_token(TOKEN);
    std::fs::create_dir_all(fx.status_file().parent().unwrap()).unwrap();
    std::fs::write(fx.status_file(), "{not json").unwrap();
    let status = fx.status();
    assert_eq!(status["state"], "error");
    assert!(status["last_error"].as_str().unwrap().contains("corrupt"));
    assert_eq!(status["token"]["present"], true);
}

#[test]
fn status_never_contains_the_token_value() {
    let fake = Fake::new();
    let fx = fixture(Some(&body_for(&fake)));
    fx.set_token(TOKEN);
    let text = fx.status().to_string();
    assert!(!text.contains(TOKEN), "{text}");
    assert_eq!(
        fx.status()["token"],
        json!({"present": true, "source": "keychain"})
    );
    // A failed sync writes its error into the status file; the 401 body echoes the credential.
    fake.force(401);
    fx.err("host_todoist_sync", json!({}));
    assert!(!fx.status().to_string().contains(TOKEN));
    assert!(!read(&fx.status_file()).contains(TOKEN));
}

// ---------------------------------------------------------------------------------------
// host_todoist_connect
// ---------------------------------------------------------------------------------------

#[test]
fn connect_stores_configures_and_syncs_once() {
    let fake = Fake::new();
    let fx = fixture(Some(&body_for(&fake)));
    let reply = fx.value("host_todoist_connect", json!({ "token": TOKEN }));
    assert_eq!(
        reply["token"],
        json!({"present": true, "source": "keychain"})
    );
    assert_eq!(reply["config"]["configured"], true, "{reply}");
    assert_eq!(reply["config"]["interval_secs"], 300, "{reply}");
    assert_eq!(reply["config"]["background"], true, "{reply}");
    assert_eq!(reply["first_sync"]["busy"], false, "{reply}");
    assert_eq!(reply["first_sync"]["error"], Value::Null, "{reply}");
    assert_eq!(
        reply["first_sync"]["report"]["pulled"]["counts"]["created"], 1,
        "{reply}"
    );
    assert!(!reply.to_string().contains(TOKEN));
    assert!(fake.requests() > 0, "the first sync reached Todoist");
    assert_eq!(fx.status()["token"]["present"], true);
}

#[test]
fn connect_requires_a_token_and_stores_nothing() {
    let fx = fixture(None);
    let (env, raw) = fx.err("host_todoist_connect", json!({}));
    assert_eq!(env["kind"], "validation", "{env}");
    assert!(raw.contains("token"), "{raw}");
    assert_eq!(fx.status()["token"]["present"], false);
}

// ---------------------------------------------------------------------------------------
// host_todoist_token_set / host_todoist_token_clear
// ---------------------------------------------------------------------------------------

#[test]
fn token_set_stores_and_echoes_nothing() {
    let fx = fixture(None);
    let reply = fx
        .host
        .call("host_todoist_token_set", &json!({ "token": TOKEN }))
        .unwrap();
    assert_eq!(
        reply,
        json!({"value": {"present": true, "source": "keychain"}, "list": false})
    );
    assert!(!reply.to_string().contains(TOKEN));
    assert_eq!(
        fx.status()["token"],
        json!({"present": true, "source": "keychain"})
    );
}

#[test]
fn token_set_trims_like_the_cli() {
    let fx = fixture(None);
    fx.set_token(&format!("  {TOKEN}\n"));
    let keychain = world().0.path().join("keychain").join("shards-todoist");
    assert_eq!(read(&keychain).trim(), TOKEN);
}

#[test]
fn token_set_rejects_bad_input_and_stores_nothing() {
    let fx = fixture(None);
    // One field mutated per case: a valid call is `{ "token": "<text>" }`.
    for (label, args) in [
        ("missing", json!({})),
        ("null", json!({ "token": null })),
        ("not a string", json!({ "token": 12345 })),
        ("empty", json!({ "token": "" })),
        ("whitespace", json!({ "token": "   \t " })),
        (
            "control character",
            json!({ "token": "abc\u{7}def-secret" }),
        ),
        ("embedded newline", json!({ "token": "abc\ndef-secret" })),
        ("too long", json!({ "token": "x".repeat(600) })),
    ] {
        let (env, raw) = fx.err("host_todoist_token_set", args);
        assert_eq!(env["kind"], "validation", "{label}: {env}");
        for leak in ["def-secret", "abc"] {
            assert!(!raw.contains(leak), "{label}: {raw}");
        }
    }
    assert_eq!(
        fx.status()["token"],
        json!({"present": false, "source": "none"})
    );
}

#[test]
fn token_clear_removes_it_and_is_idempotent() {
    let fx = fixture(None);
    fx.set_token(TOKEN);
    assert_eq!(
        fx.value("host_todoist_token_clear", json!({})),
        json!({"present": false, "source": "none"})
    );
    assert_eq!(
        fx.status()["token"],
        json!({"present": false, "source": "none"})
    );
    assert_eq!(
        fx.value("host_todoist_token_clear", json!({})),
        json!({"present": false, "source": "none"})
    );
}

#[test]
fn token_clear_reports_a_token_it_cannot_remove() {
    // An environment token outlives a clear: the reply says so rather than claiming absence.
    let fx = fixture(Some("token_env = \"SHARDS_HOST_TEST_ENV_TOKEN\""));
    std::env::set_var("SHARDS_HOST_TEST_ENV_TOKEN", TOKEN);
    fx.set_token("stored-in-the-keychain-1");
    let reply = fx.value("host_todoist_token_clear", json!({}));
    std::env::remove_var("SHARDS_HOST_TEST_ENV_TOKEN");
    assert_eq!(reply, json!({"present": true, "source": "env"}));
    assert!(!reply.to_string().contains(TOKEN));
}

// ---------------------------------------------------------------------------------------
// host_todoist_sync
// ---------------------------------------------------------------------------------------

#[test]
fn sync_runs_once_and_returns_the_counts() {
    let fake = Fake::new();
    let fx = fixture(Some(&body_for(&fake)));
    fx.set_token(TOKEN);
    let reply = fx.value("host_todoist_sync", json!({}));
    assert_eq!(
        reply,
        json!({"busy": false, "report": {"pulled": 1, "pushed": 0, "conflicts": 0, "failed": 0}})
    );
    assert!(fake.requests() > 0);
    let status = fx.status();
    assert_eq!(status["state"], "idle");
    assert_eq!(status["source"], "host");
    assert!(status["last_ok"].is_string());
    assert_eq!(status["last_report"]["pulled"], 1);
    // The pulled task is a real vault file.
    let tasks = std::fs::read_dir(fx.root.join("tasks/open"))
        .unwrap()
        .count();
    assert_eq!(tasks, 1);
}

#[test]
fn sync_while_another_sync_holds_the_lock_is_a_busy_result() {
    let fake = Fake::new();
    let fx = fixture(Some(&body_for(&fake)));
    fx.set_token(TOKEN);
    let lock = shards::todoist::status::SyncLock::acquire(&fx.root)
        .unwrap()
        .unwrap();
    let reply = fx.value("host_todoist_sync", json!({}));
    assert_eq!(reply, json!({"busy": true, "report": null}));
    assert_eq!(fake.requests(), 0, "nothing was read or sent");
    drop(lock);
    assert_eq!(fx.value("host_todoist_sync", json!({}))["busy"], false);
}

#[test]
fn sync_with_no_token_is_the_no_token_error() {
    let fake = Fake::new();
    let fx = fixture(Some(&body_for(&fake)));
    let (env, raw) = fx.err("host_todoist_sync", json!({}));
    assert_eq!(env["kind"], "todoist_no_token", "{env}");
    assert_eq!(fake.requests(), 0);
    assert_eq!(fx.status()["state"], "no_token");
    assert!(!raw.contains(TOKEN));
}

#[test]
fn sync_with_no_todoist_section_is_the_not_configured_error() {
    let fx = fixture(None);
    fx.set_token(TOKEN);
    let (env, _) = fx.err("host_todoist_sync", json!({}));
    assert_eq!(env["kind"], "todoist_not_configured", "{env}");
    assert!(!fx.status_file().exists());
}

#[test]
fn a_failed_sync_never_echoes_the_credential_the_server_returns() {
    let fake = Fake::new();
    let fx = fixture(Some(&body_for(&fake)));
    fx.set_token(TOKEN);
    fake.force(401);
    let (env, raw) = fx.err("host_todoist_sync", json!({}));
    assert!(raw.contains("401"), "{raw}");
    assert!(!raw.contains(TOKEN) && !raw.contains("Bearer"), "{raw}");
    assert_ne!(env["kind"], "todoist_no_token");
    let status = fx.status();
    assert_eq!(status["state"], "error");
    assert_eq!(status["consecutive_failures"], 1);
}

#[test]
fn every_todoist_tool_fails_cleanly_without_a_config() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Some(dir.path().join("nope.toml")), None);
    for tool in [
        "host_todoist_status",
        "host_todoist_token_set",
        "host_todoist_connect",
        "host_todoist_token_clear",
        "host_todoist_sync",
    ] {
        match host.call(tool, &json!({ "token": TOKEN })) {
            Err(CallError::Domain { message }) => {
                let env: Value = serde_json::from_str(&message).unwrap();
                assert!(env["kind"].as_str().is_some(), "{tool}: {env}");
                assert!(!message.contains(TOKEN), "{tool}: {message}");
            }
            other => panic!("{tool}: expected a domain error, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------------------
// the host's background scheduler
// ---------------------------------------------------------------------------------------

/// The host ticks the shared schedule by itself: no CLI, no second process. The first tick is
/// immediate, so a couple of seconds is plenty; dropping the scheduler joins the thread and the
/// requests stop.
#[test]
fn the_todoist_scheduler_ticks_by_itself_and_stops_on_drop() {
    let fake = Fake::new();
    let fx = fixture(Some(&format!("{}\ninterval_secs = 1", body_for(&fake))));
    fx.set_token(TOKEN);
    let mut scheduler = shards_host::Scheduler::start(&fx.host);

    let began = std::time::Instant::now();
    while !fx.status().get("last_ok").is_some_and(|v| v.is_string()) {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the scheduler never synced: {:?}",
            fake.requests()
        );
        thread::sleep(Duration::from_millis(20));
    }
    let status = fx.status();
    assert_eq!(status["source"], "host", "{status}");
    assert_eq!(status["last_report"]["pulled"], 1, "{status}");
    assert!(status["next_due"].is_string(), "{status}");
    assert!(fake.requests() > 0);

    // ~2 s in: the point of the test is that this ran with no caller and stops without panic.
    thread::sleep(Duration::from_secs(2));
    let after_drop = fake.requests();
    assert!(scheduler.stop(), "the scheduler thread panicked");
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(
        fake.requests(),
        after_drop,
        "no tick runs after the scheduler is stopped"
    );
}

/// The failure path the retired long-form `shards watch` loop used to cover lives here now: a
/// sync that fails records the failure with the backoff-shaped `next_due` — 30 schedule seconds
/// after one failure, not the one-second interval the config asks for — and the loop survives
/// the error: it stops cleanly when the vault unwatches.
#[test]
fn the_scheduler_records_a_failure_backs_off_and_survives_it() {
    let fake = Fake::new();
    fake.force(500);
    let fx = fixture(Some(&format!("{}\ninterval_secs = 1", body_for(&fake))));
    fx.set_token(TOKEN);
    let started = shards::timefmt::now_utc();
    let mut scheduler = shards_host::Scheduler::start(&fx.host);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while fx.status()["consecutive_failures"] != json!(1) {
        assert!(
            std::time::Instant::now() < deadline,
            "the first tick records its failure: {}",
            fx.status()
        );
        thread::sleep(Duration::from_millis(50));
    }
    let status = fx.status();
    assert_eq!(status["state"], json!("error"));
    assert_eq!(status["source"], json!("host"));
    assert!(
        status["last_error"].is_string(),
        "the error is on record: {status}"
    );
    let backoff_floor = shards::timefmt::iso_z(&(started + Duration::from_secs(25)));
    assert!(
        status["next_due"].as_str().unwrap_or_default() > backoff_floor.as_str(),
        "one failure backs off by 30 schedule seconds, not the 1 s interval: {status}"
    );
    assert_eq!(fake.requests(), 1, "the one failed sync is the only call");
    assert!(scheduler.stop(), "the failing loop still stops cleanly");
}

/// With no token stored, the scheduler records `no_token`, calls nothing and keeps its schedule:
/// the retired watch loop printed one notice and went on reconciling; the host loop notes the
/// state and looks again later. `next_due` stays set, so a token added later syncs on time.
#[test]
fn the_scheduler_records_no_token_calls_nothing_and_keeps_its_schedule() {
    let fake = Fake::new();
    let fx = fixture(Some(&format!("{}\ninterval_secs = 1", body_for(&fake))));
    let mut scheduler = shards_host::Scheduler::start(&fx.host);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while fx.status()["state"] != json!("no_token") {
        assert!(
            std::time::Instant::now() < deadline,
            "the first tick records no_token: {}",
            fx.status()
        );
        thread::sleep(Duration::from_millis(50));
    }
    let status = fx.status();
    assert_eq!(status["source"], json!("host"));
    assert_eq!(
        status["consecutive_failures"],
        json!(0),
        "a missing token is not a failure streak: {status}"
    );
    assert!(
        status["next_due"].is_string(),
        "the next look is still scheduled: {status}"
    );
    assert_eq!(fake.requests(), 0, "no token, no calls");
    assert!(scheduler.stop());
}
