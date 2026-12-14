//! The resident core's Unix socket listener through the real binary: tokenless calls over
//! `core.sock`, the per-connection peer-uid check, stale socket recovery under the flock, and
//! the loopback TCP fallback when the socket path overflows `sun_path`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::ffi::OsStr;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::Value;
use shards_host::uds::{own_uid, peer_refused, SUN_PATH_LEN};
use support::*;

/// Set only in the uid-switched child of the peer test; names the socket it calls.
const PEER_CLIENT_ENV: &str = "SHARDS_TEST_PEER_CLIENT_SOCKET";
const PEER_RESULT: &str = "PEER-RESULT ";
const OTHER_UID: u32 = 65534;

fn call_health(ep: &Endpoint, headers: &[(&str, &str)]) -> (u16, Value) {
    http(ep, "POST", "/api/call/shards_health", headers, "{}")
}

fn socket_of(manifest: &Value) -> PathBuf {
    PathBuf::from(
        manifest["socket"]
            .as_str()
            .unwrap_or_else(|| panic!("the manifest names a socket: {manifest}")),
    )
}

#[test]
fn the_socket_answers_without_a_token_and_tcp_keeps_its_guard() {
    // Socket only: the default service.
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let dir = state_dir(&env);
    let socket = socket_of(&manifest);
    assert_eq!(
        socket,
        run_socket(&env),
        "the socket must sit where the phase-0 client dials it: {manifest}"
    );
    assert!(
        manifest["listener"].is_null(),
        "no TCP by default: {manifest}"
    );
    let (status, body) = call_health(&Endpoint::Unix(socket.clone()), &[]);
    assert_eq!(status, 200, "no token, no client header: {body}");
    assert_eq!(mode(&socket), 0o600);
    assert!(
        !dir.join("core.http-token").exists(),
        "a socket-only core writes no loopback token"
    );
    // The per-vault token the shared client reads is minted beside the socket, 0600; nothing
    // token-shaped is left in the state dir.
    assert_eq!(
        mode(&run_token(&env)),
        0o600,
        "the client's per-vault token must be written beside the socket"
    );
    let tokens: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("token"))
        .map(|e| e.path())
        .collect();
    assert!(tokens.is_empty(), "{tokens:?}");

    // Browser dev: --port adds loopback TCP, guarded exactly as before.
    let env = support::env();
    let mut b = run(&env, "b", &["--service", "--port", "0"]);
    let manifest = wait_manifest(&env, &mut b, DEADLINE);
    let socket = socket_of(&manifest);
    let tcp = Endpoint::Tcp(listener_port(&manifest));
    assert_eq!(call_health(&Endpoint::Unix(socket), &[]).0, 200);
    let (status, refusal) = call_health(&tcp, &[("x-shards-client", "1")]);
    assert_eq!(status, 401, "{refusal}");
    assert_eq!(refusal["kind"], "unauthorized", "{refusal}");
    let token_file = state_dir(&env).join("core.http-token");
    assert_eq!(mode(&token_file), 0o600);
    let token = std::fs::read_to_string(&token_file).unwrap();
    let (status, ok) = call_health(
        &tcp,
        &[("x-shards-client", "1"), ("x-shards-token", token.trim())],
    );
    assert_eq!(status, 200, "{ok}");
}

/// The uid-switched child's side of the peer test. It does nothing unless the parent test
/// re-executes this binary with [`PEER_CLIENT_ENV`] set.
#[test]
fn peer_child_entrypoint() {
    let Some(socket) = std::env::var_os(PEER_CLIENT_ENV) else {
        return;
    };
    let line = match UnixStream::connect(&socket) {
        Ok(stream) => {
            let (status, body) = exchange(
                stream,
                "localhost",
                "POST",
                "/api/call/shards_task_new",
                &[],
                r#"{"title":"Never written"}"#,
            );
            format!("{status} {body}")
        }
        Err(e) => format!("connect-error {e}"),
    };
    println!("{PEER_RESULT}{line}");
}

fn skip_to_pure_decision(why: &str) {
    println!("SKIP peer-uid refusal through the socket: {why}; asserting the peer decision");
    let me = own_uid();
    assert!(peer_refused(if me == OTHER_UID { 0 } else { OTHER_UID }));
    assert!(peer_refused(me.wrapping_add(1)));
    assert!(!peer_refused(me));
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_peer_with_another_uid_is_refused_before_dispatch() {
    if own_uid() != 0 {
        skip_to_pure_decision("not root, cannot switch a child to another uid");
        return;
    }
    let env = env();
    // Expose only this disposable test socket to the child uid. Never broaden
    // permissions on the user's actual home or authority directory.
    let socket = env.root.join("peer.sock");
    let mut a = run_with(
        &env,
        "a",
        &["--service"],
        &[("SHARDS_CORE_SOCKET", socket.as_os_str())],
    );
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    assert_eq!(socket_of(&manifest), socket);
    chmod(&env.root, 0o711);
    chmod(&socket, 0o666);
    // The child re-runs this test binary from a copy the other uid can execute.
    let exe = env.root.join("peer-client");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    chmod(&exe, 0o755);
    let out = Command::new(&exe)
        .args([
            "--exact",
            "peer_child_entrypoint",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(PEER_CLIENT_ENV, &socket)
        .uid(OTHER_UID)
        .gid(OTHER_UID)
        .output();
    let out = match out {
        Ok(o) if o.status.success() => o,
        Ok(o) => {
            return skip_to_pure_decision(&format!(
                "the uid {OTHER_UID} child failed ({}): {}",
                o.status,
                String::from_utf8_lossy(&o.stderr)
            ))
        }
        Err(e) => return skip_to_pure_decision(&format!("cannot spawn as uid {OTHER_UID}: {e}")),
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout
        .lines()
        .find_map(|l| l.split_once(PEER_RESULT).map(|(_, rest)| rest))
        .unwrap_or_else(|| panic!("no peer result:\n{stdout}"));
    let (status, body) = line.split_once(' ').unwrap();
    assert_eq!(status, "403", "{line}");
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["kind"], "forbidden", "{body}");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|m| m.contains(&OTHER_UID.to_string())),
        "{body}"
    );
    assert!(
        task_files(&env).is_empty(),
        "not dispatched: {:?}",
        task_files(&env)
    );
    // Our own uid is still served.
    assert_eq!(call_health(&Endpoint::Unix(socket), &[]).0, 200);
}

#[test]
fn a_sigkilled_cores_socket_is_replaced_under_the_new_lock() {
    let env = env();
    let mut a = service(&env, "a");
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let socket = socket_of(&manifest);
    let old = a.pid();
    a.child.kill().unwrap();
    a.wait();
    let meta = std::fs::symlink_metadata(&socket).unwrap();
    assert!(
        meta.file_type().is_socket(),
        "SIGKILL leaves the socket file"
    );
    assert!(
        UnixStream::connect(&socket).is_err(),
        "nobody listens on it"
    );

    let mut c = service(&env, "c");
    let manifest = wait_manifest(&env, &mut c, Duration::from_secs(1));
    assert_ne!(manifest["pid"].as_u64(), Some(u64::from(old)));
    assert_eq!(socket_of(&manifest), socket, "the same path, rebound");
    let (status, h) = health(&Endpoint::Unix(socket.clone()));
    assert_eq!(status, 200, "{h}");
    assert_eq!(h["pid"].as_u64(), Some(u64::from(c.pid())), "{h}");
    assert_eq!(mode(&socket), 0o600);
}

#[test]
fn an_overlong_socket_path_falls_back_to_loopback_tcp() {
    let env = env();
    let long = env.root.join("s".repeat(SUN_PATH_LEN)).join("core.sock");
    assert!(long.as_os_str().len() >= SUN_PATH_LEN);
    let vars: [(&str, &OsStr); 1] = [("SHARDS_CORE_SOCKET", long.as_os_str())];
    let mut a = run_with(&env, "a", &["--service"], &vars);
    let manifest = wait_manifest(&env, &mut a, DEADLINE);
    let dir = state_dir(&env);
    assert!(manifest["socket"].is_null(), "{manifest}");
    let tcp = Endpoint::Tcp(listener_port(&manifest));
    assert!(!long.exists() && !run_socket(&env).exists());

    let token_file = dir.join("core.http-token");
    assert_eq!(mode(&token_file), 0o600);
    let token = std::fs::read_to_string(&token_file).unwrap();
    let (status, refusal) = call_health(&tcp, &[("x-shards-client", "1")]);
    assert_eq!(status, 401, "{refusal}");
    let (status, ok) = call_health(
        &tcp,
        &[("x-shards-client", "1"), ("x-shards-token", token.trim())],
    );
    assert_eq!(status, 200, "{ok}");

    let mut ep = run_with(&env, "endpoint", &["--print-endpoint"], &vars);
    assert!(ep.wait().success(), "{}", ep.output());
    let printed = std::fs::read_to_string(&ep.out).unwrap();
    assert_eq!(printed.trim(), manifest["listener"].as_str().unwrap());

    // --shutdown still speaks the tokened loopback path to this core.
    let mut stop = run_with(&env, "stop", &["--shutdown"], &vars);
    assert!(stop.wait().success(), "{}", stop.output());
    assert!(a.wait().success(), "{}", a.output());
    assert!(!token_file.exists(), "the token dies with its listener");
}

#[test]
fn discovery_and_dispatch_share_profile_and_input_checks() {
    let env = env();
    let mut daemon = service(&env, "capabilities");
    let ep = endpoint(&wait_manifest(&env, &mut daemon, DEADLINE));
    let headers = [
        ("x-shards-protocol", "2"),
        ("x-shards-version", env!("CARGO_PKG_VERSION")),
        ("x-shards-mcp-profile", "memory"),
    ];
    let (status, body) = http(&ep, "GET", "/api/capabilities", &headers, "");
    assert_eq!(status, 200, "{body}");
    let ids = body["capabilities"]
        .as_array()
        .expect("authenticated discovery");
    assert!(ids.iter().any(|id| id == "shards_memory_list"));
    assert!(ids.iter().any(|id| id == "shards_memory_list.input.limit"));
    assert!(!ids
        .iter()
        .any(|id| id == "shards_task_new" || id == "host_status" || id == "cli.v1"));
    for (tool, args, expected) in [
        ("host_status", "{}", 403),
        ("shards_task_new", r#"{"title":"refused"}"#, 422),
        ("shards_memory_list", r#"{"unsupported":true}"#, 422),
    ] {
        let (status, body) = http(&ep, "POST", &format!("/api/call/{tool}"), &headers, args);
        assert_eq!(status, expected, "{tool}: {body}");
    }
}

#[test]
fn ranked_search_is_admitted_once_and_polled_by_its_caller() {
    let env = env();
    let mut daemon = service(&env, "jobs");
    let ep = endpoint(&wait_manifest(&env, &mut daemon, DEADLINE));
    let headers = [
        ("x-shards-protocol", "2"),
        ("x-shards-version", env!("CARGO_PKG_VERSION")),
        ("x-shards-actor", "reader"),
        ("x-shards-jobs", "1"),
    ];
    let (status, admission) = http(
        &ep,
        "POST",
        "/api/call/shards_search",
        &headers,
        r#"{"query":"test"}"#,
    );
    assert_eq!(status, 202, "{admission}");
    let handle = admission["job"].as_str().unwrap();
    let poll = format!("/api/jobs/shards_search/{handle}");
    let mut wrong = headers;
    wrong[2] = ("x-shards-actor", "another");
    assert_eq!(http(&ep, "GET", &poll, &wrong, "").0, 404);
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        let (status, result) = http(&ep, "GET", &poll, &headers, "");
        if status != 202 {
            assert_eq!(status, 200, "{result}");
            assert!(result.get("value").is_some());
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cli_discovery_includes_only_implemented_vault_commands_and_options() {
    let env = env();
    let mut daemon = service(&env, "cli-discovery");
    let ep = endpoint(&wait_manifest(&env, &mut daemon, DEADLINE));
    let (status, body) = http(
        &ep,
        "GET",
        "/api/capabilities",
        &[("x-shards-surface", "cli")],
        "",
    );
    assert_eq!(status, 200, "{body}");
    let ids = body["capabilities"].as_array().unwrap();
    for id in [
        "cli.v1.task.new",
        "cli.v1.task.new.input.due",
        "cli.v1.text-frame",
    ] {
        assert!(ids.iter().any(|entry| entry == id), "missing {id}");
    }
    assert!(!ids.iter().any(|entry| entry == "cli.v1.daemon.stop"));
}

/// `shape` is a verb argument, not a malformed request: an unknown value is 422 `validation`
/// with exit code 2, while any other query key stays 400 `bad_request`.
#[test]
fn an_unknown_shape_is_a_validation_failure_not_a_malformed_request() {
    let env = env();
    let mut daemon = service(&env, "shape");
    let ep = endpoint(&wait_manifest(&env, &mut daemon, DEADLINE));
    let call = |query: &str| {
        http(
            &ep,
            "POST",
            &format!("/api/call/shards_task_list{query}"),
            &[],
            "{}",
        )
    };
    // `shape=cli` is admitted only on the CLI surface, exactly as the CLI client sends it.
    let cli = |query: &str| {
        http(
            &ep,
            "POST",
            &format!("/api/call/shards_task_list{query}"),
            &[("x-shards-surface", "cli")],
            "{}",
        )
    };

    let (status, refusal) = call("?shape=xml");
    assert_eq!(status, 422, "{refusal}");
    assert_eq!(refusal["kind"], "validation", "{refusal}");
    assert_eq!(refusal["code"], 2, "{refusal}");
    assert_eq!(
        refusal["message"], "unknown shape 'xml': use shape=mcp or shape=cli",
        "{refusal}"
    );

    let (status, refusal) = call("?shape=");
    assert_eq!(status, 422, "{refusal}");
    assert_eq!(refusal["kind"], "validation", "{refusal}");

    let (status, refusal) = call("?shape=cli&shape=mcp");
    assert_eq!(status, 422, "{refusal}");
    assert_eq!(refusal["kind"], "validation", "{refusal}");

    // Absent is the agent-MCP rendering, and two spellings that agree are one value.
    for query in ["", "?shape=mcp", "?shape=mcp&shape=mcp"] {
        let (status, body) = call(query);
        assert_eq!(status, 200, "{query}: {body}");
    }
    for query in ["?shape=cli", "?shape=cli&shape=cli"] {
        let (status, body) = cli(query);
        assert_eq!(status, 200, "{query}: {body}");
    }

    // A different key is still the client's malformed request.
    let (status, refusal) = call("?annotate=0");
    assert_eq!(status, 400, "{refusal}");
    assert_eq!(refusal["kind"], "bad_request", "{refusal}");
    assert_eq!(
        refusal["message"], "unknown /api/call query 'annotate=0'; only shape=mcp|cli is defined",
        "{refusal}"
    );

    assert!(
        task_files(&env).is_empty(),
        "no refused query reached the dispatcher: {:?}",
        task_files(&env)
    );
}
