//! The disconnected daily workflow, scripted end to end (slice 6).
//!
//! One synced vault, then Todoist goes away: through the real CLI the owner creates, edits, ticks,
//! finishes and deletes tasks while every sync fails (a 500, a refused connection, a held lock and
//! a short `shards watch`). Nothing may be lost or changed by a failed sync. Todoist comes back and
//! one sync must deliver every edit exactly once. A truncated or unreadable file must never close
//! or delete anything remotely. Everything runs against `FakeTodoist` (with `simulate` on, so the
//! fake applies what a sync sends), a temp HOME and a disabled keychain.

mod common;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use common::todoist::{project, FakeTodoist, TOKEN};
use common::VaultFixture;
use serde_json::{json, Value as Json};

const DEADLINE: Duration = Duration::from_secs(20);

// --------------------------------------------------------------------------------------------
// helpers
// --------------------------------------------------------------------------------------------

fn sync_raw(f: &VaultFixture, args: &[&str]) -> std::process::Output {
    f.cmd()
        // The first sync demand-starts the daemon that later runs the watch scheduler.
        .env("SHARDS_WATCH_TODOIST_UNIT_MS", "10")
        .env("TODOIST_API_TOKEN", TOKEN)
        .env("SHARDS_TRASH", "vault")
        .args(["todoist", "sync"])
        .args(args)
        .output()
        .expect("run shards todoist sync")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn sync_json(f: &VaultFixture) -> Json {
    let out = sync_raw(f, &["--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    serde_json::from_str(text(&out.stdout).trim()).expect("sync json")
}

/// A sync that must fail without a panic and without printing the token.
fn failing_sync(f: &VaultFixture) -> i32 {
    let out = sync_raw(f, &[]);
    let code = out.status.code().expect("exit code, not a signal");
    assert_ne!(code, 0, "the sync must fail");
    assert_ne!(code, 101, "a panic: {}", text(&out.stderr));
    let both = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(!both.contains("panicked"), "{both}");
    assert!(!both.contains(TOKEN), "the token leaked: {both}");
    code
}

fn shards(f: &VaultFixture, args: &[&str]) -> String {
    let out = f
        .cmd()
        .env("SHARDS_TRASH", "vault")
        .arg("--quiet")
        .args(args)
        .output()
        .expect("run shards");
    assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
    text(&out.stdout)
}

fn status(f: &VaultFixture) -> Json {
    let raw = std::fs::read_to_string(f.vault.join(".shards/todoist/status.json"))
        .expect("a status file");
    serde_json::from_str(&raw).expect("status json")
}

fn lock_path(f: &VaultFixture) -> PathBuf {
    f.vault.join(".shards/todoist/sync.lock")
}

/// Every file of the vault by relative path, except the two files a sync writes by design (the
/// status file and the lock). A failed sync must leave this map exactly as it was.
fn tree(f: &VaultFixture) -> BTreeMap<String, Vec<u8>> {
    f.files()
        .into_iter()
        .filter(|path| path != ".shards/todoist/status.json" && path != ".shards/todoist/sync.lock")
        // A watcher stopped with SIGKILL (it has no signal handler) can leave the temp file of a
        // status write it was making. It is never a task, a base or a lock.
        .filter(|path| {
            !(path.starts_with(".shards/todoist/.status.json.") && path.ends_with(".tmp"))
        })
        .map(|path| {
            let bytes = std::fs::read(f.vault.join(&path)).unwrap_or_default();
            (path, bytes)
        })
        .collect()
}

fn assert_tree_eq(
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
    why: &str,
) {
    let names = |t: &BTreeMap<String, Vec<u8>>| t.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(before), names(after), "{why}: the file set changed");
    for (path, bytes) in before {
        assert!(
            after.get(path) == Some(bytes),
            "{why}: {path} changed\nbefore: {}\nafter: {}",
            text(bytes),
            text(&after[path])
        );
    }
}

fn task_file(f: &VaultFixture, id: &str) -> String {
    f.files()
        .into_iter()
        .find(|path| path.ends_with(&format!("{id}.md")) && !path.contains(".conflicts"))
        .unwrap_or_else(|| panic!("no file for {id}: {:?}", f.files()))
}

fn posts(fake: &FakeTodoist, suffix: &str) -> usize {
    fake.state()
        .posts
        .iter()
        .filter(|(path, _)| path.ends_with(suffix))
        .count()
}

/// A copy of the POST log, for failure messages: formatting one while a guard from `state()` is
/// still alive in the same statement would deadlock on the fake's mutex.
fn post_log(fake: &FakeTodoist) -> Vec<(String, String)> {
    fake.state().posts.clone()
}

fn trash_files(f: &VaultFixture) -> Vec<String> {
    f.files()
        .into_iter()
        .filter(|path| path.starts_with(".shards/trash/"))
        .collect()
}

fn set_base_url(f: &VaultFixture, from: &str, to: &str) {
    let config = std::fs::read_to_string(&f.config).expect("config");
    assert!(config.contains(from), "{config}");
    std::fs::write(&f.config, config.replace(from, to)).expect("rewrite config");
}

/// A loopback port nothing listens on: the connection is refused.
fn closed_port_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    drop(listener);
    url
}

fn tick_in_editor(f: &VaultFixture, id: &str, title: &str) {
    let path = task_file(f, id);
    let body = f.read(&path);
    let from = format!("- [ ] {title}");
    assert!(body.contains(&from), "{body}");
    f.write(&path, &body.replace(&from, &format!("- [x] {title}")));
}

fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let began = Instant::now();
    while began.elapsed() < DEADLINE {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

/// A real `shards watch` child on a scaled schedule (one schedule second is 10 ms). Killed on drop.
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

fn spawn_watch(f: &VaultFixture) -> Watcher {
    let out = f.dir.path().join("watch.out");
    let err = f.dir.path().join("watch.err");
    let mut cmd = f.std_cmd();
    let child = cmd
        .env("TODOIST_API_TOKEN", TOKEN)
        .args(["--json", "watch", "--no-index", "--debounce", "50"])
        .stdout(Stdio::from(std::fs::File::create(&out).expect("out")))
        .stderr(Stdio::from(std::fs::File::create(&err).expect("err")))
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
}

fn failures(f: &VaultFixture) -> u64 {
    std::fs::read_to_string(f.vault.join(".shards/todoist/status.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Json>(&raw).ok())
        .and_then(|status| status["consecutive_failures"].as_u64())
        .unwrap_or(0)
}

/// The delay left until the watcher's persisted `next_due`, from the same `status.json` snapshot
/// that reports a failure count. `next_due` is the schedule the watcher wrote (`ended + step`), so
/// the remaining delay is the backoff step minus only the observation lag — unlike the poller's
/// wall-clock gap between two counts, which a stall on one observation can compress below any
/// fixed floor. Zero when nothing is scheduled or the stamp cannot be read.
fn next_due_remaining(status: &Json) -> Duration {
    status["next_due"]
        .as_str()
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|at| at.with_timezone(&chrono::Utc) - chrono::Utc::now())
        .and_then(|left| left.to_std().ok())
        .unwrap_or(Duration::ZERO)
}

// --------------------------------------------------------------------------------------------
// the seeded vault
// --------------------------------------------------------------------------------------------

struct Seed {
    fake: FakeTodoist,
    f: VaultFixture,
    /// Vault id by Todoist id.
    ids: BTreeMap<String, String>,
    local_only: String,
}

impl Seed {
    fn id(&self, todoist_id: &str) -> String {
        self.ids[todoist_id].clone()
    }
}

fn open_task(id: &str, content: &str, project_id: &str) -> Json {
    json!({"id": id, "content": content, "project_id": project_id, "priority": 2})
}

/// Work is on the push allow-list, Home is pull-only. 101 title/priority/due edits and a
/// remote conflict, 102 ticked, 103 recurring and ticked, 104 deleted, 105 finished, 106 in the
/// pull-only project, 107 and 108 for the damaged-file phase.
fn seeded() -> Seed {
    let fake = FakeTodoist::new();
    {
        let mut state = fake.state();
        state.simulate = true;
        state.projects = vec![project("p1", "Work"), project("p2", "Home")];
        let mut recurring = open_task("103", "Water plants", "p1");
        recurring["due"] =
            json!({"date": "2026-11-30", "string": "every day", "is_recurring": true});
        state.tasks = vec![
            open_task("101", "Ship it", "p1"),
            open_task("102", "Tick me", "p1"),
            recurring,
            open_task("104", "Delete me", "p1"),
            open_task("105", "Finish me", "p1"),
            open_task("106", "Home chore", "p2"),
            open_task("107", "Truncate me", "p1"),
            open_task("108", "Unreadable me", "p1"),
        ];
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], 8, "{report}");
    let mut ids = BTreeMap::new();
    for row in report["pulled"]["tasks"].as_array().expect("rows") {
        ids.insert(
            row["todoist_id"].as_str().expect("tid").to_string(),
            row["vault_id"].as_str().expect("vid").to_string(),
        );
    }
    let local_only = shards(&f, &["task", "new", "Local only"])
        .trim()
        .to_string();
    assert!(local_only.starts_with("t-"), "{local_only}");
    assert!(
        fake.state().posts.is_empty(),
        "the first sync posts nothing"
    );
    Seed {
        fake,
        f,
        ids,
        local_only,
    }
}

// --------------------------------------------------------------------------------------------
// the scenario
// --------------------------------------------------------------------------------------------

#[test]
fn a_week_offline_loses_nothing_and_reconnects_with_every_edit_delivered_once() {
    let seed = seeded();
    let (fake, f) = (&seed.fake, &seed.f);
    let (id101, id102, id103) = (seed.id("101"), seed.id("102"), seed.id("103"));
    let (id104, id105, id106) = (seed.id("104"), seed.id("105"), seed.id("106"));
    let (id107, id108) = (seed.id("107"), seed.id("108"));

    // ---- Phase A: Todoist is down while the owner keeps working ---------------------------------
    fake.state().status = Some(500);

    // create, edit, tick, finish, delete, and a body edit in the pull-only project
    let created = shards(f, &["task", "new", "Written on the train"])
        .trim()
        .to_string();
    shards(
        f,
        &[
            "task",
            "update",
            &id101,
            "--title",
            "Ship it today",
            "--priority",
            "high",
            "--due",
            "2026-12-24",
        ],
    );
    tick_in_editor(f, &id102, "Tick me");
    tick_in_editor(f, &id103, "Water plants");
    shards(f, &["task", "finish", &id105]);
    shards(f, &["task", "delete", &id104, "--force"]);
    shards(f, &["task", "append", &id106, "A note taken offline"]);
    // Settle local editor writes through the daemon before comparing vault bytes across
    // remote sync failures. This gives the snapshot a boundary independent of event delivery.
    shards(f, &["watch", "--once", "--no-index"]);
    for id in [&id102, &id103] {
        assert_eq!(task_file(f, id), format!("tasks/done/{id}.md"));
    }
    // Todoist moves one of the same fields meanwhile (a real conflict on 101's title).
    {
        let mut state = fake.state();
        state.tasks[0]["content"] = json!("Ship it (remote)");
        state.tasks[0]["updated_at"] = json!("2026-11-30T08:00:00Z");
    }
    let local_only_before = f.read(&task_file(f, &seed.local_only));
    let created_before = f.read(&task_file(f, &created));
    let offline = tree(f);
    let bases: Vec<String> = offline
        .keys()
        .filter(|path| path.starts_with(".shards/todoist/") && path.ends_with(".json"))
        .cloned()
        .collect();
    assert!(
        bases.len() >= 8,
        "one base per linked task is in the byte comparison: {bases:?}"
    );

    // A1: the server answers 500, three times in a row through the CLI.
    for round in 1..=3u64 {
        failing_sync(f);
        assert_tree_eq(
            &offline,
            &tree(f),
            &format!("failed sync {round} (HTTP 500)"),
        );
        let now = status(f);
        assert_eq!(now["state"], "error", "{now}");
        assert_eq!(now["consecutive_failures"], round, "{now}");
        assert!(
            now["last_error"]
                .as_str()
                .is_some_and(|e| e.contains("HTTP 500")),
            "{now}"
        );
        assert!(
            now["last_ok"].is_string(),
            "the first sync's success is remembered: {now}"
        );
        assert!(
            !lock_path(f).exists(),
            "the lock is released after a failure"
        );
    }
    assert!(fake.state().posts.is_empty(), "nothing was sent while down");

    // A2: the connection is refused (nothing listens).
    let live_url = fake.base_url();
    let dead_url = closed_port_url();
    set_base_url(f, &live_url, &dead_url);
    let requests_before = fake.state().requests.len();
    failing_sync(f);
    assert_eq!(
        fake.state().requests.len(),
        requests_before,
        "no request reached the fake"
    );
    assert_tree_eq(&offline, &tree(f), "failed sync 4 (connection refused)");
    assert_eq!(status(f)["consecutive_failures"], 4);
    assert!(!lock_path(f).exists());
    set_base_url(f, &dead_url, &live_url);

    // A3: another sync holds the lock: Busy, which is not a failure and touches nothing.
    std::fs::write(lock_path(f), format!("{}\n", std::process::id())).expect("hold the lock");
    let busy = sync_raw(f, &[]);
    assert_eq!(busy.status.code(), Some(4), "{}", text(&busy.stderr));
    assert!(
        text(&busy.stderr).contains("busy"),
        "{}",
        text(&busy.stderr)
    );
    assert_eq!(failures(f), 4, "busy is not a failure");
    assert_eq!(status(f)["state"], "error", "busy rewrites nothing");
    assert_tree_eq(&offline, &tree(f), "busy sync");
    std::fs::remove_file(lock_path(f)).expect("release the lock");

    // A4: a short watch run keeps failing, never dies, and backs off 30, 60, 120 schedule seconds.
    // Assert the schedule the watcher persisted (`next_due`) instead of the poller's wall-clock
    // gaps between counts: a stall of the poll thread around one observation alone can compress a
    // correct 1200 ms step below any fixed floor. The remaining delay to `next_due` is the
    // schedule itself, immune to that observation lag.
    let before_watch = failures(f);
    let mut watcher = spawn_watch(f);
    let mut steps: Vec<Duration> = Vec::new();
    wait_for("four watch failures", || {
        let status = status(f);
        let count = status["consecutive_failures"].as_u64().unwrap_or(0);
        while (steps.len() as u64) < count.saturating_sub(before_watch) {
            steps.push(next_due_remaining(&status));
        }
        steps.len() >= 4
    });
    // 30, 60, 120 schedule seconds scaled by the unit (10 ms) are 300, 600, 1200 ms. The poller
    // observes each deadline a little late, so allow half a step and require it to grow.
    for (i, step_ms) in [300u64, 600, 1200].iter().enumerate() {
        assert!(
            steps[i] >= Duration::from_millis(step_ms / 2),
            "{} s backoff ({} ms scaled): {steps:?}",
            [30, 60, 120][i],
            step_ms
        );
    }
    assert!(
        steps[1] > steps[0] && steps[2] > steps[1],
        "the backoff grows from step to step: {steps:?}"
    );
    assert!(watcher.alive(), "a failed sync never ends the loop");
    // The event follows the status write by a hair: wait for the fourth one.
    let error_events = |w: &Watcher| {
        w.events()
            .iter()
            .filter(|e| e["event"] == "todoist" && e["outcome"] == "error")
            .count()
    };
    wait_for("four error events", || error_events(&watcher) >= 4);
    assert!(
        !watcher
            .events()
            .iter()
            .any(|e| e["event"] == "todoist" && e["outcome"] == "busy"),
        "the lock was free"
    );
    let noise = watcher.stderr();
    assert!(
        !noise.contains(TOKEN) && !noise.contains("panicked"),
        "{noise}"
    );
    drop(watcher);
    assert_tree_eq(&offline, &tree(f), "the watch loop while Todoist was down");
    assert_eq!(f.read(&task_file(f, &seed.local_only)), local_only_before);
    assert_eq!(f.read(&task_file(f, &created)), created_before);
    assert!(fake.state().posts.is_empty(), "still nothing sent");

    // ---- Phase B: Todoist is back; one sync delivers everything --------------------------------
    fake.state().status = None;
    let report = sync_json(f);
    assert!(
        report["failed"].as_array().expect("failed").is_empty(),
        "{report}"
    );
    let after = status(f);
    assert_eq!(after["state"], "idle", "{after}");
    assert_eq!(after["consecutive_failures"], 0, "{after}");
    assert!(after["last_error"].is_null(), "{after}");
    assert_eq!(after["source"], "cli");
    assert!(
        !lock_path(f).exists(),
        "a dead watcher's lock, if any, was reclaimed"
    );

    // every local edit went out exactly once
    let (update101, ticked) = ("/api/v1/tasks/101", "/close");
    assert_eq!(posts(fake, update101), 1, "{:?}", post_log(fake));
    let sent: Json = {
        let state = fake.state();
        let (_, body) = state
            .posts
            .iter()
            .find(|(p, _)| p == update101)
            .expect("update 101");
        serde_json::from_str(body).expect("body")
    };
    assert_eq!(sent["priority"], 3, "high is API priority 3: {sent}");
    assert_eq!(sent["due_date"], "2026-12-24", "{sent}");
    assert!(
        sent.get("content").is_none(),
        "the conflicting title is not pushed: {sent}"
    );
    for todoist_id in ["102", "103", "104", "105"] {
        assert_eq!(
            posts(fake, &format!("/api/v1/tasks/{todoist_id}{ticked}")),
            1,
            "one close for {todoist_id}: {:?}",
            post_log(fake)
        );
    }
    assert_eq!(posts(fake, ticked), 4, "{:?}", post_log(fake));
    // `task finish` also appends an Outcome section to the body: that edit is pushed once too.
    assert_eq!(posts(fake, "/api/v1/tasks/105"), 1, "{:?}", post_log(fake));
    assert!(
        post_log(fake)
            .iter()
            .any(|(path, body)| path == "/api/v1/tasks/105" && body.contains("Outcome")),
        "{:?}",
        post_log(fake)
    );
    assert_eq!(
        post_log(fake).len(),
        6,
        "two updates and four closes, nothing else: {:?}",
        post_log(fake)
    );
    // no create for the local-only tasks, no write for the pull-only project
    assert_eq!(posts(fake, "/api/v1/tasks"), 0);
    assert_eq!(posts(fake, "/api/v1/tasks/106"), 0);
    assert_eq!(posts(fake, "/api/v1/tasks/106/close"), 0);

    // the recurring tick: one completion, one next occurrence (Todoist owns it)
    assert_eq!(
        fake.state()
            .completions
            .iter()
            .filter(|id| *id == "103")
            .count(),
        1
    );
    assert_eq!(
        fake.state()
            .tasks
            .iter()
            .find(|t| t["id"] == "103")
            .expect("103")["due"]["date"],
        "2026-12-01"
    );

    // the conflict: Todoist's title wins, the local copy is kept
    let live101 = f.read(&task_file(f, &id101));
    assert!(live101.contains("Ship it (remote)"), "{live101}");
    assert!(!live101.contains("Ship it today"), "{live101}");
    assert!(
        live101.contains("priority: high") && live101.contains("due: 2026-12-24"),
        "{live101}"
    );
    let copies: Vec<String> = f
        .files()
        .into_iter()
        .filter(|p| p.contains(".conflicts/") && p.contains(&id101))
        .collect();
    assert_eq!(copies.len(), 1, "{:?}", f.files());
    assert!(f.read(&copies[0]).contains("Ship it today"));
    assert_eq!(report["conflicts"], 1, "{report}");

    // the delete: closed remotely once, in the Trash, tombstoned, base gone
    assert!(
        trash_files(f).iter().any(|p| p.contains(&id104)),
        "{:?}",
        trash_files(f)
    );
    let in_trash = trash_files(f)
        .into_iter()
        .find(|p| p.contains(&id104))
        .expect("trashed");
    assert!(
        f.read(&in_trash).contains("Delete me"),
        "the Trash copy is the whole file"
    );
    assert!(f.vault.join(".shards/todoist/deleted/104.json").is_file());
    assert!(!f.vault.join(".shards/todoist/104.json").exists());
    assert!(
        report["removed"].to_string().contains("closed_remote"),
        "{report}"
    );

    // the pull-only edit stays local, untouched
    assert!(f
        .read(&task_file(f, &id106))
        .contains("A note taken offline"));
    // the local-only tasks are untouched and unlinked
    assert_eq!(f.read(&task_file(f, &seed.local_only)), local_only_before);
    assert_eq!(f.read(&task_file(f, &created)), created_before);
    assert!(!local_only_before.contains("todoist_id"));

    // Todoist's recurrence reaches the file on the next pull; nothing is sent again
    let posts_after_first = fake.state().posts.len();
    let second = sync_json(f);
    assert_eq!(
        fake.state().posts.len(),
        posts_after_first,
        "no second close or update: {second}"
    );
    assert_eq!(second["pushed"], 0, "{second}");
    let live103 = f.read(&task_file(f, &id103));
    assert!(
        live103.contains("due: 2026-12-01") && live103.contains("status: open"),
        "{live103}"
    );
    assert_eq!(
        fake.state()
            .completions
            .iter()
            .filter(|id| *id == "103")
            .count(),
        1,
        "no double recurrence"
    );
    // the finished, ticked and deleted tasks were not re-created by the pull
    for id in [&id102, &id105] {
        assert!(task_file(f, id).contains("/done/"), "{}", task_file(f, id));
    }
    assert!(
        !f.files().iter().any(|p| p.starts_with("tasks/")
            && !p.contains(".conflicts/")
            && f.read(p).contains("Delete me")),
        "the deleted task came back: {:?}",
        f.files()
    );

    // idempotent: a third sync writes nothing on either side
    let settled = tree(f);
    let posts_n = fake.state().posts.len();
    let requests_n = fake.state().requests.len();
    let third = sync_json(f);
    assert_eq!(third["pushed"], 0, "{third}");
    assert_eq!(third["conflicts"], 0, "{third}");
    assert_eq!(third["pulled"]["counts"]["created"], 0, "{third}");
    assert_eq!(fake.state().posts.len(), posts_n, "no write to Todoist");
    assert!(fake.state().requests.len() > requests_n, "it did read");
    assert_tree_eq(&settled, &tree(f), "an idempotent third sync");

    // ---- Phase C: a damaged task file never closes or deletes anything remotely ----------------
    // One damage at a time: a truncated file "may hold" any link, so it would mask the other.
    let posts_c = fake.state().posts.len();
    for (todoist_id, vault_id, damage) in
        [("107", &id107, "truncated"), ("108", &id108, "chmod 000")]
    {
        let file = task_file(f, vault_id);
        let path = f.vault.join(&file);
        let whole = f.read(&file);
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
        let damaged_text = if damage == "truncated" {
            let cut = whole[..whole.find("title:").expect("title key") + 3].to_string();
            std::fs::write(&path, &cut).expect("truncate");
            Some(cut)
        } else {
            set_mode(&path, 0o000);
            assert!(
                std::fs::read(&path).is_err(),
                "the file must be unreadable (not run as root)"
            );
            None
        };
        for round in 0..2 {
            let report = sync_json(f);
            let why = format!("{damage}, round {round}");
            assert_eq!(
                fake.state().posts.len(),
                posts_c,
                "{why}: no close, no update"
            );
            assert!(
                report["unreadable"].to_string().contains(&file),
                "{why}: {report}"
            );
            assert!(
                report["removed"].as_array().expect("removed").is_empty(),
                "{why}: {report}"
            );
            assert_eq!(
                report["pulled"]["counts"]["created"], 0,
                "{why}: no duplicate: {report}"
            );
            assert!(
                f.vault
                    .join(format!(".shards/todoist/{todoist_id}.json"))
                    .is_file(),
                "{why}: the link is kept"
            );
            assert!(
                !f.vault
                    .join(format!(".shards/todoist/deleted/{todoist_id}.json"))
                    .exists(),
                "{why}: no tombstone"
            );
            assert!(
                trash_files(f).iter().all(|p| !p.contains(vault_id)),
                "{why}: not trashed"
            );
            if let Some(cut) = &damaged_text {
                assert_eq!(&std::fs::read_to_string(&path).expect("file"), cut, "{why}");
            }
        }
        // restore: the next sync recovers and writes nothing at all
        if damaged_text.is_some() {
            std::fs::write(&path, &whole).expect("restore text");
        }
        set_mode(&path, mode & 0o777);
        let recovered = sync_json(f);
        assert!(
            recovered["unreadable"]
                .as_array()
                .expect("unreadable")
                .is_empty(),
            "{damage}: {recovered}"
        );
        assert_eq!(
            fake.state().posts.len(),
            posts_c,
            "{damage}: recovery sends nothing"
        );
        assert_tree_eq(
            &settled,
            &tree(f),
            &format!("after the {damage} file was restored"),
        );
    }
}

fn set_mode(path: &std::path::Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

// --------------------------------------------------------------------------------------------
// Phase D: the mass-close guard
// --------------------------------------------------------------------------------------------

fn seeded_many(n: usize) -> (FakeTodoist, VaultFixture, Vec<String>) {
    let fake = FakeTodoist::new();
    {
        let mut state = fake.state();
        state.simulate = true;
        state.projects = vec![project("p1", "Work")];
        state.tasks = (0..n)
            .map(|i| open_task(&format!("{}", 301 + i), &format!("Task number {i}"), "p1"))
            .collect();
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], n, "{report}");
    let ids = report["pulled"]["tasks"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["vault_id"].as_str().expect("vid").to_string())
        .collect();
    (fake, f, ids)
}

#[test]
fn a_vanished_tasks_folder_closes_nothing_but_empty_folders_close_up_to_the_cap() {
    // Both folders gone (an unmounted or not yet synced vault): the guard holds, nothing is sent.
    let (fake, f, _) = seeded_many(12);
    std::fs::remove_dir_all(f.vault.join("tasks")).expect("remove tasks");
    let refused = sync_raw(&f, &["--json"]);
    assert!(!refused.status.success());
    assert!(format!("{}{}", text(&refused.stdout), text(&refused.stderr)).contains("rebind"));
    assert!(post_log(&fake).is_empty());
    shards(&f, &["daemon", "stop"]);
    let report = sync_json(&f);
    let sent = post_log(&fake);
    assert!(sent.is_empty(), "{sent:?}");
    assert!(
        report["notes"]
            .to_string()
            .contains("local deletions not processed"),
        "{report}"
    );

    // Both folders present but empty, with links existing: this is NOT guarded. Every link reads
    // as a local delete and the per-run cap of 10 is the only bound. KNOWN GAP (reported, not
    // widened): ten tasks are closed in Todoist from an empty folder. A close is reversible in
    // Todoist, and the rest wait for the next run.
    let (fake, f, ids) = seeded_many(12);
    for id in &ids {
        std::fs::remove_file(f.vault.join(task_file(&f, id))).expect("remove task file");
    }
    assert!(f.vault.join("tasks/open").is_dir());
    let first = sync_json(&f);
    assert_eq!(
        posts(&fake, "/close"),
        10,
        "the cap bounds the damage: {first}"
    );
    assert!(
        first["notes"]
            .to_string()
            .contains("cap reached, 2 pending"),
        "{first}"
    );
    let second = sync_json(&f);
    assert_eq!(
        posts(&fake, "/close"),
        12,
        "the rest follow next run: {second}"
    );
    assert_eq!(
        second["pulled"]["counts"]["created"], 0,
        "nothing is re-created: {second}"
    );
}
