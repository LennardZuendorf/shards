//! The shared sync status file, the overlap lock and `shards todoist status`, through the real
//! binary against the shared local fake Todoist API.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::todoist::{project, FakeTodoist, TOKEN};
use common::VaultFixture;
use serde_json::{json, Value as Json};

struct Out {
    stdout: String,
    stderr: String,
    code: i32,
}

fn run(f: &VaultFixture, token: bool, args: &[&str]) -> Out {
    let mut cmd = f.cmd();
    cmd.env("SHARDS_TRASH", "vault").args(args);
    if token {
        cmd.env("TODOIST_API_TOKEN", TOKEN);
    } else {
        cmd.env_remove("TODOIST_API_TOKEN");
    }
    let output = cmd.output().expect("run shards");
    Out {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    }
}

fn sync(f: &VaultFixture, extra: &[&str]) -> Out {
    let mut args = vec!["todoist", "sync", "--json"];
    args.extend_from_slice(extra);
    run(f, true, &args)
}

fn sync_ok(f: &VaultFixture) -> Json {
    let out = sync(f, &[]);
    assert_eq!(out.code, 0, "stderr={} stdout={}", out.stderr, out.stdout);
    serde_json::from_str(out.stdout.trim()).expect("sync json")
}

fn status_cmd(f: &VaultFixture, extra: &[&str]) -> Out {
    let mut args = vec!["todoist", "status"];
    args.extend_from_slice(extra);
    run(f, false, &args)
}

fn status_json(f: &VaultFixture) -> Json {
    let out = status_cmd(f, &["--json"]);
    assert_eq!(out.code, 0, "stderr={} stdout={}", out.stderr, out.stdout);
    serde_json::from_str(out.stdout.trim()).expect("status json")
}

fn todoist_dir(f: &VaultFixture) -> PathBuf {
    f.vault.join(".shards").join("todoist")
}

fn status_file(f: &VaultFixture) -> PathBuf {
    todoist_dir(f).join("status.json")
}

fn lock_file(f: &VaultFixture) -> PathBuf {
    todoist_dir(f).join("sync.lock")
}

fn status_on_disk(f: &VaultFixture) -> Json {
    let text = std::fs::read_to_string(status_file(f)).expect("status.json exists");
    serde_json::from_str(&text).expect("status.json is JSON")
}

fn write_status(f: &VaultFixture, value: &Json) {
    std::fs::create_dir_all(todoist_dir(f)).expect("dir");
    std::fs::write(status_file(f), value.to_string()).expect("write status");
}

fn hold_lock(f: &VaultFixture, pid: &str, age_secs: u64) {
    std::fs::create_dir_all(todoist_dir(f)).expect("dir");
    let path = lock_file(f);
    std::fs::write(&path, format!("{pid}\n")).expect("write lock");
    let file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("open lock");
    file.set_modified(SystemTime::now() - Duration::from_secs(age_secs))
        .expect("age the lock");
}

fn live_pid() -> String {
    std::process::id().to_string()
}

fn iso_ago(secs: i64) -> String {
    let at = chrono::Utc::now() - chrono::Duration::seconds(secs);
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn edit_title(f: &VaultFixture, id: &str, title: &str) {
    let output = f
        .cmd()
        .args(["--quiet", "task", "update", id, "--title", title])
        .output()
        .expect("task update");
    assert!(output.status.success(), "{output:?}");
}

/// Seed one Work task (101), run the first sync and return the vault id.
fn seeded(fake: &FakeTodoist) -> (VaultFixture, String) {
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![json!({
            "id": "101",
            "content": "Ship it",
            "project_id": "p1",
            "priority": 3
        })];
    }
    let f = fake.fixture();
    let report = sync_ok(&f);
    let id = report["pulled"]["tasks"][0]["vault_id"]
        .as_str()
        .expect("vault id")
        .to_string();
    (f, id)
}

/// Every file under the vault with its bytes, for before/after comparison.
fn vault_bytes(f: &VaultFixture) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for path in f.files() {
        let bytes = std::fs::read(f.vault.join(&path)).unwrap_or_default();
        out.push((path, bytes));
    }
    out.sort();
    out
}

// ---------------------------------------------------------------------------------------
// status written by sync
// ---------------------------------------------------------------------------------------

#[test]
fn a_successful_sync_records_idle_with_counts_and_last_ok() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);

    let status = status_on_disk(&f);
    assert_eq!(status["state"], "idle", "{status}");
    assert_eq!(status["consecutive_failures"], 0, "{status}");
    assert_eq!(status["source"], "cli", "{status}");
    assert!(status["last_ok"].as_str().is_some(), "{status}");
    assert!(status["last_started"].as_str().is_some(), "{status}");
    assert!(status["last_error"].is_null(), "{status}");
    assert_eq!(status["last_report"]["pulled"], 1, "{status}");
    assert_eq!(status["last_report"]["pushed"], 0, "{status}");
    assert_eq!(status["last_report"]["conflicts"], 0, "{status}");
    assert_eq!(status["last_report"]["failed"], 0, "{status}");
    assert!(!lock_file(&f).exists(), "the lock is released after a sync");
}

#[test]
fn the_status_reads_running_while_a_sync_is_in_flight() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake);
    edit_title(&f, &id, "Ship it now");

    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let (path, sink) = (status_file(&f), Arc::clone(&seen));
    fake.state().on_post = Some(Arc::new(move |_| {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        sink.lock().expect("sink").push(text);
    }));

    let report = sync_ok(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    let seen = seen.lock().expect("seen");
    assert_eq!(seen.len(), 1, "{seen:?}");
    let during: Json = serde_json::from_str(&seen[0]).expect("status json mid-sync");
    assert_eq!(during["state"], "running", "{during}");
    assert_eq!(status_on_disk(&f)["state"], "idle");
}

#[test]
fn a_failed_sync_records_an_error_and_leaves_the_vault_and_bases_alone() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake);
    let ok_at = status_on_disk(&f)["last_ok"].clone();
    edit_title(&f, &id, "Ship it now");
    let before = vault_bytes(&f);

    fake.state().status = Some(500);
    let out = sync(&f, &[]);
    assert_ne!(out.code, 0, "{}", out.stdout);

    let status = status_on_disk(&f);
    assert_eq!(status["state"], "error", "{status}");
    assert_eq!(status["consecutive_failures"], 1, "{status}");
    assert!(
        status["last_error"]
            .as_str()
            .is_some_and(|text| !text.is_empty()),
        "{status}"
    );
    assert_eq!(status["last_ok"], ok_at, "a failure keeps the last ok time");
    assert!(!lock_file(&f).exists());

    let after = vault_bytes(&f);
    let changed: Vec<&str> = after
        .iter()
        .filter(|row| !row.0.ends_with("status.json"))
        .filter(|row| before.iter().find(|old| old.0 == row.0) != Some(row))
        .map(|row| row.0.as_str())
        .collect();
    assert!(changed.is_empty(), "a failed sync changed {changed:?}");
    assert!(
        fake.state().posts.is_empty(),
        "nothing was sent: {:?}",
        fake.state().posts
    );

    // A second failure counts up; one success resets the counter and sends the edit.
    let again = sync(&f, &[]);
    assert_ne!(again.code, 0);
    assert_eq!(status_on_disk(&f)["consecutive_failures"], 2);
    fake.state().status = None;
    let report = sync_ok(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    let status = status_on_disk(&f);
    assert_eq!(status["state"], "idle", "{status}");
    assert_eq!(status["consecutive_failures"], 0, "{status}");
    assert!(status["last_error"].is_null(), "{status}");
}

#[test]
fn the_status_file_never_holds_the_token() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    assert!(!std::fs::read_to_string(status_file(&f))
        .expect("ok status")
        .contains(TOKEN));

    // The fake echoes the credential in its 401 body, which is the worst case for a message.
    fake.state().status = Some(401);
    let out = sync(&f, &[]);
    assert_ne!(out.code, 0);
    let text = std::fs::read_to_string(status_file(&f)).expect("error status");
    assert!(text.contains("error"), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
    assert!(!text.contains("Bearer"), "{text}");
    assert!(!out.stderr.contains(TOKEN) && !out.stdout.contains(TOKEN));
}

#[test]
fn no_token_records_no_token_and_counts_no_failure() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    let out = run(&f, false, &["todoist", "sync", "--json"]);
    assert_ne!(out.code, 0);
    assert!(out.stderr.contains("token"), "{}", out.stderr);

    let status = status_on_disk(&f);
    assert_eq!(status["state"], "no_token", "{status}");
    assert_eq!(status["consecutive_failures"], 0, "{status}");
    assert!(!lock_file(&f).exists());
    assert!(
        fake.state().requests.is_empty(),
        "no request without a token"
    );
}

#[test]
fn a_missing_todoist_section_touches_no_status() {
    let f = VaultFixture::new();
    let out = run(&f, true, &["todoist", "sync", "--json"]);
    assert_ne!(out.code, 0);
    assert!(!status_file(&f).exists());
    assert!(!lock_file(&f).exists());
}

#[test]
fn no_token_and_no_section_have_their_own_error_kinds() {
    // Consumers key on `kind`, never on the message (the host's Settings panel does).
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    let out = run(&f, false, &["todoist", "sync", "--json"]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    let env: Json = serde_json::from_str(out.stderr.trim()).expect("error envelope");
    assert_eq!(env["kind"], "todoist_no_token", "{env}");

    let bare = VaultFixture::new();
    let out = run(&bare, true, &["todoist", "sync", "--json"]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    let env: Json = serde_json::from_str(out.stderr.trim()).expect("error envelope");
    assert_eq!(env["kind"], "todoist_not_configured", "{env}");
}

#[test]
fn the_status_file_is_not_taken_for_a_task_link() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    assert!(status_file(&f).is_file());

    let report = sync_ok(&f);
    assert_eq!(report["removed"], json!([]), "{report}");
    assert!(
        !todoist_dir(&f).join("deleted").exists(),
        "no tombstone was written for the status file"
    );
}

// ---------------------------------------------------------------------------------------
// the overlap lock
// ---------------------------------------------------------------------------------------

#[test]
fn a_held_lock_makes_sync_busy_with_no_vault_change() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake);
    edit_title(&f, &id, "Ship it now");
    let requests_before = fake.state().requests.len();
    hold_lock(&f, &live_pid(), 0);
    let before = vault_bytes(&f);

    let out = sync(&f, &[]);
    assert_eq!(out.code, 4, "stderr={} stdout={}", out.stderr, out.stdout);
    assert!(out.stderr.contains("busy"), "{}", out.stderr);
    assert_eq!(vault_bytes(&f), before, "a busy sync changes nothing");
    assert_eq!(
        fake.state().requests.len(),
        requests_before,
        "a busy sync makes no request"
    );
    assert!(fake.state().posts.is_empty());
    assert!(lock_file(&f).exists(), "the other holder keeps its lock");
}

#[test]
fn a_lock_older_than_its_ttl_is_reclaimed() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    hold_lock(&f, &live_pid(), 10 * 60);

    let report = sync_ok(&f);
    assert_eq!(report["dry_run"], false);
    assert!(!lock_file(&f).exists(), "the reclaimed lock was released");
}

#[test]
fn a_lock_of_a_dead_pid_is_reclaimed() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    hold_lock(&f, "999999", 0);

    sync_ok(&f);
    assert!(!lock_file(&f).exists());
}

#[test]
fn a_dry_run_takes_no_lock_and_writes_no_status() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    let status_before = std::fs::read(status_file(&f)).expect("status after first sync");

    // A held lock does not stop a dry run, and the dry run leaves the lock alone.
    hold_lock(&f, &live_pid(), 0);
    let out = sync(&f, &["--dry-run"]);
    assert_eq!(out.code, 0, "stderr={} stdout={}", out.stderr, out.stdout);
    assert_eq!(
        std::fs::read(status_file(&f)).expect("status"),
        status_before,
        "a dry run writes no status"
    );
    assert!(lock_file(&f).exists());
}

#[test]
fn a_dry_run_on_a_fresh_vault_creates_no_status_and_no_lock() {
    let fake = FakeTodoist::new();
    fake.state().projects = vec![project("p1", "Work")];
    let f = fake.fixture();
    let out = sync(&f, &["--dry-run"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(!status_file(&f).exists());
    assert!(!lock_file(&f).exists());
}

// ---------------------------------------------------------------------------------------
// `shards todoist status`
// ---------------------------------------------------------------------------------------

#[test]
fn status_of_a_vault_that_never_synced_is_idle_and_empty() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    let json = status_json(&f);
    assert_eq!(json["state"], "idle", "{json}");
    assert!(json["last_ok"].is_null(), "{json}");
    assert_eq!(json["consecutive_failures"], 0, "{json}");
    let text = status_cmd(&f, &[]);
    assert_eq!(text.code, 0);
    assert!(text.stdout.contains("never synced"), "{}", text.stdout);
    assert!(!status_file(&f).exists(), "status is read-only");
}

#[test]
fn status_reports_idle_after_a_sync_in_text_and_json() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    let json = status_json(&f);
    assert_eq!(json["state"], "idle", "{json}");
    assert_eq!(json["last_report"]["pulled"], 1, "{json}");
    assert_eq!(json["source"], "cli", "{json}");

    let text = status_cmd(&f, &[]);
    assert_eq!(text.code, 0);
    assert!(text.stdout.contains("idle"), "{}", text.stdout);
    assert!(text.stdout.contains("last ok"), "{}", text.stdout);
    assert!(text.stdout.contains("pulled=1"), "{}", text.stdout);
}

#[test]
fn status_reports_a_fresh_running_state_while_the_lock_is_live() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    write_status(
        &f,
        &json!({"state": "running", "last_started": iso_ago(5), "source": "watch"}),
    );
    hold_lock(&f, &live_pid(), 0);
    let json = status_json(&f);
    assert_eq!(json["state"], "running", "{json}");
    assert_eq!(json["source"], "watch", "{json}");
    assert!(status_cmd(&f, &[]).stdout.contains("running"));
}

#[test]
fn a_stale_running_status_older_than_the_ttl_reads_as_error() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    write_status(
        &f,
        &json!({"state": "running", "last_started": iso_ago(3600)}),
    );
    // Even with a live lock, a start older than the TTL is a hung or crashed sync.
    hold_lock(&f, &live_pid(), 0);
    let json = status_json(&f);
    assert_eq!(json["state"], "error", "{json}");
    assert!(json["last_error"].as_str().is_some(), "{json}");
    let on_disk = status_on_disk(&f);
    assert_eq!(
        on_disk["state"], "running",
        "reading never rewrites the file"
    );
}

#[test]
fn a_running_status_with_no_live_lock_reads_as_error() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    write_status(&f, &json!({"state": "running", "last_started": iso_ago(5)}));
    let json = status_json(&f);
    assert_eq!(json["state"], "error", "{json}");

    hold_lock(&f, "999999", 0);
    assert_eq!(status_json(&f)["state"], "error", "a dead pid is not live");
}

#[test]
fn status_reports_error_no_token_and_off() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();

    write_status(
        &f,
        &json!({
            "state": "error",
            "last_error": "todoist: HTTP 500",
            "consecutive_failures": 3,
            "last_ok": iso_ago(600),
            "next_due": iso_ago(-120)
        }),
    );
    let json = status_json(&f);
    assert_eq!(json["state"], "error");
    assert_eq!(json["consecutive_failures"], 3);
    let text = status_cmd(&f, &[]).stdout;
    assert!(text.contains("error"), "{text}");
    assert!(text.contains("todoist: HTTP 500"), "{text}");
    assert!(text.contains("failures: 3"), "{text}");
    assert!(text.contains("next due"), "{text}");

    write_status(&f, &json!({"state": "no_token"}));
    assert_eq!(status_json(&f)["state"], "no_token");
    let text = status_cmd(&f, &[]).stdout;
    assert!(text.contains("no_token"), "{text}");
    assert!(text.contains("token set"), "{text}");

    write_status(&f, &json!({"state": "off"}));
    assert_eq!(status_json(&f)["state"], "off");
    assert!(status_cmd(&f, &[]).stdout.contains("off"));
}

#[test]
fn status_refuses_a_corrupt_file_with_a_clear_error() {
    let fake = FakeTodoist::new();
    let f = fake.fixture();
    std::fs::create_dir_all(todoist_dir(&f)).expect("dir");
    std::fs::write(status_file(&f), "{not json").expect("write");
    let out = status_cmd(&f, &["--json"]);
    assert_ne!(out.code, 0);
    assert!(out.stderr.contains("status.json"), "{}", out.stderr);
}

#[test]
fn a_sync_recovers_from_a_corrupt_status_file() {
    let fake = FakeTodoist::new();
    let (f, _) = seeded(&fake);
    std::fs::write(status_file(&f), "{not json").expect("corrupt");
    sync_ok(&f);
    assert_eq!(status_on_disk(&f)["state"], "idle");
}
