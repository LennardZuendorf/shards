//! The harness is the resident core's strict consumer: in auto mode an enrolled hook that
//! cannot reach a core fails, naming the socket and the fix, and never runs linked.
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    project: PathBuf,
    vault: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("hg-")
            .tempdir_in("/tmp")
            .unwrap();
        let root = shards::storage::realpath(temp.path());
        let project = root.join("project");
        let vault = root.join("vault");
        for dir in [&project, &vault, &root.join("home"), &root.join("runtime")] {
            fs::create_dir(dir).unwrap();
        }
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
        }
    }

    /// One codex hook event, run with no reachable core and no `shards-host` to spawn.
    fn hook(&self, kind: &str, mode: Option<&str>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_shards-harness"));
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().to_string();
            if name.starts_with("SHARDS_") || name.starts_with("MESH_") {
                command.env_remove(name);
            }
        }
        command
            .current_dir(&self.project)
            .env("HOME", self.root.join("home"))
            .env("XDG_RUNTIME_DIR", self.root.join("runtime"))
            .env("SHARDS_CONFIG_PATH", self.root.join("config.toml"))
            .env("SHARDS_CORE_BIN", self.root.join("missing/shards-host"))
            .args(["--host", "codex"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(mode) = mode {
            command.env("SHARDS_CORE", mode);
        }
        let mut event = json!({"hook_event_name":kind,"session_id":"s","cwd":self.project,
            "tool_use_id":"c1","tool_name":"Bash","tool_input":{"command":"ls"},"turn_id":"turn"});
        if kind == "PostToolUse" {
            event["tool_response"] = json!("ok");
        }
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn socket(&self) -> String {
        let digest = shards::core_client::vault_digest(&self.vault).unwrap();
        self.root
            .join("home/.shards/run")
            .join(format!("shards-{digest}.core.sock"))
            .display()
            .to_string()
    }
}

#[test]
fn an_unreachable_core_denies_pre_tool_use_naming_the_socket_and_the_fix() {
    let f = Fixture::new();
    for mode in [None, Some("auto")] {
        let out = f.hook("PreToolUse", mode);
        assert_eq!(out.status.code(), Some(1), "{mode:?}: {out:?}");
        let stdout: Value = serde_json::from_slice(&out.stdout).unwrap();
        let output = &stdout["hookSpecificOutput"];
        assert_eq!(output["permissionDecision"], "deny", "{stdout}");
        let reason = output["permissionDecisionReason"].as_str().unwrap();
        assert!(reason.contains(&f.socket()), "names the socket: {reason}");
        assert!(
            reason.contains("shards core start"),
            "names the fix: {reason}"
        );
        assert!(
            reason.contains("shards-host"),
            "names the install: {reason}"
        );

        let stderr = String::from_utf8_lossy(&out.stderr);
        let envelope: Value = serde_json::from_str(stderr.lines().next().unwrap()).unwrap();
        assert_eq!(envelope["kind"], "core_unavailable", "{stderr}");
        assert_eq!(envelope["socket"], f.socket(), "{stderr}");
    }
}

#[test]
fn an_unreachable_core_fails_every_other_event_with_an_empty_result() {
    let f = Fixture::new();
    let out = f.hook("PostToolUse", None);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
}

#[test]
fn the_operators_linked_mode_runs_the_hook_without_a_core() {
    let f = Fixture::new();
    let out = f.hook("PreToolUse", Some("off"));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("no resident core"), "{stdout}");
    assert!(
        !f.root
            .join("runtime/shards")
            .read_dir()
            .is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().join("core.json").exists()))),
        "linked mode starts no core"
    );
}
