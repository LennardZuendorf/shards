//! An ordinary local client cannot acquire UI authority by naming a desktop operation.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;
use support::*;

#[test]
fn desktop_admission_requires_the_bootstrap_and_ends_on_close() {
    fn http(
        ep: &Endpoint,
        method: &str,
        path: &str,
        extra: &[(&str, &str)],
        body: &str,
    ) -> (u16, serde_json::Value) {
        let version = shards::core_client::PROTOCOL.to_string();
        let mut headers = vec![
            ("x-shards-protocol", version.as_str()),
            ("x-shards-version", env!("CARGO_PKG_VERSION")),
        ];
        headers.extend_from_slice(extra);
        support::http(ep, method, path, &headers, body)
    }
    let env = env();
    let mut child = service(&env, "desktop");
    let manifest = wait_manifest(&env, &mut child, DEADLINE);
    let ep = Endpoint::Unix(manifest["socket"].as_str().unwrap().into());
    let refused = http(
        &ep,
        "POST",
        "/api/ui/session",
        &[("x-shards-ui-bootstrap", "forged")],
        "{}",
    );
    assert_eq!(refused.0, 403, "{refused:?}");
    let forged = [("x-shards-ui-session", "forged")];
    assert_eq!(
        http(&ep, "POST", "/api/call/host_members", &forged, "{}").0,
        403
    );
    assert_eq!(
        http(
            &ep,
            "POST",
            "/api/call/host_hub_token_create",
            &forged,
            "{}"
        )
        .0,
        403
    );
    assert_eq!(http(&ep, "GET", "/api/events", &forged, "").0, 403);
    let path = state_dir(&env).join("core.ui-bootstrap");
    assert_eq!(mode(&path), 0o600);
    let secret = std::fs::read_to_string(path).unwrap();
    let issued = http(
        &ep,
        "POST",
        "/api/ui/session",
        &[("x-shards-ui-bootstrap", &secret)],
        "{}",
    );
    assert_eq!(issued.0, 200, "{issued:?}");
    let session = issued.1["session"].as_str().unwrap();
    let ui = [("x-shards-ui-session", session)];
    assert_ne!(secret, session);
    assert_eq!(
        http(&ep, "POST", "/api/call/host_members", &ui, "{}").0,
        200
    );
    assert_eq!(
        http(&ep, "POST", "/api/call/host_hub_status", &ui, "{}").1["value"]["linked"],
        false
    );
    assert_eq!(http(&ep, "DELETE", "/api/ui/session", &ui, "").0, 200);
    assert_eq!(
        http(&ep, "POST", "/api/call/host_members", &ui, "{}").0,
        403
    );
    assert_eq!(
        http(&ep, "POST", "/api/call/shards_health", &ui, "{}").0,
        403,
        "an expired UI call must not fall through to ordinary authority"
    );
    assert_eq!(http(&ep, "GET", "/api/capabilities", &ui, "").0, 403);
}

#[test]
fn native_agent_control_requires_a_distinct_secret_and_a_live_unix_event_stream() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    let fixture = env();
    let mut child = run(&fixture, "native-admission", &["--service", "--port", "0"]);
    let manifest = wait_manifest(&fixture, &mut child, DEADLINE);
    let unix = endpoint(&manifest);
    let tcp = Endpoint::Tcp(listener_port(&manifest));
    let (status, health) = health(&unix);
    assert_eq!(status, 200);
    let dir = state_dir(&fixture);
    let bootstrap = std::fs::read_to_string(dir.join("core.ui-bootstrap")).unwrap();
    let path = dir.join("core.native-bootstrap");
    assert_eq!(mode(&path), 0o600);
    let native = std::fs::read_to_string(&path).unwrap();
    assert_ne!(native, bootstrap);
    let tcp_token = std::fs::read_to_string(dir.join("core.http-token")).unwrap();
    let protocol = shards::core_client::PROTOCOL.to_string();
    let mut headers = vec![
        ("x-shards-protocol", protocol.as_str()),
        ("x-shards-version", env!("CARGO_PKG_VERSION")),
        ("x-shards-binding", health["binding_id"].as_str().unwrap()),
        ("x-shards-instance", health["instance_id"].as_str().unwrap()),
        ("x-shards-vault", health["vault"].as_str().unwrap()),
    ];
    headers.push(("x-shards-ui-bootstrap", &bootstrap));
    let (status, admission) = http(&unix, "POST", "/api/ui/session", &headers, "{}");
    assert_eq!(status, 200, "{admission}");
    headers.pop();
    headers.push((
        "x-shards-ui-session",
        admission["session"].as_str().unwrap(),
    ));
    let body = serde_json::json!({"op":"inspect", "vault":fixture.vault, "role":null}).to_string();
    let control = |ep: &Endpoint, headers: &[(&str, &str)]| {
        http(ep, "POST", "/api/native/agent", headers, &body)
    };
    let supported = |ep: &Endpoint, headers: &[(&str, &str)]| {
        let (status, result) = http(ep, "GET", "/api/capabilities", headers, "");
        assert_eq!(status, 200, "{result}");
        result["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "native.agent.v1")
    };
    let mut authorized = headers.clone();
    authorized.push(("x-shards-native", &native));
    assert_eq!(control(&unix, &authorized).0, 403, "no event stream yet");
    assert!(!supported(&unix, &authorized));

    let Endpoint::Unix(socket) = &unix else {
        panic!("expected a Unix socket")
    };
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(DEADLINE)).unwrap();
    write!(stream, "GET /api/events HTTP/1.1\r\nHost: localhost\r\n").unwrap();
    for (name, value) in &headers {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    write!(stream, "\r\n").unwrap();
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    assert!(status_line.starts_with("HTTP/1.1 200 "), "{status_line}");

    assert!(supported(&unix, &authorized));
    assert_eq!(control(&unix, &authorized).1["state"], "unlinked");
    for (name, status) in [
        ("x-shards-binding", 409),
        ("x-shards-instance", 409),
        ("x-shards-vault", 403),
    ] {
        let mut wrong_authority = authorized.clone();
        wrong_authority
            .iter_mut()
            .find(|(key, _)| *key == name)
            .unwrap()
            .1 = "wrong";
        assert_eq!(control(&unix, &wrong_authority).0, status, "{name}");
    }
    assert_eq!(control(&unix, &headers).0, 403, "missing native secret");
    assert!(!supported(&unix, &headers));
    headers.push(("x-shards-native", &bootstrap));
    assert_eq!(
        control(&unix, &headers).0,
        403,
        "the UI secret grants no native control"
    );
    assert!(!supported(&unix, &headers));

    authorized.extend([
        ("x-shards-client", "1"),
        ("x-shards-token", tcp_token.as_str()),
    ]);
    assert_eq!(control(&tcp, &authorized).0, 404);
    assert!(!supported(&tcp, &authorized));

    drop(reader);
    let deadline = Instant::now() + DEADLINE;
    while supported(&unix, &authorized) {
        assert!(
            Instant::now() < deadline,
            "native capability outlived its event stream"
        );
        std::thread::sleep(POLL);
    }
    assert_eq!(control(&unix, &authorized).0, 403);
    assert_eq!(http(&unix, "POST", "/api/shutdown", &[], "{}").0, 200);
    assert!(child.wait().success());
    assert!(
        !path.exists(),
        "the daemon's native secret survived shutdown"
    );
}

#[test]
fn the_native_bridge_switches_calls_and_subscriptions_together() {
    use serde_json::json;
    use shards_host::desktop_bridge::{BridgeEvent, DesktopBridge};
    use std::time::{Duration, Instant};
    let first = env();
    let mut second = env();
    second.config = first.config.clone();
    // Start both daemons through their real entry point; the desktop must join the correct one.
    let mut a = service(&first, "a");
    let mut b = service(&second, "b");
    wait_manifest(&first, &mut a, DEADLINE);
    wait_manifest(&second, &mut b, DEADLINE);
    let (tx, rx) = std::sync::mpsc::channel();
    let bridge = DesktopBridge::new(Some(&first.config), move |event| {
        let _ = tx.send(event);
    });
    assert_eq!(bridge.select(Some(&first.vault)).unwrap(), first.vault);
    assert_eq!(
        bridge.call("host_status", &json!({})).unwrap()["value"]["vault"],
        first.vault.to_str().unwrap()
    );
    assert!(bridge.select(Some(&first.root.join("missing"))).is_err());
    assert_eq!(bridge.connection_state(), "live");
    assert_eq!(bridge.select(Some(&second.vault)).unwrap(), second.vault);
    let res = bridge.call("host_status", &json!({})).unwrap();
    assert_eq!(res["value"]["vault"], second.vault.to_str().unwrap());
    while rx.try_recv().is_ok() {}
    let notes = second.vault.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("external.md"), "# Outside the desktop").unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let BridgeEvent::Changed(change) = rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            // A previously absent root can report a space invalidation before notify sees its
            // first child. The UI refreshes by space, and the refreshed listing must see the edit.
            if change.spaces.is_empty() || change.spaces.iter().any(|space| space == "notes") {
                let notes = bridge.call("host_notes_browse", &json!({})).unwrap();
                assert!(
                    notes["value"].as_array().unwrap().iter().any(|note| {
                        note["abs_path"]
                            .as_str()
                            .is_some_and(|p| p.ends_with("external.md"))
                    }),
                    "{notes}"
                );
                break;
            }
        }
    }
    drop(bridge);
    assert_eq!(
        health(&endpoint(&read_manifest(&second).unwrap())).0,
        200,
        "closing the UI must leave the daemon available"
    );
}

#[test]
fn the_open_desktop_recovers_after_a_failed_reconnect() {
    use serde_json::json;
    use shards_host::desktop_bridge::{BridgeEvent, DesktopBridge};
    use std::time::{Duration, Instant};

    let fixture = env();
    let mut previous = service(&fixture, "previous");
    wait_manifest(&fixture, &mut previous, DEADLINE);
    let (tx, rx) = std::sync::mpsc::channel();
    let desktop = DesktopBridge::new(Some(&fixture.config), move |event| {
        let _ = tx.send(event);
    });
    desktop.select(Some(&fixture.vault)).unwrap();

    let config = std::fs::read(&fixture.config).unwrap();
    // Force the first reconnect to fail before any demand-start can occur.
    std::fs::write(&fixture.config, "[incomplete").unwrap();
    previous.child.kill().unwrap();
    previous.wait();
    let end = Instant::now() + Duration::from_secs(8);
    let mut offline_events = 0;
    while offline_events < 2 {
        if let BridgeEvent::State("offline") = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            offline_events += 1;
        }
    }

    std::fs::write(&fixture.config, config).unwrap();
    let mut candidate = service(&fixture, "replacement");
    wait_manifest(&fixture, &mut candidate, DEADLINE);
    loop {
        if let BridgeEvent::State("live") = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            break;
        }
    }
    assert_eq!(
        desktop.call("host_status", &json!({})).unwrap()["value"]["vault"],
        fixture.vault.to_str().unwrap()
    );
    assert_ne!(candidate.pid(), previous.pid());
}

#[test]
fn a_mutation_admitted_before_switching_cannot_deliver_its_reply_to_the_new_vault() {
    use serde_json::json;
    use shards_host::{desktop_bridge::DesktopBridge, CallError};
    use std::time::{Duration, Instant};

    let original = env();
    let mut selected = env();
    selected.config = original.config.clone();
    let mut old_daemon = service(&original, "original");
    let mut new_daemon = service(&selected, "selected");
    wait_manifest(&original, &mut old_daemon, DEADLINE);
    wait_manifest(&selected, &mut new_daemon, DEADLINE);

    let desktop = DesktopBridge::new(Some(&original.config), |_| {});
    desktop.select(Some(&original.vault)).unwrap();
    let made = desktop
        .call("shards_note_new", &json!({"title":"late response"}))
        .unwrap();
    let id = made["value"]["id"].as_str().unwrap();
    let lock = original
        .vault
        .join("notes/.locks")
        .join(format!("{id}.lock"));
    std::fs::write(&lock, format!("{}\n", std::process::id())).unwrap();
    let pending = {
        let desktop = desktop.clone();
        let id = id.to_owned();
        std::thread::spawn(move || {
            desktop.call(
                "shards_note_append",
                &json!({"target":id,"text":"original-vault-only"}),
            )
        })
    };

    // Wait until the original daemon owns the request, then change the selection before its
    // mutation lock is released. This makes the late response deterministic.
    let deadline = Instant::now() + DEADLINE;
    while read_manifest(&original).unwrap()["in_flight"]
        .as_u64()
        .unwrap()
        == 0
    {
        assert!(Instant::now() < deadline, "append was never admitted");
        std::thread::sleep(Duration::from_millis(5));
    }
    desktop.select(Some(&selected.vault)).unwrap();
    std::fs::remove_file(lock).unwrap();
    let error = pending.join().unwrap().unwrap_err();
    assert!(
        matches!(error, CallError::Unknown { ref message } if message.contains("vault selection changed")),
        "{error:?}"
    );

    let status = desktop.call("host_status", &json!({})).unwrap();
    assert_eq!(status["value"]["vault"], selected.vault.to_str().unwrap());
    assert!(desktop.call("shards_note_get", &json!({"id":id})).is_err());
    desktop.select(Some(&original.vault)).unwrap();
    let note = desktop.call("shards_note_get", &json!({"id":id})).unwrap();
    assert_eq!(
        note["value"]["body"]
            .as_str()
            .unwrap()
            .matches("original-vault-only")
            .count(),
        1
    );
}
