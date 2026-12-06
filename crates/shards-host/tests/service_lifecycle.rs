//! The `--service` lifecycle through the real binary: one core per vault under a kernel flock,
//! a manifest that names the live endpoint, the JSON health probe and the protocol header.
//!
//! Every test runs in its own temp dir with its own `$XDG_RUNTIME_DIR` and `$HOME`, an
//! ephemeral port when TCP is on, and explicit `--config` / `--vault`, so it never touches
//! `~/.shards` or 7878.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use support::*;

#[test]
fn a_second_service_on_the_same_vault_names_the_owner_and_exits_0() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let ep = endpoint(&manifest);
    assert_eq!(health(&ep).0, 200);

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
    assert_eq!(health(&ep).0, 200, "the owner still answers");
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
    assert_eq!(health(&endpoint(&manifest)).0, 200);
}

#[test]
fn health_is_json_naming_the_core() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let (status, h) = health(&endpoint(&manifest));
    assert_eq!(status, 200, "{h}");
    assert_eq!(h["status"], "ok", "{h}");
    assert_eq!(h["ok"], true, "{h}");
    assert_eq!(h["version"], env!("CARGO_PKG_VERSION"), "{h}");
    assert_eq!(h["protocol"], 1, "{h}");
    assert_eq!(h["pid"].as_u64(), Some(u64::from(a.pid())), "{h}");
    // `vault` is the per-vault digest the phase-0 client compares; the path is reported beside it.
    assert_eq!(
        h["vault"].as_str(),
        Some(vault_digest(&env).as_str()),
        "the health reply must state the digest the client compares: {h}"
    );
    assert_eq!(
        h["vault_path"].as_str().map(PathBuf::from),
        Some(std::fs::canonicalize(&env.vault).unwrap()),
        "{h}"
    );
    assert!(
        h["idle_exit_in"].as_u64().is_some_and(|s| s > 0),
        "the client parses a positive idle countdown: {h}"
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
    assert_eq!(
        manifest["vault"].as_str().map(PathBuf::from),
        Some(std::fs::canonicalize(&env.vault).unwrap()),
        "the manifest names the vault path"
    );
    assert_eq!(manifest["started_at"], h["started_at"]);

    let dir = state_dir(&env);
    assert_eq!(mode(&dir), 0o700);
    for f in ["core.lock", "core.json"] {
        assert_eq!(mode(&dir.join(f)), 0o600, "{f}");
    }
    // The client contract puts the socket and its token in `~/.shards/run`, both private; the
    // run directory itself must not be group/world writable.
    assert_eq!(mode(&run_dir(&env)), 0o700, "the client run dir");
    assert_eq!(mode(&run_socket(&env)), 0o600, "the client socket");
    assert_eq!(mode(&run_token(&env)), 0o600, "the client token");
    assert!(
        !dir.join("core.http-token").exists(),
        "a socket-only core has no loopback token"
    );
    assert!(!dir.join("core.token").exists(), "no network bearer yet");
}

#[test]
fn a_foreign_protocol_is_refused_before_dispatch() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let ep = endpoint(&manifest);
    let body = r#"{"title":"Never written"}"#;
    let call = |protocol: &str| {
        http(
            &ep,
            "POST",
            "/api/call/shards_task_new",
            &[("x-shards-client", "1"), ("x-shards-protocol", protocol)],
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
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());

    let mut ep = run(&env, "endpoint", &["--print-endpoint"]);
    assert!(ep.wait().success(), "{}", ep.output());
    let printed = std::fs::read_to_string(&ep.out).unwrap();
    assert_eq!(printed.trim(), manifest["socket"].as_str().unwrap());

    let mut stop = run(&env, "stop", &["--shutdown"]);
    assert!(stop.wait().success(), "{}", stop.output());
    let status = a.wait();
    assert!(status.success(), "a clean exit: {status}\n{}", a.output());
    assert!(!dir.join("core.json").exists(), "manifest removed");
    assert!(!dir.join("core.http-token").exists(), "token removed");
    assert!(!socket.exists(), "socket removed");
    assert!(!run_token(&env).exists(), "client token removed");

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
    // --port turns the loopback TCP listener on, so its guard is live.
    let mut a = run(&env, "a", &["--service", "--port", "0"]);
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let tcp = Endpoint::Tcp(listener_port(&manifest));
    let dir = state_dir(&env);
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());

    // Shutdown is guarded like a call: no client header or token, no shutdown.
    let (status, _) = http(&tcp, "POST", "/api/shutdown", &[], "");
    assert_eq!(status, 403);
    let (status, _) = http(
        &tcp,
        "POST",
        "/api/shutdown",
        &[("x-shards-client", "1")],
        "",
    );
    assert_eq!(status, 401);
    assert_eq!(health(&tcp).0, 200, "still serving");

    let term = Command::new("kill")
        .args(["-TERM", &a.pid().to_string()])
        .status()
        .unwrap();
    assert!(term.success());
    let status = a.wait();
    assert!(status.success(), "a clean exit: {status}\n{}", a.output());
    assert!(!dir.join("core.json").exists(), "manifest removed");
    assert!(!dir.join("core.http-token").exists(), "token removed");
    assert!(!socket.exists(), "socket removed");
    assert!(!run_token(&env).exists(), "client token removed");

    let mut next = service(&env, "next");
    wait_manifest(&env, &mut next, Duration::from_secs(1));
}

#[test]
fn shutdown_clears_a_sigkilled_cores_manifest() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let dir = state_dir(&env);
    let socket = PathBuf::from(manifest["socket"].as_str().unwrap());
    a.child.kill().unwrap();
    a.wait();
    assert!(
        dir.join("core.json").exists(),
        "SIGKILL leaves the manifest"
    );
    assert!(
        std::fs::symlink_metadata(&socket).is_ok(),
        "SIGKILL leaves the socket"
    );
    assert!(run_token(&env).exists(), "SIGKILL leaves the token");

    let mut stop = run(&env, "stop", &["--shutdown"]);
    assert!(stop.wait().success(), "{}", stop.output());
    assert!(
        stop.output().contains("removed stale core manifest"),
        "{}",
        stop.output()
    );
    assert!(!dir.join("core.json").exists());
    assert!(!dir.join("core.http-token").exists());
    assert!(
        std::fs::symlink_metadata(&socket).is_err(),
        "the stale socket is removed"
    );
    assert!(!run_token(&env).exists(), "the stale token is removed");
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
