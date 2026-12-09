//! A spawned core and its forwarded CLI reads must leave the vault untouched.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustix::process::Pid;
use shards::core_spawn::ensure_core;
use tempfile::TempDir;

static ENV: Mutex<()> = Mutex::new(());

struct Fixture {
    _root: TempDir,
    vault: PathBuf,
    config: PathBuf,
    home: PathBuf,
    runtime: PathBuf,
    _env: MutexGuard<'static, ()>,
}

impl Fixture {
    fn new() -> Self {
        let env = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::Builder::new()
            .prefix("sh-vw-")
            .tempdir_in("/tmp")
            .unwrap();
        let vault = root.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let vault = std::fs::canonicalize(vault).unwrap();
        let _ = std::fs::create_dir(vault.join("notes"));
        let _ = std::fs::create_dir(vault.join("tasks"));
        let home = root.path().join("home");
        let runtime = root.path().join("runtime");
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(&runtime).unwrap();
        let config = root.path().join("config.toml");
        std::fs::write(
            &config,
            format!(
                "[core]\nvault_path = {:?}\nagent = \"tester\"\n\n[tasks]\ncollections = [\"tester\"]\n",
                vault.to_str().unwrap()
            ),
        )
        .unwrap();
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        std::env::set_var("SHARDS_CORE_BIN", env!("CARGO_BIN_EXE_shards-host"));
        std::env::set_var("SHARDS_CONFIG_PATH", &config);
        std::env::set_var("SHARDS_VAULT", &vault);
        std::env::remove_var("SHARDS_CORE");
        Self {
            _root: root,
            vault,
            config,
            home,
            runtime,
            _env: env,
        }
    }

    fn core(&self) -> shards::core_spawn::CoreHandle {
        ensure_core(&self.vault, Some(&self.config)).expect("the core starts and serves")
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        let exe = std::env::current_exe().unwrap();
        let bin = exe.parent().unwrap().parent().unwrap().join("shards");
        Command::new(bin)
            .args(args)
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("SHARDS_CONFIG_PATH", &self.config)
            .env("SHARDS_VAULT", &self.vault)
            .output()
            .expect("run the real shards CLI")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // The core outlives its caller; kill any service for this vault during teardown.
        let state = shards_host::core_service::state_dir_for(
            &self.vault,
            Some(self.runtime.clone().into_os_string()),
            None,
        )
        .unwrap();
        if let Ok(text) = std::fs::read_to_string(state.join("core.json")) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(pid) = value["pid"].as_u64().and_then(|n| Pid::from_raw(n as i32)) {
                    let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < deadline
                        && rustix::process::test_kill_process(pid).is_ok()
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }
        }
    }
}

fn snapshot(root: &Path) -> BTreeMap<String, (String, Option<Vec<u8>>)> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, (String, Option<Vec<u8>>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if kind.is_dir() {
                out.insert(rel, ("dir".into(), None));
                visit(root, &path, out);
            } else if kind.is_file() {
                out.insert(rel, ("file".into(), Some(std::fs::read(path).unwrap())));
            } else {
                out.insert(rel, ("other".into(), None));
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

#[test]
fn spawning_a_core_does_not_materialize_space_roots() {
    let fx = Fixture::new();
    std::fs::write(fx.vault.join("notes/seed.md"), "owner note\n").unwrap();
    std::fs::write(fx.vault.join("tasks/seed.md"), "owner task\n").unwrap();
    let before = snapshot(&fx.vault);
    let core = fx.core();
    core.health().expect("wait until the spawned core serves");
    assert_eq!(snapshot(&fx.vault), before);
    for absent in ["memories", "scratch", "assets"] {
        assert!(
            !fx.vault.join(absent).exists(),
            "watching created {absent}/"
        );
    }
}

#[test]
fn task_reads_through_a_live_core_are_vault_inert() {
    let fx = Fixture::new();
    std::fs::create_dir_all(fx.vault.join("tasks/done")).unwrap();
    std::fs::write(
        fx.vault.join("tasks/done/t-READ.md"),
        "---\nid: t-READ\ntype: task\ntitle: Read me\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-09T00:00:00Z\nstatus: done\n---\n\nBody\n",
    )
    .unwrap();
    let _core = fx.core();
    let before = snapshot(&fx.vault);
    for args in [
        vec!["task", "get", "t-READ", "--json"],
        vec!["task", "list", "--json"],
    ] {
        let output = fx.cli(&args);
        assert!(
            output.status.success(),
            "CLI failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(snapshot(&fx.vault), before);
}

#[test]
fn frontmatter_only_completion_date_change_does_not_settle_the_managed_line() {
    let fx = Fixture::new();
    std::fs::create_dir_all(fx.vault.join("tasks/done")).unwrap();
    let path = fx.vault.join("tasks/done/t-DATE.md");
    let line = "- [x] Backdated ✅ 2026-12-09 🆔 t-DATE";
    let digest = shards::domain::taskline::digest(line);
    std::fs::write(
        &path,
        format!("---\nid: t-DATE\ntype: task\ntitle: Backdated\nstatus: done\ncompleted: 2026-12-09T00:00:00Z\nupdated: 2026-12-09T00:00:00Z\nline_digest: {digest}\n---\n\n{line}\nBody\n"),
    )
    .unwrap();
    let _core = fx.core();
    let before = std::fs::read(&path).unwrap();
    let changed = String::from_utf8(before.clone())
        .unwrap()
        .replace(
            "completed: 2026-12-09T00:00:00Z",
            "completed: 2026-12-01T00:00:00Z",
        )
        .replace(
            "updated: 2026-12-09T00:00:00Z",
            "updated: 2026-12-01T00:00:00Z",
        );
    std::fs::write(&path, changed).unwrap();
    let expected = std::fs::read(&path).unwrap();
    std::thread::sleep(Duration::from_millis(1_200));
    assert_eq!(std::fs::read(path).unwrap(), expected);
}

#[test]
fn a_live_core_settles_a_moved_managed_line() {
    let fx = Fixture::new();
    std::fs::create_dir_all(fx.vault.join("tasks/open")).unwrap();
    let path = fx.vault.join("tasks/open/t-LIVE.md");
    let original_line = "- [ ] Before 🆔 t-LIVE";
    let original_digest = shards::domain::taskline::digest(original_line);
    std::fs::write(
        &path,
        format!(
            "---\nid: t-LIVE\ntype: task\ntitle: Before\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-09T00:00:00Z\nstatus: open\nline_digest: {original_digest}\n---\n\n{original_line}\nBody\n"
        ),
    )
    .unwrap();
    let _core = fx.core();

    // Keep the baseline while changing the managed line, as an editor does.
    let moved_line = "- [ ] Renamed 🆔 t-LIVE";
    let changed = std::fs::read_to_string(&path)
        .unwrap()
        .replace(original_line, moved_line);
    std::fs::write(&path, changed).unwrap();

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut settled = false;
    while Instant::now() < deadline {
        if let Some(doc) = shards::fm::read_doc(&path) {
            let line = doc.body.lines().next().unwrap_or_default();
            if shards::model::common::meta_str(&doc.meta, "title") == Some("Renamed")
                && shards::model::common::meta_str(&doc.meta, "line_digest")
                    == Some(shards::domain::taskline::digest(line).as_str())
            {
                settled = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        settled,
        "the live core did not settle the moved managed line"
    );
}
