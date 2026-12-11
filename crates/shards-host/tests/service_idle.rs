//! Idle exit, the drain and the one shutdown path of a `--service` core, through the real
//! binary: `SHARDS_CORE_IDLE_TIMEOUT` / `--no-idle`, an in-flight call or an `/api/events`
//! subscriber holding the core up, `POST /api/shutdown` refusing while busy, and the persistent
//! network bearer `core.token` that no exit path may touch while the per-launch tokens die with
//! their listener.
//!
//! Every wait is a poll with a deadline; no assertion rests on a sleep "usually" being long enough.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;

const IDLE_ENV: &str = "SHARDS_CORE_IDLE_TIMEOUT";
/// How soon after the last activity a 1-second core must be gone: the timeout, a tick, the drain
/// and the cleanup, with headroom for a loaded machine.
const EXIT_BUDGET: Duration = Duration::from_secs(3);
const CLIENT: (&str, &str) = ("x-shards-client", "1");

fn idle_core(env: &Env, label: &str, args: &[&str], seconds: &str) -> Proc {
    run_with(env, label, args, &[(IDLE_ENV, OsStr::new(seconds))])
}

fn call(ep: &Endpoint, tool: &str, args: Value, headers: &[(&str, &str)]) -> (u16, Value) {
    let mut all = vec![CLIENT];
    all.extend_from_slice(headers);
    http(
        ep,
        "POST",
        &format!("/api/call/{tool}"),
        &all,
        &args.to_string(),
    )
}

fn new_task(ep: &Endpoint, title: &str) -> String {
    let (status, reply) = call(ep, "shards_task_new", json!({ "title": title }), &[]);
    assert_eq!(status, 200, "{reply}");
    reply["value"]["id"].as_str().unwrap().to_string()
}

/// Hold a task's entity lock as a live process (this test): a write to it waits.
fn hold_entity_lock(env: &Env, id: &str) -> PathBuf {
    let lock = env
        .vault
        .join("tasks")
        .join(".locks")
        .join(format!("{id}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, std::process::id().to_string()).unwrap();
    lock
}

fn gone(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err()
}

/// Poll until `ready` holds; panics naming `what` after `within`.
fn until(what: &str, within: Duration, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::sleep(POLL);
    }
    panic!("timed out after {within:?} waiting for {what}");
}

/// Assert `proc` stays alive for all of `span`, polling.
fn stays_alive(proc: &mut Proc, span: Duration, why: &str) {
    let deadline = Instant::now() + span;
    while Instant::now() < deadline {
        if let Some(status) = proc.child.try_wait().unwrap() {
            panic!("{why}: the core exited early ({status})\n{}", proc.output());
        }
        std::thread::sleep(POLL);
    }
}

/// `v1.<key>.<hex>`: the shape of the persistent network bearer, planted 0600.
fn plant_network_token(env: &Env) -> (PathBuf, Vec<u8>) {
    let dir = planted_state_dir(env);
    let key = shards_host::core_service::vault_key(&env.vault);
    let token = format!("v1.{key}.{}", "ab".repeat(32));
    let path = dir.join("core.token");
    std::fs::write(&path, &token).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    (path, token.into_bytes())
}

fn assert_token_untouched(path: &Path, bytes: &[u8], when: &str) {
    assert_eq!(
        std::fs::read(path).unwrap_or_else(|e| panic!("{when}: core.token is gone: {e}")),
        bytes,
        "{when}: core.token must be byte-identical"
    );
    assert_eq!(mode(path), 0o600, "{when}: core.token must stay 0600");
}

#[test]
fn an_idle_core_exits_0_and_removes_only_its_per_launch_state() {
    let env = env();
    let (token, bytes) = plant_network_token(&env);
    let dir = planted_state_dir(&env);
    // The spawner truncates and hands the core its log; the core must leave it behind.
    std::fs::write(dir.join("core.log"), "spawned\n").unwrap();

    let mut core = idle_core(&env, "a", &["--service"], "1");
    let manifest = wait_manifest(&env, &mut core, DEADLINE);
    let ep = endpoint(&manifest);
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());
    let (status, reply) = call(&ep, "shards_task_list", json!({}), &[]);
    assert_eq!(status, 200, "{reply}");
    let called = Instant::now();

    let exit = core.wait_within(EXIT_BUDGET);
    assert!(
        exit.success(),
        "idle exit is a clean exit: {exit}\n{}",
        core.output()
    );
    assert!(
        called.elapsed() < EXIT_BUDGET,
        "{:?} after the call",
        called.elapsed()
    );
    assert!(gone(&socket), "socket removed");
    assert!(gone(&dir.join("core.json")), "manifest removed");
    assert!(
        gone(&run_token(&env)),
        "the per-launch client token died with the socket"
    );
    assert!(dir.is_dir(), "the state dir remains");
    assert_eq!(
        std::fs::read_to_string(dir.join("core.log")).unwrap(),
        "spawned\n",
        "core.log remains"
    );
    assert_token_untouched(&token, &bytes, "after idle exit");
    // The flock is free: the next core starts at once.
    let mut next = service(&env, "next");
    wait_manifest(&env, &mut next, DEADLINE);
}

#[test]
fn an_in_flight_call_keeps_the_core_alive_until_it_answers() {
    let env = env();
    let mut core = idle_core(&env, "a", &["--service"], "1");
    let manifest = wait_manifest(&env, &mut core, DEADLINE);
    let ep = endpoint(&manifest);
    let id = new_task(&ep, "Held");
    let lock = hold_entity_lock(&env, &id);

    let started = Instant::now();
    let call_ep = ep.clone();
    let call_id = id.clone();
    let held = std::thread::spawn(move || {
        call(
            &call_ep,
            "shards_task_append",
            json!({ "task_id": call_id, "text": "landed while held" }),
            &[],
        )
    });
    until("the call to be in flight", DEADLINE, || {
        health(&ep).1["in_flight"] == 1
    });
    // Well past the 1 s idle timeout: the in-flight call is what keeps it up.
    stays_alive(
        &mut core,
        Duration::from_millis(1500).saturating_sub(started.elapsed()),
        "a call is in flight",
    );
    assert!(started.elapsed() >= Duration::from_millis(1500));
    stays_alive(&mut core, Duration::from_millis(500), "a call is in flight");
    std::fs::remove_file(&lock).unwrap();

    let (status, reply) = held.join().unwrap();
    assert_eq!(status, 200, "the held call answered: {reply}");
    let exit = core.wait_within(EXIT_BUDGET);
    assert!(exit.success(), "{exit}\n{}", core.output());
    let body = support::task_files(&env)
        .into_iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .find(|text| text.contains(&format!("id: {id}")))
        .unwrap();
    assert_eq!(body.matches("landed while held").count(), 1, "{body}");
}

#[test]
fn an_open_but_silent_connection_does_not_keep_the_core_alive() {
    let env = env();
    let mut core = idle_core(&env, "a", &["--service"], "1");
    let manifest = wait_manifest(&env, &mut core, DEADLINE);
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());
    let silent = UnixStream::connect(&socket).unwrap();
    let opened = Instant::now();

    let exit = core.wait_within(EXIT_BUDGET);
    assert!(exit.success(), "{exit}\n{}", core.output());
    assert!(opened.elapsed() < EXIT_BUDGET);
    assert!(gone(&socket), "socket removed");
    drop(silent);
}

#[test]
fn shutdown_refuses_while_busy_then_stops_the_core() {
    let env = env();
    let mut core = service(&env, "a");
    let manifest = wait_manifest(&env, &mut core, DEADLINE);
    let ep = endpoint(&manifest);
    let dir = state_dir(&env);
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());
    let id = new_task(&ep, "Busy");
    let lock = hold_entity_lock(&env, &id);

    let call_ep = ep.clone();
    let call_id = id.clone();
    let held = std::thread::spawn(move || {
        call(
            &call_ep,
            "shards_task_append",
            json!({ "task_id": call_id, "text": "one" }),
            &[],
        )
    });
    until("the call to be in flight", DEADLINE, || {
        health(&ep).1["in_flight"] == 1
    });

    let (status, refusal) = http(&ep, "POST", "/api/shutdown", &[CLIENT], "");
    assert_eq!(status, 503, "{refusal}");
    assert_eq!(refusal["kind"], "core_busy", "{refusal}");
    assert_eq!(refusal["code"], 1, "{refusal}");
    assert_eq!(
        health(&ep).0,
        200,
        "a refused shutdown leaves the core serving"
    );
    assert!(core.child.try_wait().unwrap().is_none());

    std::fs::remove_file(&lock).unwrap();
    let (status, reply) = held.join().unwrap();
    assert_eq!(status, 200, "{reply}");
    let (status, ok) = http(&ep, "POST", "/api/shutdown", &[CLIENT], "");
    assert_eq!(status, 200, "{ok}");
    let exit = core.wait();
    assert!(exit.success(), "{exit}\n{}", core.output());
    assert!(gone(&socket), "socket removed");
    assert!(gone(&dir.join("core.json")), "manifest removed");
}

#[test]
fn the_persistent_network_token_authenticates_and_survives_every_exit() {
    let env = env();
    let (token, bytes) = plant_network_token(&env);
    let bearer = String::from_utf8(bytes.clone()).unwrap();
    let dir = planted_state_dir(&env);

    let mut first = idle_core(&env, "first", &["--service", "--port", "0"], "1");
    let manifest = wait_manifest(&env, &mut first, DEADLINE);
    let tcp = Endpoint::Tcp(listener_port(&manifest));
    let launch = std::fs::read_to_string(dir.join("core.http-token")).unwrap();
    assert_ne!(
        launch.trim(),
        bearer,
        "the per-launch token is its own secret"
    );

    let (status, reply) = call(
        &tcp,
        "shards_task_list",
        json!({}),
        &[("x-shards-token", &bearer)],
    );
    assert_eq!(status, 200, "the persistent bearer authenticates: {reply}");
    let (status, _) = call(
        &tcp,
        "shards_task_list",
        json!({}),
        &[("x-shards-token", &format!("v1.{}", "0".repeat(70)))],
    );
    assert_eq!(status, 401, "a wrong token is still refused");
    let (status, reply) = call(
        &tcp,
        "shards_task_list",
        json!({}),
        &[("x-shards-token", launch.trim())],
    );
    assert_eq!(status, 200, "the per-launch token still works: {reply}");

    let exit = first.wait_within(EXIT_BUDGET);
    assert!(exit.success(), "{exit}\n{}", first.output());
    assert!(
        gone(&dir.join("core.http-token")),
        "the per-launch loopback token died"
    );
    assert!(gone(&run_token(&env)), "the per-launch client token died");
    assert_token_untouched(&token, &bytes, "after idle exit");

    let mut second = idle_core(
        &env,
        "second",
        &["--service", "--port", "0", "--no-idle"],
        "1",
    );
    let manifest = wait_manifest(&env, &mut second, DEADLINE);
    let tcp = Endpoint::Tcp(listener_port(&manifest));
    let (status, reply) = call(
        &tcp,
        "shards_task_list",
        json!({}),
        &[("x-shards-token", &bearer)],
    );
    assert_eq!(
        status, 200,
        "the same bearer works after a respawn: {reply}"
    );
    let (status, ok) = http(
        &tcp,
        "POST",
        "/api/shutdown",
        &[CLIENT, ("x-shards-token", &bearer)],
        "",
    );
    assert_eq!(status, 200, "{ok}");
    let exit = second.wait();
    assert!(exit.success(), "{exit}\n{}", second.output());
    assert_token_untouched(&token, &bytes, "after /api/shutdown");

    // SIGTERM is the third exit path; it must leave the bearer alone too.
    let mut third = run(&env, "third", &["--service"]);
    wait_manifest(&env, &mut third, DEADLINE);
    let term = Command::new("kill")
        .args(["-TERM", &third.pid().to_string()])
        .status()
        .unwrap();
    assert!(term.success());
    assert!(third.wait().success(), "{}", third.output());
    assert_token_untouched(&token, &bytes, "after SIGTERM");
}

#[test]
fn no_idle_keeps_a_core_up_and_health_reports_the_countdown() {
    let env = env();
    let mut pinned = idle_core(&env, "pinned", &["--service", "--no-idle"], "1");
    let manifest = wait_manifest(&env, &mut pinned, DEADLINE);
    let ep = endpoint(&manifest);
    assert_eq!(
        health(&ep).1["idle_exit_in"],
        0,
        "0 means the timer is disabled"
    );
    stays_alive(
        &mut pinned,
        Duration::from_millis(2500),
        "--no-idle never idles",
    );
    assert_eq!(health(&ep).0, 200);
    let (status, _) = http(&ep, "POST", "/api/shutdown", &[CLIENT], "");
    assert_eq!(status, 200);
    assert!(pinned.wait().success(), "{}", pinned.output());

    let mut counting = idle_core(&env, "counting", &["--service"], "100");
    let manifest = wait_manifest(&env, &mut counting, DEADLINE);
    let left = health(&endpoint(&manifest)).1["idle_exit_in"]
        .as_u64()
        .unwrap();
    assert!(
        (90..=100).contains(&left),
        "the countdown is derived from the configured timeout: {left}"
    );
}

#[test]
fn an_idle_timeout_comes_from_the_config_when_the_env_is_unset() {
    let env = env();
    let mut text = std::fs::read_to_string(&env.config).unwrap();
    text = text.replacen("[core]\n", "[core]\nidle_timeout_s = 1\n", 1);
    std::fs::write(&env.config, text).unwrap();
    let mut core = service(&env, "a");
    wait_manifest(&env, &mut core, DEADLINE);
    let exit = core.wait_within(EXIT_BUDGET);
    assert!(exit.success(), "{exit}\n{}", core.output());
}

#[test]
fn a_bad_idle_timeout_or_a_stray_no_idle_is_a_usage_error() {
    let env = env();
    for bad in ["soon", "-1", "1.5"] {
        let mut core = idle_core(&env, "bad", &["--service"], bad);
        let exit = core.wait();
        assert_eq!(exit.code(), Some(2), "{bad}: {}", core.output());
        assert!(core.output().contains(IDLE_ENV), "{bad}: {}", core.output());
        assert!(read_manifest(&env).is_none(), "{bad}: no core started");
    }

    let mut plain = run(&env, "plain", &["--no-idle", "--port", "0"]);
    let exit = plain.wait();
    assert_eq!(exit.code(), Some(2), "{}", plain.output());
    assert!(plain.output().contains("--no-idle"), "{}", plain.output());

    let text = std::fs::read_to_string(&env.config).unwrap();
    std::fs::write(
        &env.config,
        text.replacen("[core]\n", "[core]\nidle_timeout_s = -5\n", 1),
    )
    .unwrap();
    let mut core = service(&env, "cfg");
    let exit = core.wait();
    assert_eq!(exit.code(), Some(2), "{}", core.output());
    assert!(
        core.output().contains("idle_timeout_s"),
        "{}",
        core.output()
    );
}

#[test]
fn an_events_subscriber_holds_the_core_and_ends_with_the_shutdown() {
    let env = env();
    let mut core = idle_core(&env, "a", &["--service"], "1");
    let manifest = wait_manifest(&env, &mut core, DEADLINE);
    let ep = endpoint(&manifest);
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());
    use shards_host::ui_session::{BOOTSTRAP_FILE, BOOTSTRAP_HEADER, SESSION_HEADER};
    let bootstrap = std::fs::read_to_string(state_dir(&env).join(BOOTSTRAP_FILE)).unwrap();
    let (status, reply) = http(
        &ep,
        "POST",
        "/api/ui/session",
        &[
            (BOOTSTRAP_HEADER, &bootstrap),
            (
                "x-shards-protocol",
                &shards::core_client::PROTOCOL.to_string(),
            ),
            ("x-shards-version", env!("CARGO_PKG_VERSION")),
        ],
        "{}",
    );
    assert_eq!(status, 200, "{reply}");
    let session = reply["session"].as_str().unwrap();
    let mut events = UnixStream::connect(&socket).unwrap();
    write!(
        events,
        "GET /api/events HTTP/1.1\r\nHost: localhost\r\nx-shards-protocol: {}\r\n\
         x-shards-version: {}\r\n{SESSION_HEADER}: {session}\r\n\r\n",
        shards::core_client::PROTOCOL,
        env!("CARGO_PKG_VERSION"),
    )
    .unwrap();
    events.set_read_timeout(Some(DEADLINE)).unwrap();
    let mut head = [0u8; 12];
    events.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 200", "the stream opened");

    stays_alive(
        &mut core,
        Duration::from_millis(2000),
        "a subscriber is attached",
    );
    let (status, _) = http(&ep, "POST", "/api/shutdown", &[CLIENT], "");
    assert_eq!(status, 200);
    let asked = Instant::now();
    let exit = core.wait();
    assert!(exit.success(), "{exit}\n{}", core.output());
    assert!(
        asked.elapsed() < Duration::from_millis(1500),
        "the stream ends on the signal, not after a grace sleep: {:?}",
        asked.elapsed()
    );
    // The subscriber sees the end of its stream rather than hanging.
    let mut rest = Vec::new();
    let _ = events.read_to_end(&mut rest);
}

#[test]
fn a_watch_core_heals_a_misfiled_task() {
    let env = env();
    // A recursive watch registers a brand-new subtree asynchronously: create it before the start.
    std::fs::create_dir_all(env.vault.join("tasks/open")).unwrap();
    let mut core = run(&env, "watch", &["--service", "--no-idle"]);
    wait_manifest(&env, &mut core, DEADLINE);
    std::fs::write(
        env.vault.join("tasks/open/t-AAAA.md"),
        "---\nid: t-AAAA\ntype: task\ntitle: Ship it\nstatus: done\n---\n\nThe body.\n",
    )
    .unwrap();
    until("the misfiled task to move", DEADLINE, || {
        env.vault.join("tasks/done/t-AAAA.md").is_file()
    });
    assert!(!env.vault.join("tasks/open/t-AAAA.md").exists());
}
