#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread;

const HANDSHAKE: &str = r#"
IFS= read -r request
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
IFS= read -r request
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ours"}}'
"#;

const FINISH: &str = r#"
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
"#;

struct Peer {
    dir: tempfile::TempDir,
    executable: PathBuf,
    cwd: PathBuf,
}

impl Peer {
    fn new(script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("adapter");
        let cwd = dir.path().join("workspace");
        fs::create_dir(&cwd).unwrap();
        fs::write(&executable, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            dir,
            executable,
            cwd,
        }
    }

    fn binding(&self, identity: &str) -> PreparedBinding {
        PreparedBinding::prepare(
            identity.to_string(),
            &self.executable,
            &self.cwd,
            vec![],
            vec![("SHARDS_TEST_VALUE".into(), "explicit".into())],
        )
        .unwrap()
    }
}

fn run(binding: &PreparedBinding) -> Result<Turn, SessionError> {
    Supervisor::default().run(
        binding,
        "Question",
        Duration::from_secs(3),
        &Cancellation::default(),
    )
}

#[test]
fn returns_only_visible_text_from_the_pinned_workspace() {
    let peer = Peer::new(&format!(
        r#"
test -z "${{HOME+x}}"
test "$SHARDS_TEST_VALUE" = explicit
test -f workspace-marker
{HANDSHAKE}
IFS= read -r request
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"elsewhere","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"other session"}}}}}}}}'
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"ours","update":{{"sessionUpdate":"agent_thought_chunk","content":{{"type":"text","text":"private"}}}}}}}}'
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"ours","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"visible"}}}}}}}}'
printf 'private stderr\n' >&2
{FINISH}
"#
    ));
    fs::write(peer.cwd.join("workspace-marker"), "").unwrap();
    let turn = run(&peer.binding("researcher")).unwrap();
    assert_eq!(turn.text, "visible");
    assert_eq!(turn.stop_reason, StopReason::EndTurn);
}

#[test]
fn rejects_a_replaced_or_modified_executable() {
    let peer = Peer::new("exit 0");
    let binding = peer.binding("reviewer");
    fs::rename(&peer.executable, peer.dir.path().join("previous")).unwrap();
    fs::write(&peer.executable, "#!/bin/sh\n: > launched\n").unwrap();
    fs::set_permissions(&peer.executable, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(run(&binding), Err(SessionError::BindingChanged)));
    let binding = peer.binding("reviewer");
    fs::write(&peer.executable, "#!/bin/sh\n: > launched\nexit 0\n").unwrap();
    assert!(matches!(run(&binding), Err(SessionError::BindingChanged)));
    assert!(!peer.cwd.join("launched").exists());
}

#[test]
fn rejects_a_replaced_working_directory() {
    let peer = Peer::new(": > launched");
    let binding = peer.binding("reviewer");
    fs::rename(&peer.cwd, peer.dir.path().join("previous")).unwrap();
    fs::create_dir(&peer.cwd).unwrap();
    assert!(matches!(run(&binding), Err(SessionError::BindingChanged)));
    assert!(!peer.cwd.join("launched").exists());
}

#[test]
fn deadline_applies_while_the_adapter_keeps_stdin_open_without_reading() {
    let peer = Peer::new(&format!(
        "{HANDSHAKE}\n: > prompt-ready\nexec /bin/sleep 30"
    ));
    let start = Instant::now();
    let result = Supervisor::default().run(
        &peer.binding("reviewer"),
        &"x".repeat(900 * 1024),
        Duration::from_millis(750),
        &Cancellation::default(),
    );
    assert!(
        matches!(result, Err(SessionError::DeadlineExceeded)),
        "{result:?}"
    );
    assert!(peer.cwd.join("prompt-ready").exists());
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn deadline_applies_when_a_descendant_holds_stdout_after_leader_exits() {
    let peer = Peer::new(
        "IFS= read -r request\n(/bin/sleep 1; : > child-survived) &\nprintf '{'\n: > waiting\nexit 0",
    );
    let result = Supervisor::default().run(
        &peer.binding("reviewer"),
        "Question",
        Duration::from_millis(300),
        &Cancellation::default(),
    );
    assert!(
        matches!(result, Err(SessionError::DeadlineExceeded)),
        "{result:?}"
    );
    assert!(peer.cwd.join("waiting").exists());
    thread::sleep(Duration::from_millis(1100));
    assert!(!peer.cwd.join("child-survived").exists());
}

#[test]
fn caps_accumulated_text_across_individually_valid_frames() {
    let peer = Peer::new(&format!(
        r#"
{HANDSHAKE}
IFS= read -r request
/usr/bin/awk 'BEGIN {{
    for (n = 0; n < 3; n++) {{
        printf "{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"ours\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\""
        for (i = 0; i < 40000; i++) printf "abcdefghij"
        printf "\"}}}}}}}}\n"
    }}
}}'
exec /bin/sleep 30
"#
    ));
    assert!(matches!(
        run(&peer.binding("reviewer")),
        Err(SessionError::OutputLimit)
    ));
}

#[test]
fn enforces_slots_per_identity_and_releases_them_after_cancellation() {
    let first = Peer::new(": > running\nexec /bin/sleep 30");
    let second = Peer::new(": > running\nexec /bin/sleep 30");
    let quick = Peer::new(&format!("{HANDSHAKE}\nIFS= read -r request\n{FINISH}"));
    let supervisor = Supervisor::default();
    let first_cancel = Cancellation::default();
    let second_cancel = Cancellation::default();

    thread::scope(|scope| {
        let first_join = scope.spawn(|| {
            supervisor.run(
                &first.binding("first"),
                "Question",
                Duration::from_secs(5),
                &first_cancel,
            )
        });
        wait_for_marker(&first.cwd.join("running"));
        let same_identity = supervisor.run(
            &quick.binding("first"),
            "Question",
            Duration::from_secs(1),
            &Cancellation::default(),
        );
        assert!(matches!(same_identity, Err(SessionError::IdentityBusy)));

        let second_join = scope.spawn(|| {
            supervisor.run(
                &second.binding("second"),
                "Question",
                Duration::from_secs(5),
                &second_cancel,
            )
        });
        wait_for_marker(&second.cwd.join("running"));
        let full = supervisor.run(
            &quick.binding("third"),
            "Question",
            Duration::from_secs(1),
            &Cancellation::default(),
        );
        assert!(matches!(full, Err(SessionError::AtCapacity)));

        first_cancel.cancel();
        assert!(matches!(
            first_join.join().unwrap(),
            Err(SessionError::Cancelled)
        ));
        assert!(supervisor
            .run(
                &quick.binding("first"),
                "Question",
                Duration::from_secs(1),
                &Cancellation::default(),
            )
            .is_ok());
        second_cancel.cancel();
        assert!(matches!(
            second_join.join().unwrap(),
            Err(SessionError::Cancelled)
        ));
    });
}

fn wait_for_marker(marker: &Path) {
    let cutoff = Instant::now() + Duration::from_secs(2);
    while !marker.exists() {
        assert!(Instant::now() < cutoff, "adapter did not reach its marker");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn conversation_streams_two_prompts_to_one_live_session() {
    let update = |kind, text| {
        serde_json::json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"ours", "update":{"sessionUpdate":kind,"content":{"type":"text","text":text}}
        }})
    };
    let peer = Peer::new(&format!(
        r#"
{HANDSHAKE}
IFS= read -r request
case "$request" in *'"id":3'*'"method":"session/prompt"'*'"sessionId":"ours"'*'"text":"first"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{private}' '{first}'
while test ! -f finish-first; do /bin/sleep 0.01; done
{FINISH}
IFS= read -r request
case "$request" in *'"id":4'*'"method":"session/prompt"'*'"sessionId":"ours"'*'"text":"second"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{second}' '{{"jsonrpc":"2.0","id":4,"result":{{"stopReason":"max_tokens"}}}}'
exec /bin/sleep 30
"#,
        private = update("agent_thought_chunk", "private"),
        first = update("agent_message_chunk", "first partial"),
        second = update("agent_message_chunk", "second reply"),
    ));
    let supervisor = Arc::new(Supervisor::default());
    let conversation = Conversation::start(
        Arc::clone(&supervisor),
        Arc::new(peer.binding("assistant")),
        "first".into(),
        (),
    )
    .unwrap();
    assert_eq!(
        wait_for_snapshot(&conversation, |row| row["text"] == "first partial"),
        serde_json::json!({"state":"running","turn":1,"text":"first partial","reason":null,"error":null})
    );
    assert!(conversation.ask("during first".into()).is_err());
    fs::write(peer.cwd.join("finish-first"), "").unwrap();
    assert_eq!(
        wait_for_snapshot(&conversation, |row| row["state"] == "ready")["reason"],
        "end_turn"
    );
    conversation.ask("second".into()).unwrap();
    assert_eq!(
        wait_for_snapshot(&conversation, |row| row["state"] == "ready"),
        serde_json::json!({"state":"ready","turn":2,"text":"second reply","reason":"max_tokens","error":null})
    );
    conversation.stop();
    wait_for_snapshot(&conversation, |row| row["state"] == "stopped");
    assert!(conversation.ask("third".into()).is_err());
}

fn wait_for_snapshot(
    conversation: &Conversation,
    accepted: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let cutoff = Instant::now() + Duration::from_secs(3);
    loop {
        let row = conversation.snapshot();
        if accepted(&row) {
            return row;
        }
        assert!(Instant::now() < cutoff, "unexpected ACP snapshot {row}");
        thread::sleep(PIPE_RETRY);
    }
}

#[test]
fn idle_conversations_hold_slots_until_expiry_and_lease_release() {
    let peer = Peer::new(&format!(
        "{HANDSHAKE}\nIFS= read -r request\n{FINISH}\nexec /bin/sleep 30"
    ));
    let supervisor = Arc::new(Supervisor::default());
    let start = |identity: &str, lease| {
        Conversation::start(
            Arc::clone(&supervisor),
            Arc::new(peer.binding(identity)),
            "prompt".into(),
            lease,
        )
    };
    let lease = Arc::new(());
    let first = Conversation::start_with_limits(
        Arc::clone(&supervisor),
        Arc::new(peer.binding("first")),
        "prompt".into(),
        Arc::clone(&lease),
        conversation::Limits {
            turn: Duration::from_secs(3),
            idle: Duration::from_millis(650),
        },
    )
    .unwrap();
    assert!(start("first", ()).is_err());
    let second = start("second", ()).unwrap();
    wait_for_snapshot(&first, |row| row["state"] == "ready");
    assert_eq!(Arc::strong_count(&lease), 2);
    assert!(start("third", ()).is_err());
    assert_eq!(
        wait_for_snapshot(&first, |row| row["state"] == "stopped")["reason"],
        "expired"
    );
    assert_eq!(Arc::strong_count(&lease), 1);
    assert!(start("third", ()).is_ok());
    assert!(first.ask("no replay".into()).is_err());
    second.stop();
    wait_for_snapshot(&second, |row| row["state"] == "stopped");
}

#[test]
fn changed_binding_cannot_dispatch_a_followup() {
    let peer = Peer::new(&format!(
        "{HANDSHAKE}\nIFS= read -r request\n{FINISH}\nIFS= read -r request\n: > second-received"
    ));
    let binding = Arc::new(peer.binding("assistant"));
    let conversation = Conversation::start(
        Arc::new(Supervisor::default()),
        Arc::clone(&binding),
        "first".into(),
        (),
    )
    .unwrap();
    wait_for_snapshot(&conversation, |row| row["state"] == "ready");
    fs::rename(&peer.cwd, peer.dir.path().join("previous")).unwrap();
    fs::create_dir(&peer.cwd).unwrap();
    assert!(matches!(
        binding.validate(),
        Err(SessionError::BindingChanged)
    ));
    let _ = conversation.ask("second".into());
    let outcome = wait_for_snapshot(&conversation, |row| row["state"] == "failed");
    assert!(outcome["error"].as_str().unwrap().contains("changed"));
    assert!(!peer.dir.path().join("previous/second-received").exists());
}

#[test]
fn dropping_conversation_cleans_up_its_adapter_and_child() {
    let peer =
        Peer::new("(: > child-started; /bin/sleep 0.6; : > child-survived) &\nexec /bin/sleep 30");
    let lease = Arc::new(());
    let conversation = Conversation::start(
        Arc::new(Supervisor::default()),
        Arc::new(peer.binding("assistant")),
        "prompt".into(),
        Arc::clone(&lease),
    )
    .unwrap();
    wait_for_marker(&peer.cwd.join("child-started"));
    drop(conversation);
    let cutoff = Instant::now() + Duration::from_secs(2);
    while Arc::strong_count(&lease) != 1 {
        assert!(Instant::now() < cutoff, "worker retained its lease");
        thread::sleep(PIPE_RETRY);
    }
    thread::sleep(Duration::from_millis(650));
    assert!(!peer.cwd.join("child-survived").exists());
}

#[test]
fn a_timed_out_prompt_is_never_replayed() {
    let peer = Peer::new(&format!(
        "printf '1\\n' >> starts\n{HANDSHAKE}\nIFS= read -r request\n: > prompt-received\nexec /bin/sleep 30"
    ));
    let conversation = Conversation::start_with_limits(
        Arc::new(Supervisor::default()),
        Arc::new(peer.binding("assistant")),
        "prompt".into(),
        (),
        conversation::Limits {
            turn: Duration::from_millis(500),
            idle: Duration::from_secs(3),
        },
    )
    .unwrap();
    wait_for_marker(&peer.cwd.join("prompt-received"));
    let outcome = wait_for_snapshot(&conversation, |row| row["state"] == "failed");
    assert!(outcome["error"].as_str().unwrap().contains("deadline"));
    assert!(conversation.ask("later".into()).is_err());
    assert_eq!(fs::read_to_string(peer.cwd.join("starts")).unwrap(), "1\n");
}

#[test]
fn adapter_disconnect_closes_admission_before_terminal_snapshot() {
    use std::sync::mpsc;

    struct DelayedRelease(mpsc::Sender<()>, mpsc::Receiver<()>);
    impl Drop for DelayedRelease {
        fn drop(&mut self) {
            let _ = self.0.send(());
            let _ = self.1.recv_timeout(Duration::from_secs(3));
        }
    }

    let peer = Peer::new(&format!(
        "{HANDSHAKE}\nIFS= read -r request\n{FINISH}\nwhile test ! -f disconnect; do /bin/sleep 0.01; done"
    ));
    let (release_started, releasing) = mpsc::channel();
    let (release, can_release) = mpsc::channel();
    let conversation = Conversation::start(
        Arc::new(Supervisor::default()),
        Arc::new(peer.binding("assistant")),
        "prompt".into(),
        DelayedRelease(release_started, can_release),
    )
    .unwrap();
    wait_for_snapshot(&conversation, |row| row["state"] == "ready");
    fs::write(peer.cwd.join("disconnect"), "").unwrap();
    releasing.recv_timeout(Duration::from_secs(3)).unwrap();
    let result = conversation.ask("late follow-up".into());
    release.send(()).unwrap();
    assert!(result.is_err());
    let outcome = wait_for_snapshot(&conversation, |row| row["state"] == "failed");
    assert_eq!(outcome["turn"], 1);
    assert_eq!(outcome["error"], "ACP adapter disconnected");
}

#[test]
fn native_binding_owns_only_the_confirmed_executable_snapshot() {
    let peer = Peer::new("exit 0");
    let private = peer.dir.path().join("private");
    fs::create_dir(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    let digest = hash_executable(&peer.executable).unwrap();
    assert!(peer
        .binding("assistant")
        .pin_launch(&private, "unconfirmed")
        .is_err());
    assert_eq!(fs::read_dir(&private).unwrap().count(), 0);
    let binding = peer
        .binding("assistant")
        .pin_launch(&private, &digest)
        .unwrap();
    let snapshot = fs::read_dir(&private)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(&peer.executable, "#!/bin/sh\nexit 1\n").unwrap();
    assert_eq!(hash_executable(&snapshot).unwrap(), digest);
    assert!(matches!(
        binding.validate(),
        Err(SessionError::BindingChanged)
    ));
    drop(binding);
    assert!(!snapshot.exists());
}
