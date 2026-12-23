//! The opt-in tailnet listener of a `--service` core, through the real binary
//! (`tech-resident-core-network-threat-model.md`, `tech-resident-core-transport.md` § Network).
//!
//! The bind rule refuses before anything is bound, the token file is a precondition of binding,
//! and the network guard refuses in its documented order with an error envelope. Every network
//! listener here binds 127.0.0.1 (the bind rule always allows loopback) on an ephemeral port, so
//! no test needs a real tailnet.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;

/// Every bind refusal names the Tailscale range.
const RULE: &str = "100.64.0.0/10";
const LOOPBACK: &str = "expose = \"tailnet\"\nbind = \"127.0.0.1\"\nport = 0\nactor = \"tester\"\n";
const WRITE: &str = "scopes = [\"read\", \"write\"]\n";
/// Long enough for the backoff and the held calls; a hang still fails.
const SLOW: Duration = Duration::from_secs(60);
const NETWORK_LINE: &str = "shards-host network listening on http://127.0.0.1:";

/// Replace this env's `[core.network]` table with `table`.
fn configure(env: &Env, table: &str) {
    let text = std::fs::read_to_string(&env.config).unwrap();
    let base = text.split("\n[core.network]\n").next().unwrap().to_owned();
    std::fs::write(&env.config, format!("{base}\n[core.network]\n{table}")).unwrap();
}

fn network_env(table: &str) -> Env {
    let env = env();
    configure(&env, table);
    env
}

fn vault_key(vault: &Path) -> String {
    shards_host::core_service::vault_key(vault)
}

fn token_for(vault: &Path) -> String {
    format!("v1.{}.{}", vault_key(vault), "ab".repeat(32))
}

fn plant(path: &Path, text: &str, mode: u32) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A refused start: non-zero, the tailnet rule named on stderr, nothing bound or published.
fn assert_refused(env: &Env, label: &str, vars: &[(&str, &OsStr)], why: &str) -> String {
    let mut core = run_with(env, label, &["--service"], vars);
    let status = core.wait();
    let stderr = std::fs::read_to_string(&core.err).unwrap_or_default();
    let output = core.output();
    assert!(
        !status.success(),
        "{why}: the daemon must refuse to start\n{output}"
    );
    assert!(
        stderr.contains(RULE),
        "{why}: stderr names the tailnet rule\n{output}"
    );
    assert!(read_manifest(env).is_none(), "{why}: no manifest\n{output}");
    assert!(
        !run_socket(env).exists(),
        "{why}: no socket was bound\n{output}"
    );
    assert!(
        !output.contains("listening on"),
        "{why}: no listener\n{output}"
    );
    stderr
}

struct Reply {
    status: u16,
    head: String,
    body: Value,
    raw: String,
}

fn request_head(
    host: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    len: usize,
) -> String {
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {len}\r\n"
    );
    if path.starts_with("/api/call") || path == "/api/capabilities" {
        head.push_str(&format!(
            "x-shards-protocol: {}\r\nx-shards-version: {}\r\n",
            shards::core_client::PROTOCOL,
            env!("CARGO_PKG_VERSION")
        ));
    }
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    head
}

/// One raw HTTP/1.1 exchange on loopback TCP with an explicit `Host`.
fn request(
    port: u16,
    host: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Reply {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(SLOW)).unwrap();
    let head = request_head(host, method, path, headers, body.len());
    exchange_raw(stream.try_clone().unwrap(), stream, head, body.to_vec())
}

/// One raw HTTP/1.1 exchange on the core's Unix socket.
fn socket_request(socket: &Path, method: &str, path: &str, body: &[u8]) -> Reply {
    let stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(SLOW)).unwrap();
    let head = request_head("localhost", method, path, &[], body.len());
    exchange_raw(stream.try_clone().unwrap(), stream, head, body.to_vec())
}

/// Write the request from a second handle while this one reads, so a reply the server sends
/// before it has read the whole body (a 413) is never lost to the reset that follows.
fn exchange_raw<R: Read, W: Write + Send + 'static>(
    mut reader: R,
    mut writer: W,
    head: String,
    body: Vec<u8>,
) -> Reply {
    let sender = std::thread::spawn(move || {
        let _ = writer
            .write_all(head.as_bytes())
            .and_then(|()| writer.write_all(&body));
    });
    let mut bytes = Vec::new();
    let _ = reader.read_to_end(&mut bytes);
    let _ = sender.join();
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (status, body) = parse_response(&raw);
    let head = raw
        .split_once("\r\n\r\n")
        .map_or(raw.as_str(), |(h, _)| h)
        .to_owned();
    Reply {
        status,
        head,
        body,
        raw,
    }
}

fn assert_refusal(reply: &Reply, status: u16, kind: &str, code: i64) {
    assert_eq!(reply.status, status, "{}", reply.raw);
    assert_eq!(reply.body["kind"], kind, "{}", reply.raw);
    assert_eq!(reply.body["code"], code, "{}", reply.raw);
}

/// The port of the network listener, from the line the daemon prints once it serves.
fn network_port(core: &mut Proc) -> u16 {
    let until = Instant::now() + DEADLINE;
    loop {
        let out = std::fs::read_to_string(&core.out).unwrap_or_default();
        if let Some(port) = out
            .lines()
            .find_map(|l| l.strip_prefix(NETWORK_LINE))
            .and_then(|p| p.trim().parse().ok())
        {
            return port;
        }
        if let Some(status) = core.child.try_wait().unwrap() {
            panic!(
                "the core exited ({status}) without a network listener\n{}",
                core.output()
            );
        }
        if Instant::now() > until {
            panic!("no network listener within {DEADLINE:?}\n{}", core.output());
        }
        std::thread::sleep(POLL);
    }
}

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

fn md_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(md_files(&p));
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
    out
}

/// A running core with a network listener. `core` drops (and is killed) before `env`.
struct Net {
    core: Proc,
    port: u16,
    token: String,
    key: String,
    env: Env,
}

impl Net {
    fn start(table: &str) -> Net {
        Net::start_in(network_env(table), "net", &["--service", "--no-idle"])
    }

    fn start_in(env: Env, label: &str, args: &[&str]) -> Net {
        let mut core = run(&env, label, args);
        wait_manifest(&env, &mut core, DEADLINE);
        let port = network_port(&mut core);
        let token = std::fs::read_to_string(state_dir(&env).join("core.token"))
            .unwrap()
            .trim()
            .to_owned();
        let key = vault_key(&env.vault);
        Net {
            core,
            port,
            token,
            key,
            env,
        }
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
        request(
            self.port,
            &self.host(),
            method,
            path,
            headers,
            body.as_bytes(),
        )
    }

    /// `send` with the bearer and the vault header.
    fn authed(&self, method: &str, path: &str, extra: &[(&str, &str)], body: &str) -> Reply {
        let bearer = format!("Bearer {}", self.token);
        let mut headers = vec![
            ("authorization", bearer.as_str()),
            ("x-shards-vault", self.key.as_str()),
        ];
        headers.extend_from_slice(extra);
        self.send(method, path, &headers, body)
    }

    fn call(&self, tool: &str, args: Value) -> Reply {
        self.authed("POST", &format!("/api/call/{tool}"), &[], &args.to_string())
    }

    /// The local Unix socket of the same core.
    fn socket(&self) -> Endpoint {
        endpoint(&read_manifest(&self.env).unwrap())
    }

    fn socket_path(&self) -> PathBuf {
        match self.socket() {
            Endpoint::Unix(path) => path,
            Endpoint::Tcp(port) => panic!("the core serves a socket, not only TCP {port}"),
        }
    }

    fn audit(&self) -> Vec<Value> {
        let path = state_dir(&self.env).join("core-audit.log");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("audit line is JSON: {l}")))
            .collect()
    }
}

// Card case 1: a LAN, wildcard, public or hostname bind is refused at start-up.
#[test]
fn a_lan_wildcard_or_hostname_bind_is_refused_before_anything_is_bound() {
    for bind in [
        "192.168.1.5",
        "0.0.0.0",
        "::",
        "8.8.8.8",
        "100.128.0.1",
        "fd7a:115c:a1e1::1",
        "example.com",
        "localhost",
    ] {
        let env = network_env(&format!(
            "expose = \"tailnet\"\nbind = \"{bind}\"\nport = 0\nactor = \"tester\"\n"
        ));
        let stderr = assert_refused(&env, "lan", &[], bind);
        assert!(
            !state_dir(&env).join("core.token").exists(),
            "{bind}: a refused bind mints no token\n{stderr}"
        );
    }
}

// D1: `SHARDS_CORE_BIND` overrides `bind` and implies the tailnet unless the file says off.
#[test]
fn the_bind_env_implies_tailnet_unless_the_file_says_off() {
    let lan = [("SHARDS_CORE_BIND", OsStr::new("192.168.1.5"))];
    let env = network_env("actor = \"tester\"\nport = 0\n");
    assert_refused(
        &env,
        "implied",
        &lan,
        "SHARDS_CORE_BIND implies the tailnet",
    );

    configure(&env, "expose = \"off\"\nbind = \"192.168.1.5\"\n");
    let mut off = run_with(&env, "off", &["--service", "--no-idle"], &lan);
    wait_manifest(&env, &mut off, DEADLINE);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !off.output().contains(NETWORK_LINE),
        "an explicit expose = \"off\" wins over the env\n{}",
        off.output()
    );
    drop(off);

    configure(&env, "bind = \"127.0.0.1\"\nport = 0\nactor = \"tester\"\n");
    let expose = [("SHARDS_CORE_EXPOSE", OsStr::new("tailnet"))];
    let mut on = run_with(&env, "on", &["--service", "--no-idle"], &expose);
    wait_manifest(&env, &mut on, DEADLINE);
    network_port(&mut on);
}

// Card case 2: authentication is a precondition of binding.
#[test]
fn a_tailnet_bind_needs_an_existing_private_token_for_this_vault() {
    let env = env();
    let missing = env.root.join("missing.token");
    configure(
        &env,
        &format!(
            "expose = \"tailnet\"\nbind = \"100.100.1.1\"\nport = 0\nactor = \"tester\"\n\
             token_file = \"{}\"\n",
            missing.display()
        ),
    );
    let stderr = assert_refused(&env, "missing", &[], "a missing token_file");
    assert!(stderr.contains(&missing.display().to_string()), "{stderr}");
    assert!(!missing.exists(), "an explicit token_file is never minted");

    let wide = env.root.join("wide.token");
    plant(&wide, &token_for(&env.vault), 0o644);
    configure(
        &env,
        &format!(
            "expose = \"tailnet\"\nbind = \"100.100.1.1\"\nport = 0\nactor = \"tester\"\n\
             token_file = \"{}\"\n",
            wide.display()
        ),
    );
    let stderr = assert_refused(&env, "wide", &[], "a 0644 token_file");
    assert!(stderr.contains("0600"), "{stderr}");
    assert_eq!(
        mode(&wide),
        0o644,
        "a refused token file is never re-permissioned"
    );

    // The precondition does not depend on the address: loopback refuses the same files.
    configure(
        &env,
        &format!("{LOOPBACK}token_file = \"{}\"\n", missing.display()),
    );
    assert_refused(
        &env,
        "missing-loopback",
        &[],
        "a missing token_file on loopback",
    );

    let default = planted_state_dir(&env).join("core.token");
    configure(&env, LOOPBACK);
    for (label, text, file_mode) in [
        ("wide-default", token_for(&env.vault), 0o644),
        ("foreign", token_for(Path::new("/another/vault")), 0o600),
        ("malformed", "not-a-token".to_string(), 0o600),
    ] {
        plant(&default, &text, file_mode);
        assert_refused(&env, label, &[], label);
        assert_eq!(
            std::fs::read_to_string(&default).unwrap(),
            text,
            "{label}: untouched"
        );
        assert_eq!(mode(&default), file_mode, "{label}: never re-permissioned");
    }
}

#[test]
fn the_network_listener_does_not_start_without_an_actor() {
    let env = network_env("expose = \"tailnet\"\nbind = \"127.0.0.1\"\nport = 0\n");
    let mut core = run(&env, "no-actor", &["--service"]);
    let status = core.wait();
    let stderr = std::fs::read_to_string(&core.err).unwrap();
    assert!(!status.success(), "{}", core.output());
    assert!(stderr.contains("[core.network].actor"), "{stderr}");
    assert!(read_manifest(&env).is_none());
    assert!(!run_socket(&env).exists());
}

// Card case 3: any Origin is refused on the network; loopback keeps its loopback-origin rule.
#[test]
fn any_origin_is_refused_on_the_network_and_loopback_keeps_its_rule() {
    let env = network_env(&format!("{LOOPBACK}{WRITE}"));
    let net = Net::start_in(env, "origin", &["--service", "--no-idle", "--port", "0"]);
    for origin in [
        "http://evil.example",
        "http://localhost:5173",
        "http://127.0.0.1",
        "tauri://localhost",
        "null",
    ] {
        for reply in [
            net.authed("GET", "/api/health", &[("origin", origin)], ""),
            net.authed(
                "POST",
                "/api/call/shards_task_list",
                &[("origin", origin)],
                "{}",
            ),
        ] {
            assert_refusal(&reply, 403, "forbidden", 2);
            assert!(
                !reply.head.to_ascii_lowercase().contains("access-control-"),
                "no CORS header: {}",
                reply.head
            );
        }
    }
    assert_eq!(net.authed("GET", "/api/health", &[], "").status, 200);

    let tcp = Endpoint::Tcp(listener_port(&read_manifest(&net.env).unwrap()));
    let launch = std::fs::read_to_string(state_dir(&net.env).join("core.http-token")).unwrap();
    let loopback = |origin: &str| {
        http(
            &tcp,
            "POST",
            "/api/call/shards_task_list",
            &[
                ("x-shards-client", "1"),
                ("x-shards-token", launch.trim()),
                ("origin", origin),
            ],
            "{}",
        )
    };
    let (status, reply) = loopback("http://localhost:5173");
    assert_eq!(status, 200, "a loopback origin stays accepted: {reply}");
    let (status, reply) = loopback("http://evil.example");
    assert_eq!(status, 403, "{reply}");
    assert_eq!(reply["kind"], "forbidden", "{reply}");
}

// Card case 4: `host_*` is 404 on the network and never dispatched.
#[test]
fn host_tools_answer_404_on_the_network_and_are_never_dispatched() {
    let net = Net::start(&format!("{LOOPBACK}{WRITE}"));
    let target = net.env.vault.join("tasks/open/t-ZZZZ.md");
    let restore = json!({
        "path": target.display().to_string(),
        "content": "---\nid: t-ZZZZ\ntype: task\ntitle: Planted\nstatus: open\n---\n",
    });
    for (tool, args) in [
        ("host_task_list", json!({})),
        ("host_restore", restore.clone()),
        ("host_task_delete", json!({"id": "t-ZZZZ"})),
        ("host_status", json!({})),
    ] {
        assert_refusal(&net.call(tool, args.clone()), 404, "not_found", 3);
        let forged = net.authed(
            "POST",
            &format!("/api/call/{tool}"),
            &[
                ("x-shards-ui-session", "forged"),
                ("x-shards-surface", "cli"),
            ],
            &args.to_string(),
        );
        assert_refusal(&forged, 404, "not_found", 3);
        // Unauthenticated, the route rule still answers first.
        let bare = net.send("POST", &format!("/api/call/{tool}"), &[], &args.to_string());
        assert_refusal(&bare, 404, "not_found", 3);
    }
    assert_refusal(
        &net.call("host%5Frestore", restore.clone()),
        404,
        "not_found",
        3,
    );
    assert!(!target.exists(), "host_restore was never dispatched");
    assert!(task_files(&net.env).is_empty(), "no task file was created");

    let audit = net.audit();
    assert!(
        audit
            .iter()
            .any(|l| l["tool"] == "host_task_list" && l["status"] == 404),
        "{audit:?}"
    );
    assert!(
        !audit.iter().any(|l| l["status"] != 404),
        "nothing on the network was dispatched: {audit:?}"
    );

    // The local socket still answers 403 host_tool_refused, as before.
    let (status, reply) = http(&net.socket(), "POST", "/api/call/host_task_list", &[], "{}");
    assert_eq!(status, 403, "{reply}");
    assert_eq!(reply["kind"], "host_tool_refused", "{reply}");
}

// Card case 5: failures back off the next attempt; a success resets the counter.
#[test]
fn wrong_tokens_back_off_the_next_attempt_and_success_resets_it() {
    let net = Net::start(LOOPBACK);
    let wrong = [
        format!("Bearer v1.{}.{}", net.key, "0".repeat(64)),
        format!("Bearer {}", token_for(Path::new("/another/vault"))),
        "Bearer guess".to_string(),
        format!("Bearer {}", net.token.to_uppercase()),
        format!("Bearer {}x", net.token),
    ];
    for bearer in &wrong {
        let reply = net.send(
            "GET",
            "/api/health",
            &[("authorization", bearer), ("x-shards-vault", &net.key)],
            "",
        );
        assert_refusal(&reply, 401, "unauthorized", 2);
    }
    let started = Instant::now();
    let reply = net.authed("GET", "/api/health", &[], "");
    let waited = started.elapsed();
    assert_eq!(reply.status, 200, "{}", reply.raw);
    assert!(
        waited >= Duration::from_secs(1),
        "the correct token waits out the backoff first: {waited:?}"
    );

    let started = Instant::now();
    let reply = net.send(
        "POST",
        "/api/call/shards_task_list",
        &[("x-shards-token", &net.token), ("x-shards-vault", &net.key)],
        "{}",
    );
    assert_eq!(reply.status, 200, "{}", reply.raw);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "a success resets the backoff: {:?}",
        started.elapsed()
    );
}

/// A `shards_note_new` request body of exactly `total` bytes.
fn padded_note(total: usize) -> String {
    let head = r#"{"title":"Big","body":""#;
    let tail = r#""}"#;
    format!(
        "{head}{}{tail}",
        "a".repeat(total - head.len() - tail.len())
    )
}

fn assert_domain_validation(body: &Value) {
    assert_eq!(body["kind"], "domain", "{body}");
    let inner: Value = serde_json::from_str(body["message"].as_str().unwrap()).unwrap();
    assert_eq!(inner["kind"], "validation", "{inner}");
}

// Card case 6a: the 16 MiB wire cap, on every listener.
#[test]
fn a_body_over_16_mib_is_413_on_every_listener_without_dispatch() {
    let net = Net::start(&format!("{LOOPBACK}{WRITE}"));
    let body = padded_note(16 * 1024 * 1024 + 1);
    let reply = net.authed("POST", "/api/call/shards_note_new", &[], &body);
    assert_refusal(&reply, 413, "payload_too_large", 2);
    let reply = socket_request(
        &net.socket_path(),
        "POST",
        "/api/call/shards_note_new",
        body.as_bytes(),
    );
    assert_refusal(&reply, 413, "payload_too_large", 2);
    assert!(md_files(&net.env.vault).is_empty(), "nothing was written");
}

// Card case 6b: 5 MiB is under the wire cap; the vault's 4 MiB document limit refuses it.
#[test]
fn a_5_mib_note_passes_the_wire_and_the_domain_refuses_it() {
    let net = Net::start(&format!("{LOOPBACK}{WRITE}"));
    let body = padded_note(5 * 1024 * 1024);
    let reply = net.authed("POST", "/api/call/shards_note_new", &[], &body);
    assert_eq!(reply.status, 422, "{}", reply.head);
    assert_domain_validation(&reply.body);
    let reply = socket_request(
        &net.socket_path(),
        "POST",
        "/api/call/shards_note_new",
        body.as_bytes(),
    );
    assert_eq!(reply.status, 422, "{}", reply.head);
    assert_domain_validation(&reply.body);
    assert!(md_files(&net.env.vault).is_empty(), "nothing was written");
}

// Card case 6c: 8 permits and a 1 s queue deadline, then 503 core_busy.
#[test]
fn a_ninth_concurrent_call_is_core_busy_after_the_queue_deadline() {
    let net = Net::start(&format!("{LOOPBACK}{WRITE}"));
    let reply = net.call("shards_task_new", json!({"title": "Held"}));
    assert_eq!(reply.status, 200, "{}", reply.raw);
    let id = reply.body["value"]["id"].as_str().unwrap().to_owned();
    let lock = net
        .env
        .vault
        .join("tasks")
        .join(".locks")
        .join(format!("{id}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, std::process::id().to_string()).unwrap();

    let held: Vec<_> = (0..8)
        .map(|n| {
            let (port, token, key, id) = (net.port, net.token.clone(), net.key.clone(), id.clone());
            std::thread::spawn(move || {
                let bearer = format!("Bearer {token}");
                let body = json!({"task_id": id, "text": format!("held {n}")}).to_string();
                request(
                    port,
                    &format!("127.0.0.1:{port}"),
                    "POST",
                    "/api/call/shards_task_append",
                    &[("authorization", &bearer), ("x-shards-vault", &key)],
                    body.as_bytes(),
                )
            })
        })
        .collect();
    until("eight calls to hold every permit", DEADLINE, || {
        net.authed("GET", "/api/health", &[], "").body["in_flight"]
            .as_u64()
            .is_some_and(|n| n >= 8)
    });

    let started = Instant::now();
    let busy = net.call(
        "shards_task_append",
        json!({"task_id": id, "text": "ninth"}),
    );
    let waited = started.elapsed();
    assert_refusal(&busy, 503, "core_busy", 1);
    let message = busy.body["message"].as_str().unwrap_or_default();
    assert!(message.contains("daemon is busy"), "{message}");
    assert!(
        waited >= Duration::from_secs(1),
        "after the queue deadline: {waited:?}"
    );

    std::fs::remove_file(&lock).unwrap();
    for call in held {
        let reply = call.join().unwrap();
        assert_eq!(reply.status, 200, "{}", reply.raw);
    }
}

// Card case 7: the token reaches no response, no log line, no audit line and no stderr.
#[test]
fn the_network_token_is_minted_private_and_never_leaves_its_file() {
    let env = network_env(&format!("{LOOPBACK}{WRITE}"));
    let path = state_dir(&env).join("core.token");
    assert!(!path.exists());
    let net = Net::start_in(env, "leak", &["--service", "--no-idle"]);
    assert_eq!(mode(&path), 0o600);
    assert!(
        net.token.starts_with(&format!("v1.{}.", net.key)),
        "the token names this vault"
    );
    let secret = net.token.rsplit('.').next().unwrap().to_owned();
    assert_eq!(secret.len(), 64);
    assert!(secret
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));

    let near = format!("{}0", net.token);
    let seen = [
        net.authed("GET", "/api/health", &[], ""),
        net.authed("GET", "/api/capabilities", &[], ""),
        net.call("shards_task_list", json!({})),
        net.call("host_status", json!({})),
        net.authed("GET", "/api/events", &[], ""),
        net.authed(
            "GET",
            "/api/health",
            &[("origin", "http://evil.example")],
            "",
        ),
        net.send("GET", "/api/health", &[("x-shards-token", &near)], ""),
        net.call(
            "shards_task_new",
            json!({"title": "Leak", "owner": "mallory"}),
        ),
        net.call("shards_task_new", json!({"title": "Leak"})),
    ];
    for reply in &seen {
        assert!(
            !reply.raw.contains(&secret),
            "a response carried the token: {}",
            reply.head
        );
    }

    let (status, reply) = http(
        &net.socket(),
        "POST",
        "/api/shutdown",
        &[("x-shards-client", "1")],
        "",
    );
    assert_eq!(status, 200, "{reply}");
    let Net {
        mut core,
        env,
        token,
        ..
    } = net;
    assert!(core.wait().success(), "{}", core.output());
    let dir = state_dir(&env);
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let stderr = read(&core.err);
    for (what, text) in [
        ("stdout", read(&core.out)),
        ("stderr", stderr.clone()),
        ("core-audit.log", read(&dir.join("core-audit.log"))),
        ("core.log", read(&dir.join("core.log"))),
        ("core.json", read(&dir.join("core.json"))),
    ] {
        assert!(!text.contains(&secret), "{what} carried the token");
    }
    assert!(
        stderr.contains(&path.display().to_string()),
        "minting logs the path: {stderr}"
    );
    assert!(
        stderr.contains("refused"),
        "the wrong token is logged: {stderr}"
    );
    assert_eq!(read(&path), token, "the token survives --shutdown");
    assert_eq!(mode(&path), 0o600);

    let again = Net::start_in(env, "again", &["--service", "--no-idle"]);
    assert_eq!(again.token, token, "a restart reuses the persistent token");
    assert_eq!(again.authed("GET", "/api/health", &[], "").status, 200);
}

// Card case 8: the vault header is required and must name this vault.
#[test]
fn the_vault_header_is_required_and_must_match() {
    let net = Net::start(LOOPBACK);
    let bearer = format!("Bearer {}", net.token);
    let digest = shards::core_client::vault_digest(&net.env.vault).unwrap();
    let other = vault_key(Path::new("/another/vault"));
    for vault in [None, Some(digest.as_str()), Some(other.as_str()), Some("")] {
        let mut headers = vec![("authorization", bearer.as_str())];
        headers.extend(vault.map(|v| ("x-shards-vault", v)));
        for (method, path) in [
            ("GET", "/api/health"),
            ("POST", "/api/call/shards_task_list"),
        ] {
            let reply = net.send(method, path, &headers, "{}");
            assert_refusal(&reply, 403, "vault_mismatch", 1);
        }
    }
    assert_eq!(net.call("shards_task_list", json!({})).status, 200);
}

// Card case 8: the default read scope refuses mutating tools before dispatch.
#[test]
fn the_read_scope_refuses_mutations_before_dispatch() {
    let net = Net::start(LOOPBACK);
    for (tool, args) in [
        ("shards_task_new", json!({"title": "Nope"})),
        ("shards_note_new", json!({"title": "Nope"})),
        ("shards_memory_forget", json!({"target": "m-AAAA"})),
    ] {
        assert_refusal(&net.call(tool, args), 403, "scope_denied", 2);
    }
    assert!(md_files(&net.env.vault).is_empty(), "nothing was written");
    assert_eq!(net.call("shards_task_list", json!({})).status, 200);

    let reply = net.authed("GET", "/api/capabilities", &[], "");
    assert_eq!(reply.status, 200, "{}", reply.raw);
    let ids: Vec<&str> = reply.body["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(ids.contains(&"shards_task_list"), "{ids:?}");
    assert!(
        !ids.contains(&"shards_task_new"),
        "read scope hides writes: {ids:?}"
    );
    assert!(!ids.iter().any(|id| id.starts_with("host_")), "{ids:?}");
}

// Card case 8: the actor is the configured one; identity arguments must equal it. The network
// actor differs from `[core].agent` so the test sees which one a call acts as.
#[test]
fn caller_identity_must_equal_the_network_actor() {
    let env = env();
    let text = std::fs::read_to_string(&env.config).unwrap();
    let roster = "collections = [\"tester\", \"remote\", \"mallory\"]";
    std::fs::write(
        &env.config,
        text.replace("collections = [\"tester\"]", roster),
    )
    .unwrap();
    let table = "expose = \"tailnet\"\nbind = \"127.0.0.1\"\nport = 0\nactor = \"remote\"\n";
    configure(&env, &format!("{table}{WRITE}"));
    let net = Net::start_in(env, "actor", &["--service", "--no-idle"]);
    for (tool, args) in [
        (
            "shards_task_new",
            json!({"title": "Spoof", "owner": "mallory"}),
        ),
        (
            "shards_task_new",
            json!({"title": "Spoof", "owner": "tester"}),
        ),
        (
            "shards_scratch_set",
            json!({"name": "s", "body": "x", "agent": "mallory"}),
        ),
        ("shards_task_list", json!({"owner": "mallory"})),
    ] {
        assert_refusal(&net.call(tool, args), 403, "identity_mismatch", 2);
    }
    assert!(
        md_files(&net.env.vault).is_empty(),
        "refused before dispatch"
    );

    let reply = net.call(
        "shards_task_new",
        json!({"title": "Mine", "owner": "remote"}),
    );
    assert_eq!(reply.status, 200, "{}", reply.raw);
    let reply = net.call("shards_task_new", json!({"title": "Claimed"}));
    assert_eq!(reply.status, 200, "{}", reply.raw);
    let id = reply.body["value"]["id"].as_str().unwrap().to_owned();
    // A forged actor header is ignored: the configured actor claims the task.
    let reply = net.authed(
        "POST",
        "/api/call/shards_task_claim",
        &[(shards::core_client::ACTOR_HEADER, "mallory")],
        &json!({ "task_id": id }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.raw);
    let text = task_files(&net.env)
        .into_iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .find(|t| t.contains(&format!("id: {id}")))
        .unwrap();
    assert!(text.contains("claimed_by: remote"), "{text}");
    assert!(!text.contains("mallory"), "{text}");
    let reply = net.call(
        "shards_task_claim",
        json!({ "task_id": id, "claimer": "mallory" }),
    );
    assert_refusal(&reply, 403, "identity_mismatch", 2);
}

// Card case 8: local-only routes do not exist on the network listener.
#[test]
fn local_only_routes_answer_404_on_the_network() {
    let net = Net::start(&format!("{LOOPBACK}{WRITE}"));
    for (method, path) in [
        ("GET", "/api/events"),
        ("POST", "/api/shutdown"),
        ("GET", "/api/lease"),
        ("POST", "/api/watch"),
        ("POST", "/api/keep-alive"),
        ("GET", "/api/daemon/status"),
        ("GET", "/api/jobs/shards_search/abc"),
        ("POST", "/api/ui/session"),
        ("POST", "/api/ui/open-path"),
        ("GET", "/api/call/shards_task_list"),
        ("POST", "/api/health"),
        ("GET", "/api/nothing"),
        ("GET", "/"),
    ] {
        let reply = net.authed(method, path, &[("x-shards-client", "1")], "{}");
        assert_refusal(&reply, 404, "not_found", 3);
    }
    assert!(net.core_alive(), "a remote shutdown never stops the core");
    assert_eq!(net.authed("GET", "/api/health", &[], "").status, 200);
}

// Card case 8: health needs the token; the Host header must be allowlisted.
#[test]
fn health_needs_the_token_and_the_host_must_be_allowlisted() {
    let net = Net::start(LOOPBACK);
    let reply = net.send("GET", "/api/health", &[("x-shards-vault", &net.key)], "");
    assert_refusal(&reply, 401, "unauthorized", 2);
    let reply = net.send(
        "GET",
        "/api/health",
        &[("x-shards-token", &net.token), ("x-shards-vault", &net.key)],
        "",
    );
    assert_eq!(
        reply.status, 200,
        "x-shards-token is accepted: {}",
        reply.raw
    );
    assert_eq!(reply.body["status"], "ok", "{}", reply.raw);

    let bearer = format!("Bearer {}", net.token);
    let headers = [
        ("authorization", bearer.as_str()),
        ("x-shards-vault", net.key.as_str()),
    ];
    let port = net.port;
    for (host, status) in [
        (format!("localhost:{port}"), 200),
        (format!("LOCALHOST:{port}"), 200),
        (format!("[::1]:{port}"), 200),
        (format!("127.0.0.1:{port}"), 200),
        (format!("evil.example:{port}"), 403),
        (format!("127.0.0.1:{}", port.wrapping_add(1)), 403),
        ("127.0.0.1".to_string(), 403),
        (String::new(), 403),
    ] {
        let reply = request(port, &host, "GET", "/api/health", &headers, b"");
        assert_eq!(reply.status, status, "Host {host:?}: {}", reply.raw);
        if status == 403 {
            assert_refusal(&reply, 403, "forbidden", 2);
        }
    }
}

// Card case 8: one audit line per network request, with no token, body or arguments.
#[test]
fn every_network_request_leaves_one_audit_line_without_secrets_or_arguments() {
    let net = Net::start(LOOPBACK);
    let marker = "zebra-marker-7731";
    net.call("shards_search", json!({ "query": marker }));
    net.call("shards_task_list", json!({}));
    net.send(
        "GET",
        "/api/health",
        &[("authorization", "Bearer wrong")],
        "",
    );
    net.authed("GET", "/api/events", &[], "");

    let path = state_dir(&net.env).join("core-audit.log");
    assert_eq!(mode(&path), 0o600);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(marker), "no arguments: {text}");
    assert!(!text.contains(&net.token), "no token: {text}");
    let secret = net.token.rsplit('.').next().unwrap();
    assert!(!text.contains(secret), "no token: {text}");
    let lines = net.audit();
    assert_eq!(lines.len(), 4, "one line per request: {text}");
    for line in &lines {
        for key in ["source", "actor", "tool", "status"] {
            assert!(line.get(key).is_some(), "{key} in {line}");
        }
        assert!(
            line["source"]
                .as_str()
                .is_some_and(|s| s.starts_with("127.0.0.1:")),
            "{line}"
        );
    }
    let list = lines
        .iter()
        .find(|l| l["tool"] == "shards_task_list")
        .unwrap();
    assert_eq!(list["status"], 200, "{list}");
    assert_eq!(list["actor"], "tester", "{list}");
    assert!(lines.iter().any(|l| l["status"] == 401), "{text}");
    assert!(
        lines
            .iter()
            .any(|l| l["status"] == 404 && l["tool"] == "/api/events"),
        "{text}"
    );
}

impl Net {
    fn core_alive(&self) -> bool {
        let mut probe = std::process::Command::new("kill");
        probe.args(["-0", &self.core.pid().to_string()]);
        probe.status().is_ok_and(|s| s.success())
    }
}
