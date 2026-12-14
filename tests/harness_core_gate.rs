//! An enrolled hook cannot verify anything without its vault's daemon. With no daemon
//! reachable, PreToolUse is denied as `core_unavailable`, naming the socket the harness
//! dialled, the daemon the manifest records and the fix; once a daemon runs again, hooks pass.
use serde_json::{json, Value};
use shards::core_client::CoreClient;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

#[path = "common/daemon.rs"]
mod daemon;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    project: PathBuf,
    vault: PathBuf,
    config: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self
            .command(daemon::shards_bin())
            .args(["daemon", "stop"])
            .output();
    }
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = shards::storage::realpath(temp.path());
        let project = root.join("project");
        let vault = root.join("vault");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&vault).unwrap();
        let config = root.join("config.toml");
        fs::write(
            &config,
            format!("[core]\nvault_path = {}\nagent = 'worker'\n", json!(vault)),
        )
        .unwrap();
        fs::write(
            project.join(".shards-harness.json"),
            json!({"version":1,"enabled":true,"config_path":config}).to_string(),
        )
        .unwrap();
        Self {
            _temp: temp,
            root,
            project,
            vault,
            config,
        }
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy();
            if name.starts_with("SHARDS_") || name.starts_with("MESH_") {
                command.env_remove(name.as_ref());
            }
        }
        command
            .current_dir(&self.project)
            .env("SHARDS_CONFIG_PATH", &self.config)
            .env("SHARDS_CORE", "auto")
            .env("XDG_RUNTIME_DIR", self.root.join("runtime"));
        command
    }

    /// The operator's fix, exactly as the denial names it.
    fn daemon_start(&self) {
        daemon::host_bin();
        let out = self
            .command(daemon::shards_bin())
            .args(["daemon", "start"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "shards daemon start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// One PreToolUse hook in a fresh harness process that cannot start a daemon itself.
    fn pre_tool_use(&self, name: &str, args: Value, call: &str) -> Value {
        let event = json!({"hook_event_name":"PreToolUse","session_id":"gate","cwd":self.project,
            "turn_id":"turn","tool_use_id":call,"tool_name":name,"tool_input":args});
        let mut child = self
            .command(env!("CARGO_BIN_EXE_shards-harness"))
            .env("SHARDS_CORE_BIN", self.root.join("missing-daemon"))
            .args(["--host", "codex"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn skill(&self, call: &str) -> Value {
        self.pre_tool_use("Skill", json!({"skill":"shards"}), call)
    }

    fn manifest_pid(&self) -> Option<i32> {
        let dir = shards::core_spawn::state_dir(&self.vault)?;
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("core.json")).ok()?).ok()?;
        manifest["pid"].as_i64().map(|pid| pid as i32)
    }
}

/// The `core_unavailable` envelope a denial carries, or a panic naming what came back.
fn unavailable(output: &Value) -> Value {
    let hook = &output["hookSpecificOutput"];
    assert_eq!(hook["permissionDecision"], "deny", "{output}");
    let reason = hook["permissionDecisionReason"].as_str().unwrap();
    let first = reason.lines().next().unwrap();
    let envelope: Value = serde_json::from_str(
        first
            .strip_prefix("Shards harness: ")
            .unwrap_or_else(|| panic!("{reason}")),
    )
    .unwrap_or_else(|e| panic!("{e}: {reason}"));
    assert_eq!(envelope["kind"], "core_unavailable", "{envelope}");
    assert_eq!(envelope["fix"], "shards daemon start", "{envelope}");
    assert!(
        envelope["next_action"]
            .as_str()
            .unwrap()
            .contains("shards daemon start"),
        "{envelope}"
    );
    envelope
}

#[test]
fn a_stopped_daemon_denies_pre_tool_use_with_the_socket_and_the_fix() {
    let f = Fixture::new();
    let socket = CoreClient::new(&f.vault).unwrap().endpoint().to_path_buf();
    for output in [
        f.pre_tool_use(
            "mcp__shards__shards_task_new",
            json!({"title":"needs a daemon"}),
            "work",
        ),
        f.pre_tool_use("Edit", json!({"path":"code.rs"}), "edit"),
        // Orientation is refused too: nothing in an enrolled session can be verified.
        f.skill("orient"),
    ] {
        let envelope = unavailable(&output);
        assert_eq!(envelope["socket"], json!(socket), "{envelope}");
        assert_eq!(envelope["pid"], Value::Null, "{envelope}");
        let message = envelope["message"].as_str().unwrap();
        assert!(message.contains("no daemon is running"), "{message}");
        assert!(message.contains(&socket.display().to_string()), "{message}");
    }
}

#[test]
fn a_daemon_killed_between_events_denies_until_it_is_started_again() {
    let f = Fixture::new();
    f.daemon_start();
    assert_eq!(
        f.skill("first"),
        json!({}),
        "a running daemon lets orientation pass"
    );

    let pid = f
        .manifest_pid()
        .expect("the started daemon wrote its manifest");
    let socket = CoreClient::new(&f.vault).unwrap().endpoint().to_path_buf();
    let target = rustix::process::Pid::from_raw(pid).unwrap();
    rustix::process::kill_process(target, rustix::process::Signal::KILL).unwrap();
    // The process may linger as a zombie under its reaper; its listening socket does not.
    let until = Instant::now() + Duration::from_secs(5);
    while std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        assert!(Instant::now() < until, "daemon pid {pid} survived SIGKILL");
        std::thread::sleep(Duration::from_millis(20));
    }

    let envelope = unavailable(&f.skill("second"));
    assert_eq!(
        envelope["pid"],
        json!(pid),
        "the stale manifest is named: {envelope}"
    );
    assert_eq!(envelope["socket"], json!(socket), "{envelope}");
    assert!(
        envelope["message"]
            .as_str()
            .unwrap()
            .contains(&format!("pid {pid}")),
        "{envelope}"
    );

    f.daemon_start();
    assert_eq!(
        f.skill("third"),
        json!({}),
        "the restarted daemon lets hooks pass"
    );
}
