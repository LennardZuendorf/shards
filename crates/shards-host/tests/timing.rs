//! Host call budgets on a 5k-task vault (docs/spec/tech/architecture/tech-performance-budgets.md).
//! Budgets describe the shipped build, so a debug run skips them; the e2e check runs this with
//! `--release`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use shards_host::Host;

const TASKS: usize = 5_000;
const NOTES: usize = 2_000;
const RUNS: usize = 50;

/// Regression ceilings for p95, not the targets: the spec's targets (list 50 ms, write 25 ms) are
/// not met yet. Measured 2026-12-27 on 4 vCPUs: list 294 ms, get 170 ms, write 177 ms. Each
/// ceiling is about three times that, so a shared runner passes and a new full scan does not.
const LIST_BUDGET: Duration = Duration::from_millis(900);
const GET_BUDGET: Duration = Duration::from_millis(500);
const WRITE_BUDGET: Duration = Duration::from_millis(500);

fn call(host: &Host, tool: &str, args: Value) -> Value {
    match host.call(tool, &args) {
        Ok(v) => v["value"].clone(),
        Err(e) => panic!("{tool} failed: {e:?}"),
    }
}

/// Copies of one file the core wrote itself, each under its own id.
fn clone_file(source: &Path, id: &str, count: usize, prefix: &str) {
    let text = std::fs::read_to_string(source).unwrap();
    let dir = source.parent().unwrap();
    for i in 0..count {
        let copy = format!("{prefix}-{i:08x}");
        std::fs::write(dir.join(format!("{copy}.md")), text.replace(id, &copy)).unwrap();
    }
}

/// The one file under `dir` that declares `id`.
fn find(dir: &Path, id: &str) -> Option<PathBuf> {
    let declares = format!("id: {id}");
    std::fs::read_dir(dir).ok()?.find_map(|entry| {
        let path = entry.ok()?.path();
        if path.is_dir() {
            find(&path, id)
        } else {
            std::fs::read_to_string(&path)
                .is_ok_and(|text| text.lines().any(|line| line == declares))
                .then_some(path)
        }
    })
}

fn p95(mut run: impl FnMut(usize)) -> Duration {
    let mut took: Vec<Duration> = (0..RUNS)
        .map(|i| {
            let start = Instant::now();
            run(i);
            start.elapsed()
        })
        .collect();
    took.sort_unstable();
    took[RUNS * 95 / 100 - 1]
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the budgets hold for a release build")]
fn host_calls_stay_within_budget_on_a_5k_task_vault() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let cfg = dir.path().join("config.toml");
    std::fs::write(
        &cfg,
        format!(
            "[core]\nvault_path = \"{}\"\nagent = \"lennard\"\nme = \"lennard\"\n\n[tasks]\ncollections = [\"lennard\"]\n",
            root.display()
        ),
    )
    .unwrap();
    let host = Host::new(Some(cfg), Some(root.clone()));

    let id = |v: Value| v["id"].as_str().unwrap().to_string();
    let open = id(call(
        &host,
        "shards_task_new",
        json!({ "title": "Open", "body": "Some detail.", "due": "2026-10-20" }),
    ));
    let done = id(call(&host, "shards_task_new", json!({ "title": "Done" })));
    call(&host, "shards_task_finish", json!({ "task_id": done }));
    let note = id(call(
        &host,
        "shards_note_new",
        json!({ "title": "Note", "body": "Some text." }),
    ));
    // 60 % of the tasks are finished.
    let finished = TASKS * 6 / 10;
    clone_file(&find(&root, &open).unwrap(), &open, TASKS - finished, "t-a");
    clone_file(&find(&root, &done).unwrap(), &done, finished, "t-d");
    clone_file(&find(&root, &note).unwrap(), &note, NOTES, "n-a");

    let list = json!({ "status": "open,claimed,done,cancelled", "limit": TASKS + 10 });
    let rows = call(&host, "shards_task_list", list.clone());
    assert!(
        rows.as_array().unwrap().len() >= TASKS,
        "the fixture is not all listed"
    );

    let listed = p95(|_| {
        call(&host, "shards_task_list", list.clone());
    });
    let read = p95(|_| {
        call(&host, "shards_task_get", json!({ "id": open }));
    });
    let wrote = p95(|i| {
        let priority = if i % 2 == 0 { "high" } else { "low" };
        call(
            &host,
            "shards_task_update",
            json!({ "task_id": open, "priority": priority }),
        );
    });
    println!("p95: list {listed:?}, get {read:?}, write {wrote:?}");
    assert!(
        listed <= LIST_BUDGET,
        "shards_task_list p95 {listed:?} > {LIST_BUDGET:?}"
    );
    assert!(
        read <= GET_BUDGET,
        "shards_task_get p95 {read:?} > {GET_BUDGET:?}"
    );
    assert!(
        wrote <= WRITE_BUDGET,
        "shards_task_update p95 {wrote:?} > {WRITE_BUDGET:?}"
    );
}
