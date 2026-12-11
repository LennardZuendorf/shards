//! Background Todoist sync: the `[todoist]` interval and background keys, and the `shards watch`
//! loop that runs the sync on its schedule. Every watcher here runs against `FakeTodoist` with a
//! fixture `HOME`, a disabled keychain and a tiny schedule unit, and every wait is a bounded poll.

mod common;

use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use common::todoist::{project, task, FakeTodoist, TOKEN};
use common::VaultFixture;
use serde_json::Value as Json;

fn stderr_of(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn config_with_todoist(body: &str) -> VaultFixture {
    VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n[todoist]\n{body}"
    ))
}

fn get(f: &VaultFixture, key: &str) -> String {
    let out = f
        .cmd()
        .args(["config", "get", key])
        .output()
        .expect("run config get");
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

// --------------------------------------------------------------------------------------------
// config keys
// --------------------------------------------------------------------------------------------

#[test]
fn the_background_keys_default_to_300_seconds_and_on() {
    let f = config_with_todoist("");
    assert_eq!(get(&f, "todoist.interval_secs"), "300");
    assert_eq!(get(&f, "todoist.background"), "true");
}

#[test]
fn the_background_keys_read_what_the_file_says() {
    let f = config_with_todoist("interval_secs = 45\nbackground = false\n");
    assert_eq!(get(&f, "todoist.interval_secs"), "45");
    assert_eq!(get(&f, "todoist.background"), "false");
    let zero = config_with_todoist("interval_secs = 0\n");
    assert_eq!(get(&zero, "todoist.interval_secs"), "0");
}

#[test]
fn config_set_round_trips_the_background_keys_as_typed_values() {
    let f = config_with_todoist("");
    f.cmd()
        .args(["config", "set", "todoist.interval_secs", "60"])
        .assert()
        .success();
    f.cmd()
        .args(["config", "set", "todoist.background", "false"])
        .assert()
        .success();
    let text = std::fs::read_to_string(&f.config).expect("read config");
    assert!(
        text.contains("interval_secs = 60\n"),
        "an integer, not a string: {text}"
    );
    assert!(text.contains("background = false"), "{text}");
    assert_eq!(get(&f, "todoist.interval_secs"), "60");
    assert_eq!(get(&f, "todoist.background"), "false");
    f.cmd()
        .args(["config", "set", "todoist.interval_secs", "0"])
        .assert()
        .success();
    assert_eq!(get(&f, "todoist.interval_secs"), "0", "0 means off");
}

#[test]
fn config_set_refuses_a_negative_or_non_integer_interval_and_writes_nothing() {
    let f = config_with_todoist("interval_secs = 120\n");
    let before = std::fs::read_to_string(&f.config).expect("read config");
    for bad in ["-5", "1.5", "soon", "[1]", ""] {
        let out = f
            .cmd()
            // `--` so clap passes "-5" through as a value rather than reading a flag.
            .args(["config", "set", "todoist.interval_secs", "--", bad])
            .output()
            .expect("run config set");
        assert_eq!(out.status.code(), Some(2), "{bad:?}: {}", stderr_of(&out));
        assert!(
            stderr_of(&out).contains("config set todoist.interval_secs: expected"),
            "{bad:?}: {}",
            stderr_of(&out)
        );
    }
    let out = f
        .cmd()
        .args(["config", "set", "todoist.background", "maybe"])
        .output()
        .expect("run config set");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        std::fs::read_to_string(&f.config).expect("read config"),
        before,
        "a refused value leaves the file alone"
    );
}

#[test]
fn a_hand_written_bad_value_is_a_validation_error_naming_the_key() {
    for (body, key) in [
        ("interval_secs = -1\n", "[todoist].interval_secs"),
        ("interval_secs = 1.5\n", "[todoist].interval_secs"),
        ("interval_secs = \"60\"\n", "[todoist].interval_secs"),
        ("background = \"yes\"\n", "[todoist].background"),
        ("background = 1\n", "[todoist].background"),
    ] {
        let f = config_with_todoist(body);
        let out = f
            .cmd()
            .args(["config", "get", "todoist.interval_secs"])
            .output()
            .expect("run config get");
        assert_eq!(out.status.code(), Some(2), "{body}: {}", stderr_of(&out));
        assert!(stderr_of(&out).contains(key), "{body}: {}", stderr_of(&out));
    }
}

#[test]
fn a_config_without_a_todoist_table_still_loads_and_sets_no_background_keys() {
    let f = VaultFixture::new();
    let out = f
        .cmd()
        .args(["config", "get", "todoist.interval_secs"])
        .output()
        .expect("run config get");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        stderr_of(&out),
        "unknown config key: 'todoist.interval_secs'\n"
    );
}

// --------------------------------------------------------------------------------------------
// the watch loop
// --------------------------------------------------------------------------------------------

const TASK_DONE: &str = "---\nid: t-AAAA\ntype: task\ntitle: Ship it\nstatus: done\n\
                         reviewer: alice\n---\n\nThe body.\n";
/// Generous: every wait below is a poll that returns as soon as its condition holds.
const DEADLINE: Duration = Duration::from_secs(20);

/// A real `shards watch` child. The schedule runs 100 times faster than the clock
/// (`SHARDS_WATCH_TODOIST_UNIT_MS=10`), so an interval of 1 is 10 ms and the first retry after a
/// failure is 300 ms. Killed on drop.
struct Watcher {
    child: Child,
    out: PathBuf,
    err: PathBuf,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_watch(f: &VaultFixture, token: bool, extra: &[&str]) -> Watcher {
    let out = f.dir.path().join("watch.out");
    let err = f.dir.path().join("watch.err");
    let mut cmd = f.std_cmd();
    cmd.env("SHARDS_WATCH_TODOIST_UNIT_MS", "10");
    if token {
        cmd.env("TODOIST_API_TOKEN", TOKEN);
    } else {
        cmd.env_remove("TODOIST_API_TOKEN");
    }
    let child = cmd
        .args(["--json", "watch", "--no-index", "--debounce", "50"])
        .args(extra)
        .stdout(Stdio::from(
            std::fs::File::create(&out).expect("stdout file"),
        ))
        .stderr(Stdio::from(
            std::fs::File::create(&err).expect("stderr file"),
        ))
        .spawn()
        .expect("spawn watch");
    Watcher { child, out, err }
}

impl Watcher {
    fn events(&self) -> Vec<Json> {
        std::fs::read_to_string(&self.out)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(&self.err).unwrap_or_default()
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn started(&self) -> bool {
        self.events().iter().any(|e| e["event"] == "start")
    }
}

fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let began = Instant::now();
    while began.elapsed() < DEADLINE {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

fn status_of(f: &VaultFixture) -> Option<Json> {
    let text = std::fs::read_to_string(f.vault.join(".shards/todoist/status.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn project_requests(fake: &FakeTodoist) -> usize {
    fake.state()
        .requests
        .iter()
        .filter(|path| path.starts_with("/api/v1/projects"))
        .count()
}

/// A fake Todoist with one project and one task, and a vault whose `[todoist]` table points at
/// it with a 1-second (10 ms scaled) interval.
fn synced_fixture(fake: &FakeTodoist, interval_secs: u32, extra: &str) -> VaultFixture {
    fake.state().projects.push(project("p1", "Work"));
    fake.state().tasks.push(task("t1", "Hello", "p1"));
    let f = VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n[todoist]\n\
         projects = [\"Work\"]\nbase_url = \"{}\"\ninterval_secs = {interval_secs}\n{extra}",
        fake.base_url()
    ));
    // The recursive watch needs this folder at spawn time (see `watch_cli.rs`).
    std::fs::create_dir_all(f.vault.join("tasks/open")).expect("tasks/open");
    f
}

/// Prove the loop is alive and past its first scheduler check: a misfiled task is healed.
fn assert_loop_reconciles(f: &VaultFixture, w: &Watcher) {
    wait_for("the start event", || w.started());
    f.write("tasks/open/t-AAAA.md", TASK_DONE);
    wait_for("the misfiled task to move", || {
        f.vault.join("tasks/done/t-AAAA.md").is_file()
    });
}

#[test]
fn watch_syncs_at_start_and_then_repeatedly() {
    let fake = FakeTodoist::new();
    let f = synced_fixture(&fake, 1, "");
    let mut w = spawn_watch(&f, true, &[]);
    wait_for("three syncs", || project_requests(&fake) >= 3);
    let status = status_of(&f).expect("a status file");
    assert_eq!(status["source"], "watch");
    assert!(status["last_ok"].is_string(), "{status}");
    assert!(
        status["next_due"].is_string(),
        "the loop records when it syncs next: {status}"
    );
    assert!(
        f.files().iter().any(|p| p.starts_with("tasks/")),
        "the first sync pulled the task: {:?}",
        f.files()
    );
    assert!(
        w.events()
            .iter()
            .any(|e| e["event"] == "todoist" && e["outcome"] == "ok"),
        "a todoist event under --json: {:?}",
        w.events()
    );
    assert!(w.alive());
    assert!(!w.stderr().contains(TOKEN));
}

#[test]
fn watch_survives_a_server_error_backs_off_and_recovers() {
    let fake = FakeTodoist::new();
    let f = synced_fixture(&fake, 1, "");
    fake.state().status = Some(500);
    let mut w = spawn_watch(&f, true, &[]);
    let failures = || {
        status_of(&f)
            .and_then(|s| s["consecutive_failures"].as_u64())
            .unwrap_or(0)
    };
    wait_for("the first failure", || failures() >= 1);
    let first = Instant::now();
    wait_for("the second failure", || failures() >= 2);
    assert!(
        first.elapsed() >= Duration::from_millis(200),
        "the retry waits out the 30-unit backoff (300 ms here), it does not spin: {:?}",
        first.elapsed()
    );
    let status = status_of(&f).expect("status");
    assert_eq!(status["state"], "error");
    assert!(status["last_error"].is_string());
    assert!(status["next_due"].is_string(), "{status}");
    assert!(w.alive(), "a failed sync never ends the loop");
    assert!(
        !w.stderr().contains(TOKEN),
        "the token is never printed: {}",
        w.stderr()
    );

    fake.state().status = None;
    wait_for("recovery", || {
        status_of(&f).is_some_and(|s| s["state"] == "idle" && s["consecutive_failures"] == 0)
    });
    assert!(status_of(&f).expect("status")["last_ok"].is_string());
    assert!(w.alive());
}

#[test]
fn watch_with_no_token_records_no_token_prints_one_notice_and_keeps_reconciling() {
    let fake = FakeTodoist::new();
    let f = synced_fixture(&fake, 1, "");
    let w = spawn_watch(&f, false, &[]);
    assert_loop_reconciles(&f, &w);
    wait_for("the no_token state", || {
        status_of(&f).is_some_and(|s| s["state"] == "no_token")
    });
    // Let a good many 10 ms cycles pass: the notice must still be one.
    std::thread::sleep(Duration::from_millis(300));
    let status = status_of(&f).expect("status");
    assert_eq!(status["state"], "no_token");
    assert_eq!(
        status["consecutive_failures"], 0,
        "no token is not a failure"
    );
    assert!(status["last_error"].is_null(), "{status}");
    assert_eq!(
        w.stderr().matches("todoist token not set").count(),
        1,
        "exactly one notice: {}",
        w.stderr()
    );
    assert!(
        fake.state().requests.is_empty(),
        "nothing was sent without a token"
    );
}

#[test]
fn watch_never_starts_a_sync_while_the_lock_is_held_and_syncs_once_it_is_free() {
    let fake = FakeTodoist::new();
    let f = synced_fixture(&fake, 1, "");
    let lock = f.vault.join(".shards/todoist/sync.lock");
    std::fs::create_dir_all(lock.parent().expect("parent")).expect("dir");
    // A live pid (this test process) and a fresh mtime: another sync is running.
    std::fs::write(&lock, format!("{}\n", std::process::id())).expect("hold the lock");
    let mut w = spawn_watch(&f, true, &[]);
    wait_for("the loop to reschedule a busy sync", || {
        status_of(&f).is_some_and(|s| s["next_due"].is_string())
    });
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        fake.state().requests.is_empty(),
        "no request while the lock is held: {:?}",
        fake.state().requests
    );
    let held = status_of(&f).expect("status");
    assert_ne!(held["state"], "running", "{held}");
    assert_ne!(held["state"], "error", "busy is not a failure: {held}");
    assert_eq!(held["consecutive_failures"], 0);
    assert!(w.alive());

    std::fs::remove_file(&lock).expect("release the lock");
    wait_for("the sync after the lock is free", || {
        project_requests(&fake) >= 1
    });
    wait_for("an ok status", || {
        status_of(&f).is_some_and(|s| s["state"] == "idle" && s["last_ok"].is_string())
    });
}

#[test]
fn background_off_records_off_and_never_syncs() {
    for (interval, extra) in [(1, "background = false\n"), (0, "")] {
        let fake = FakeTodoist::new();
        let f = synced_fixture(&fake, interval, extra);
        let w = spawn_watch(&f, true, &[]);
        assert_loop_reconciles(&f, &w);
        wait_for("the off state", || {
            status_of(&f).is_some_and(|s| s["state"] == "off")
        });
        assert!(
            fake.state().requests.is_empty(),
            "{extra}: {:?}",
            fake.state().requests
        );
        assert!(status_of(&f).expect("status")["next_due"].is_null());
    }
}

#[test]
fn no_todoist_flag_once_and_a_missing_section_never_sync() {
    // --no-todoist
    let fake = FakeTodoist::new();
    let f = synced_fixture(&fake, 1, "");
    let w = spawn_watch(&f, true, &["--no-todoist"]);
    assert_loop_reconciles(&f, &w);
    assert!(
        fake.state().requests.is_empty(),
        "{:?}",
        fake.state().requests
    );
    assert!(status_of(&f).is_none(), "--no-todoist writes no status");
    drop(w);

    // --once runs no Todoist sync.
    let fake = FakeTodoist::new();
    let f = synced_fixture(&fake, 1, "");
    f.cmd()
        .env("TODOIST_API_TOKEN", TOKEN)
        .args(["watch", "--once", "--no-index"])
        .assert()
        .success();
    assert!(
        fake.state().requests.is_empty(),
        "{:?}",
        fake.state().requests
    );
    assert!(status_of(&f).is_none());

    // No [todoist] section: nothing to sync, nothing recorded.
    let f = VaultFixture::new();
    std::fs::create_dir_all(f.vault.join("tasks/open")).expect("tasks/open");
    let w = spawn_watch(&f, true, &[]);
    assert_loop_reconciles(&f, &w);
    assert!(status_of(&f).is_none());
}
