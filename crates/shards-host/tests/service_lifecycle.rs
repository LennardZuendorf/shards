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
    assert_eq!(h["protocol"], shards::core_client::PROTOCOL, "{h}");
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

    let (status, refusal) = call("1");
    assert_eq!(status, 409, "{refusal}");
    assert_eq!(refusal["kind"], "protocol_mismatch", "{refusal}");
    assert_eq!(refusal["code"], 1, "{refusal}");
    assert_eq!(
        refusal["message"], "core speaks protocol 2, client 1",
        "{refusal}"
    );
    assert!(
        task_files(&env).is_empty(),
        "not dispatched: {:?}",
        task_files(&env)
    );

    let (status, ok) = call("2");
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

#[test]
fn unused_daemon_exits_after_its_idle_interval() {
    let env = env();
    let mut daemon = run_with(
        &env,
        "idle",
        &["--service"],
        &[("SHARDS_CORE_IDLE_TIMEOUT", std::ffi::OsStr::new("1"))],
    );
    let manifest = wait_manifest(&env, &mut daemon, DEADLINE);
    assert_eq!(health(&endpoint(&manifest)).0, 200);
    assert!(daemon.wait().success());
    assert!(read_manifest(&env).is_none());
}

#[test]
fn different_home_and_runtime_do_not_create_a_second_daemon() {
    let env = env();
    let mut first = service(&env, "first");
    let manifest = wait_manifest(&env, &mut first, DEADLINE);
    let alternative = env.root.join("alternate");
    std::fs::create_dir(&alternative).unwrap();
    let mut other = run_with(
        &env,
        "other",
        &["--service"],
        &[
            ("HOME", alternative.as_os_str()),
            ("XDG_RUNTIME_DIR", alternative.as_os_str()),
        ],
    );
    assert!(other.wait().success(), "{}", other.output());
    assert!(other.output().contains(&format!("pid {}", first.pid())));
    assert_eq!(health(&endpoint(&manifest)).1["pid"], first.pid());
}

#[test]
fn operator_management_survives_a_data_protocol_upgrade() {
    let env = env();
    let mut daemon = service(&env, "original");
    let manifest = wait_manifest(&env, &mut daemon, DEADLINE);
    let ep = endpoint(&manifest);
    let version = [
        ("x-shards-protocol", "999"),
        ("x-shards-version", "999.0.0"),
    ];
    assert_eq!(http(&ep, "GET", "/api/health", &version, "").0, 409);
    let (status, observed) = http(&ep, "GET", "/api/daemon/status", &version, "");
    assert_eq!(status, 200);
    assert_eq!(observed["pid"], daemon.pid());
    assert_eq!(observed["config_path"].as_str(), env.config.to_str());
    assert_eq!(http(&ep, "POST", "/api/shutdown", &version, "{}").0, 200);
    assert!(daemon.wait().success());
}

#[test]
fn modifying_enabled_roots_requires_restart_before_agent_dispatch() {
    let env = env();
    let mut daemon = service(&env, "bound");
    let manifest = wait_manifest(&env, &mut daemon, DEADLINE);
    let ep = endpoint(&manifest);
    let headers = [
        ("x-shards-protocol", "2"),
        ("x-shards-version", env!("CARGO_PKG_VERSION")),
    ];
    let cfg = std::fs::read_to_string(&env.config).unwrap();
    let new_config = env.root.join("replacement.toml");
    std::fs::write(
        &new_config,
        format!("{cfg}\n[spaces]\nnotes = \"other-notes\"\n"),
    )
    .unwrap();
    std::fs::rename(new_config, &env.config).unwrap();
    let (status, error) = http(
        &ep,
        "POST",
        "/api/call/shards_note_new",
        &headers,
        r#"{"title":"new"}"#,
    );
    assert_eq!(status, 422, "{error}");
    assert!(error.to_string().contains("rebind"), "{error}");
    assert!(!env.vault.join("other-notes").exists());
}

#[test]
fn a_client_must_revalidate_the_binding_after_a_daemon_restart() {
    let env = env();
    let mut daemon = service(&env, "first");
    let manifest = wait_manifest(&env, &mut daemon, DEADLINE);
    let ep = endpoint(&manifest);
    let (status, health) = http(&ep, "GET", "/api/health", &[], "");
    assert_eq!(status, 200);
    let old = health["instance_id"].as_str().unwrap();
    let cfg = shards::config::load_config(Some(&env.config), Some(&env.vault)).unwrap();
    let stable = cfg.binding_id(&env.config);
    assert_eq!(health["binding_id"], stable);
    assert!(http(&ep, "POST", "/api/shutdown", &[], "{}").0 == 200);
    assert!(daemon.wait().success());
    // Even an identical file can bind a different directory inode after an upgrade.
    let mut next = service(&env, "next");
    let next_manifest = wait_manifest(&env, &mut next, DEADLINE);
    let ep = endpoint(&next_manifest);
    assert_eq!(
        http(
            &ep,
            "GET",
            "/api/capabilities",
            &[
                ("x-shards-binding", &stable),
                ("x-shards-protocol", "2"),
                ("x-shards-version", env!("CARGO_PKG_VERSION"))
            ],
            ""
        )
        .0,
        200
    );
    let (status, error) = http(
        &ep,
        "POST",
        "/api/call/shards_note_new",
        &[
            ("x-shards-binding", &stable),
            ("x-shards-instance", old),
            ("x-shards-protocol", "2"),
            ("x-shards-version", env!("CARGO_PKG_VERSION")),
        ],
        r#"{"title":"blocked"}"#,
    );
    assert_eq!(status, 409, "{error}");
    assert_eq!(error["kind"], "binding_mismatch");
    assert!(!env.vault.join("other-notes").exists());
}

#[test]
fn editing_the_idle_timeout_releases_a_previously_continuous_daemon() {
    let env = env();
    let cfg = std::fs::read_to_string(&env.config).unwrap();
    let continuous = cfg.replace("[core]", "[core]\nidle_timeout_s = 0");
    std::fs::write(&env.config, &continuous).unwrap();
    let mut daemon = service(&env, "idle-config");
    let manifest = wait_manifest(&env, &mut daemon, DEADLINE);
    assert_eq!(health(&endpoint(&manifest)).1["idle_exit_in"], 0);
    std::fs::write(
        &env.config,
        cfg.replace("[core]", "[core]\nidle_timeout_s = 1"),
    )
    .unwrap();
    assert!(daemon.wait().success());
}

#[test]
fn management_refuses_to_report_stopped_while_a_lock_owner_is_starting() {
    let env = env();
    let dir = state_dir(&env);
    shards::core_spawn::verify_state_path(&dir, true).unwrap();
    let _owner = shards_host::core_service::CoreLock::try_acquire(&dir)
        .unwrap()
        .unwrap();
    let result = shards::core_spawn::running_daemon(&env.vault, &env.config);
    assert!(result.unwrap_err().to_string().contains("lock is held"));
}

#[test]
fn management_and_new_launches_refuse_a_legacy_lock_in_an_unrelated_runtime() {
    let env = env();
    let old = env
        .root
        .join("different-login")
        .join("shards")
        .join(shards_host::core_service::vault_key(&env.vault));
    std::fs::create_dir_all(&old).unwrap();
    let _legacy = shards_host::core_service::CoreLock::try_acquire(&old)
        .unwrap()
        .unwrap();
    let err = shards::core_spawn::running_daemon(&env.vault, &env.config).unwrap_err();
    assert!(err.to_string().contains("legacy daemon"), "{err}");
    let mut next = service(&env, "new");
    assert!(!next.wait().success());
    assert!(next.output().contains("legacy daemon"));
    assert!(read_manifest(&env).is_none());
}

#[test]
fn sigterm_drains_an_admitted_job_after_the_http_request_has_finished() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    let env = env();
    let cfg = std::fs::read_to_string(&env.config).unwrap();
    std::fs::write(
        &env.config,
        format!("{cfg}\n[search]\ncollection = \"test\"\n"),
    )
    .unwrap();
    let indexed = env.root.join("indexed");
    std::fs::write(
        &indexed,
        r#"#!/bin/sh
touch "$SHARDS_TEST_JOB_DIR/started"
for i in 1 2 3 4 5; do
  [ -f "$SHARDS_TEST_JOB_DIR/release" ] && break
  sleep 1
done
touch "$SHARDS_TEST_JOB_DIR/completed"
echo '{"query":"test","results":[]}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&indexed, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut daemon = run_with(
        &env,
        "busy",
        &["--service"],
        &[
            ("SHARDS_INDEXED_BIN", indexed.as_os_str()),
            ("SHARDS_TEST_JOB_DIR", env.root.as_os_str()),
        ],
    );
    let ep = endpoint(&wait_manifest(&env, &mut daemon, DEADLINE));
    let (status, admitted) = http(
        &ep,
        "POST",
        "/api/call/shards_search",
        &[("x-shards-jobs", "1")],
        r#"{"query":"test"}"#,
    );
    assert_eq!(status, 202, "{admitted}");
    let until = Instant::now() + DEADLINE;
    while !env.root.join("started").exists() {
        assert!(
            Instant::now() < until,
            "the admitted job never started: {}",
            daemon.output()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(Command::new("kill")
        .args(["-TERM", &daemon.pid().to_string()])
        .status()
        .unwrap()
        .success());
    // Wait until the graceful shutdown has stopped accepting connections.
    let socket = shards_host::core_service::client_socket_path(&env.vault).unwrap();
    while std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    let lock = std::fs::File::open(state_dir(&env).join("core.lock")).unwrap();
    let held = rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive);
    let still_published = read_manifest(&env).is_some();
    std::fs::write(env.root.join("release"), "").unwrap();
    assert_eq!(
        held,
        Err(rustix::io::Errno::WOULDBLOCK),
        "the lock must protect the admitted job until it returns"
    );
    assert!(still_published, "in-flight job lost its manifest");
    assert!(daemon.wait().success());
    assert!(env.root.join("completed").exists());
    assert!(read_manifest(&env).is_none());
}
