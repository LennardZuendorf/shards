//! Native ACP uses the selected desktop lease over the actual daemon socket.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use serde_json::{json, Value};
use shards::core_client::ui::{NATIVE_AGENT_CAPABILITY, NATIVE_BOOTSTRAP_FILE};
use shards::core_client::CoreClient;
use shards_host::desktop_bridge::DesktopBridge;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Instant;
use support::*;

#[test]
fn desktop_discovers_native_agent_support_only_with_its_live_lease() {
    let fixture = env();
    let mut daemon = service(&fixture, "native");
    wait_manifest(&fixture, &mut daemon, DEADLINE);
    let bare = CoreClient::new(&fixture.vault).unwrap();
    bare.health_for_binding(&fixture.config, &fixture.vault)
        .unwrap();
    let ordinary_ui = bare
        .admit_ui(&state_dir(&fixture).join("core.ui-bootstrap"))
        .unwrap();
    let path = state_dir(&fixture).join(NATIVE_BOOTSTRAP_FILE);
    assert_eq!(mode(&path), 0o600);
    assert!(ordinary_ui.native_agent(&path).is_err());
    let (_reader, _events) = ordinary_ui.ui_events().unwrap();
    let native = ordinary_ui.native_agent(&path).unwrap();
    let request = json!({"op":"inspect","vault":fixture.vault,"role":null});
    assert_eq!(native.request(&request).unwrap()["state"], "unlinked");
    ordinary_ui.release_ui().unwrap();
    assert!(native.request(&request).is_err());
    assert!(!bare
        .capabilities()
        .unwrap()
        .contains(NATIVE_AGENT_CAPABILITY));
    let ordinary_ui = bare
        .admit_ui(&state_dir(&fixture).join("core.ui-bootstrap"))
        .unwrap();
    assert!(!ordinary_ui
        .capabilities()
        .unwrap()
        .contains(NATIVE_AGENT_CAPABILITY));

    let bridge = DesktopBridge::new(Some(&fixture.config), |_| {});
    bridge.select(Some(&fixture.vault)).unwrap();
    let capabilities = bridge.call("/api/capabilities", &json!({})).unwrap();
    assert!(
        capabilities["value"]
            .as_array()
            .unwrap()
            .contains(&json!(NATIVE_AGENT_CAPABILITY)),
        "{capabilities}"
    );
}

#[test]
fn desktop_keeps_two_turns_in_one_process_and_reaps_on_close() {
    let fixture = env();
    let role = fixture.vault.join("agents/researcher");
    fs::create_dir_all(&role).unwrap();
    fs::write(
        role.join("AGENTS.md"),
        "Use this role's reviewed instructions.",
    )
    .unwrap();
    let adapter = scripted_adapter(&fixture);
    let mut daemon = service(&fixture, "conversation");
    wait_manifest(&fixture, &mut daemon, DEADLINE);
    let bridge = DesktopBridge::new(Some(&fixture.config), |_| {});
    bridge.select(Some(&fixture.vault)).unwrap();
    let vault = fixture.vault.to_str().unwrap();

    let pending = bridge
        .prepare_agent_link(vault, Some("researcher"), &adapter)
        .unwrap();
    let linked = bridge.confirm_agent_link(pending).unwrap();
    let link_id = linked["linkId"].as_str().expect("link generation");
    assert_eq!(linked["state"], "linked", "{linked}");
    assert_eq!(linked["adapter"], json!(adapter));
    assert!(
        !role.join("adapter-pid").exists(),
        "link must not launch code"
    );
    let call = |op, link: &str| json!({"op":op,"vault":vault,"role":"researcher","linkId":link});
    let ask = |id, turn, prompt| {
        json!({"op":"ask","vault":vault,"role":"researcher","linkId":link_id,
            "requestId":id,"turn":turn,"prompt":prompt})
    };
    let wrong = bridge.agent(&call("poll", "stale")).unwrap();
    assert!(wrong["error"].is_string(), "{wrong}");
    let first = ask("first", 0, "Question one");
    let opening = bridge.agent(&first).unwrap();
    assert_eq!(opening["turn"], 1, "{opening}");
    let poll = call("poll", link_id);
    let partial = wait_for_agent(&bridge, &poll, |row| row["text"] == "First answer");
    assert_eq!(partial["state"], "running");
    assert_eq!(partial["requestId"], "first");
    fs::write(role.join("finish-first"), "").unwrap();
    wait_for_agent(&bridge, &poll, |row| row["state"] == "ready");
    assert!(bridge.agent(&ask("stale", 0, "Too old")).unwrap()["error"].is_string());
    let second = bridge.agent(&ask("second", 1, "Question two")).unwrap();
    assert_eq!(second["turn"], 2, "{second}");
    let final_result = wait_for_agent(&bridge, &poll, |row| row["state"] == "ready");
    assert_eq!(final_result["text"], "Second answer");
    assert_eq!(final_result["turn"], 2);
    assert_eq!(final_result["requestId"], "second");
    assert!(bridge.agent(&first).unwrap()["error"].is_string());

    let pid = fs::read_to_string(role.join("adapter-pid")).unwrap();
    let pid = rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
    assert!(rustix::process::test_kill_process(pid).is_ok());
    assert!(bridge.begin_close());
    bridge.finish_close().unwrap();
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH)
    );
    assert_eq!(health(&endpoint(&read_manifest(&fixture).unwrap())).0, 200);
}

#[test]
fn desktop_rejects_pending_links_after_rebinding_or_executable_change() {
    let fixture = env();
    let adapter = scripted_adapter(&fixture);
    let mut daemon = service(&fixture, "stale-link");
    wait_manifest(&fixture, &mut daemon, DEADLINE);
    let bridge = DesktopBridge::new(Some(&fixture.config), |_| {});
    bridge.select(Some(&fixture.vault)).unwrap();
    let vault = fixture.vault.to_str().unwrap();
    let pending = bridge.prepare_agent_link(vault, None, &adapter).unwrap();
    let picker = bridge.begin_agent_link(vault, None).unwrap();
    let status = || bridge.call("host_status", &json!({})).unwrap()["value"].clone();
    let initial = status();
    bridge.select(Some(&fixture.vault)).unwrap();
    let rebound = status();
    assert!(initial["desktop_workspace"].is_string());
    assert_eq!(initial["desktop_workspace"], rebound["desktop_workspace"]);
    assert_ne!(initial["desktop_session"], rebound["desktop_session"]);
    assert!(bridge.confirm_agent_link(pending).is_err());
    assert!(bridge.prepare_picked_agent_link(picker, &adapter).is_err());
    let pending = bridge.prepare_agent_link(vault, None, &adapter).unwrap();
    fs::write(&adapter, "#!/bin/sh\nexit 0\n").unwrap();
    assert!(bridge.confirm_agent_link(pending).unwrap()["error"].is_string());
    let missing = bridge
        .prepare_agent_link(vault, Some("missing"), &adapter)
        .unwrap();
    assert!(bridge.confirm_agent_link(missing).unwrap()["error"].is_string());
    let bad_link = json!({"op":"link","vault":vault,"role":null,"executable":adapter});
    assert!(bridge.agent(&bad_link).is_err());
    let pending = bridge.prepare_agent_link(vault, None, &adapter).unwrap();
    let linked = bridge.confirm_agent_link(pending).unwrap();
    let generation = linked["linkId"].as_str().unwrap();
    assert!(
        !bridge.begin_close(),
        "linking alone does not start a conversation"
    );
    bridge.cancel_close();
    let stop = json!({"op":"stop","vault":vault,"role":null,"linkId":generation});
    assert_eq!(bridge.agent(&stop).unwrap()["state"], "unlinked");
    let pending = bridge.prepare_agent_link(vault, None, &adapter).unwrap();
    let relinked = bridge.confirm_agent_link(pending).unwrap();
    assert_ne!(linked["linkId"], relinked["linkId"]);
    assert!(bridge.agent(&stop).unwrap()["error"].is_string());
}

#[test]
fn replacing_the_vault_revokes_running_assistant_without_another_prompt() {
    let fixture = env();
    let adapter = scripted_adapter(&fixture);
    let mut daemon = service(&fixture, "replace-vault");
    wait_manifest(&fixture, &mut daemon, DEADLINE);
    let bridge = DesktopBridge::new(Some(&fixture.config), |_| {});
    bridge.select(Some(&fixture.vault)).unwrap();
    let vault = fixture.vault.to_str().unwrap();
    let pending = bridge.prepare_agent_link(vault, None, &adapter).unwrap();
    let linked = bridge.confirm_agent_link(pending).unwrap();
    let generation = linked["linkId"].as_str().unwrap();
    let ask = json!({"op":"ask","vault":vault,"role":null,"linkId":generation,
        "requestId":"initial","turn":0,"prompt":"reviewed instructions Question one"});
    assert_eq!(bridge.agent(&ask).unwrap()["turn"], 1);
    let poll = json!({"op":"poll","vault":vault,"role":null,"linkId":generation});
    wait_for_agent(&bridge, &poll, |row| row["text"] == "First answer");
    fs::rename(&fixture.vault, fixture.root.join("former-vault")).unwrap();
    fs::create_dir(&fixture.vault).unwrap();
    wait_for_agent(&bridge, &poll, |row| {
        row["reason"] == "binding_changed" && row["state"] == "stopped"
    });
}

#[test]
fn close_rechecks_background_work_after_the_sheet_has_closed() {
    let fixture = env();
    let adapter = scripted_adapter(&fixture);
    fs::write(&adapter, "#!/bin/sh\nexit 1\n").unwrap();
    let mut daemon = service(&fixture, "close-check");
    wait_manifest(&fixture, &mut daemon, DEADLINE);
    let bridge = DesktopBridge::new(Some(&fixture.config), |_| {});
    bridge.select(Some(&fixture.vault)).unwrap();
    let vault = fixture.vault.to_str().unwrap();
    let pending = bridge.prepare_agent_link(vault, None, &adapter).unwrap();
    let linked = bridge.confirm_agent_link(pending).unwrap();
    let ask = json!({"op":"ask","vault":vault,"role":null,"linkId":linked["linkId"],
        "requestId":"initial","turn":0,"prompt":"hello"});
    assert_eq!(bridge.agent(&ask).unwrap()["turn"], 1);
    let deadline = Instant::now() + DEADLINE;
    while bridge.begin_close() {
        bridge.cancel_close();
        assert!(
            Instant::now() < deadline,
            "a failed worker should not prompt on close"
        );
        std::thread::sleep(POLL);
    }
    bridge.finish_close().unwrap();
}

fn wait_for_agent(
    bridge: &DesktopBridge,
    request: &Value,
    accepts: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let snapshot = bridge.agent(request).unwrap();
        if accepts(&snapshot) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "last ACP snapshot: {snapshot}");
        std::thread::sleep(POLL);
    }
}

fn scripted_adapter(fixture: &Env) -> PathBuf {
    let adapter = fixture.root.join("peer");
    fs::write(
        &adapter,
        r#"#!/bin/sh
set -eu
echo "$$" > adapter-pid
IFS= read -r request
case "$request" in *'"id":1'*'"method":"initialize"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}'
IFS= read -r request
case "$request" in *'"id":2'*'"method":"session/new"'*'"mcpServers":[]'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"same-session"}}'
IFS= read -r request
case "$request" in *'"id":3'*'"method":"session/prompt"'*'"sessionId":"same-session"'*'reviewed instructions'*'Question one'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"same-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"First answer"}}}}'
while test ! -f finish-first; do /bin/sleep 0.02; done
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
IFS= read -r request
case "$request" in *'"id":4'*'"sessionId":"same-session"'*'"text":"Question two"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"same-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Second answer"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}'
exec /bin/sleep 30
"#,
    )
    .unwrap();
    fs::set_permissions(&adapter, fs::Permissions::from_mode(0o700)).unwrap();
    adapter
}
