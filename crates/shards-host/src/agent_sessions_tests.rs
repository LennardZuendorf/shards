#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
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
