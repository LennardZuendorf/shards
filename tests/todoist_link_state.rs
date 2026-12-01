//! `source` and `sync_state`: the two derived, read-only fields the desktop task rows carry.
//!
//! Linked tasks are built straight from vault files and base snapshots, so no test touches a
//! token, a keychain or the network.

mod common;

use std::collections::HashSet;
use std::path::PathBuf;

use common::VaultFixture;
use serde_json::{json, Value as Json};
use shards::config::load_config;
use shards::mcp::tools::Server;
use shards::todoist::linkstate::{annotate, Stats};
use shards::todoist::model::Snapshot;
use shards::todoist::store::snapshot_at;

const TOKEN_SENTINEL: &str = "sentinel-link-state-token-91c2";

fn fixture(allow: &str) -> VaultFixture {
    VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n\
         [todoist]\nprojects = {allow}\ntoken_env = \"SHARDS_LINK_TEST_NO_SUCH_TOKEN\"\n"
    ))
}

fn new_task(f: &VaultFixture, title: &str) -> String {
    let out = f
        .cmd()
        .args(["--quiet", "task", "new", title])
        .output()
        .expect("task new");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn task_file(f: &VaultFixture, id: &str) -> PathBuf {
    let rel = f
        .files()
        .into_iter()
        .find(|p| p.ends_with(&format!("{id}.md")) && !p.contains(".conflicts"))
        .unwrap_or_else(|| panic!("no file for {id}: {:?}", f.files()));
    f.vault.join(rel)
}

/// Add the link keys to the task file, the way a pull writes them.
fn link(f: &VaultFixture, id: &str, todoist_id: &str, project: &str) {
    let path = task_file(f, id);
    let text = std::fs::read_to_string(&path).expect("read task");
    let (head, rest) = text.split_once("\n---\n").expect("closed frontmatter");
    let linked = format!(
        "{head}\ntodoist_id: \"{todoist_id}\"\ntodoist_project: \"{project}\"\n---\n{rest}"
    );
    std::fs::write(&path, linked).expect("write task");
}

fn snapshot(f: &VaultFixture, id: &str) -> Snapshot {
    let cfg = load_config(Some(&f.config), None).expect("config");
    snapshot_at(&cfg, &task_file(f, id)).expect("snapshot")
}

fn base_path(f: &VaultFixture, todoist_id: &str) -> PathBuf {
    f.vault
        .join(".shards")
        .join("todoist")
        .join(format!("{todoist_id}.json"))
}

fn write_base_of(f: &VaultFixture, todoist_id: &str, snapshot: &Snapshot) {
    let path = base_path(f, todoist_id);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    let base = json!({ "snapshot": snapshot, "recur": null, "remote_updated": null });
    std::fs::write(path, base.to_string()).expect("write base");
}

/// A linked task whose base equals what the file says now: the state right after a sync.
fn linked_synced(f: &VaultFixture, title: &str, todoist_id: &str, project: &str) -> String {
    let id = new_task(f, title);
    link(f, &id, todoist_id, project);
    write_base_of(f, todoist_id, &snapshot(f, &id));
    id
}

fn edit_title(f: &VaultFixture, id: &str, title: &str) {
    let out = f
        .cmd()
        .args(["--quiet", "task", "update", id, "--title", title])
        .output()
        .expect("task update");
    assert!(out.status.success(), "{out:?}");
}

fn add_conflict_copy(f: &VaultFixture, id: &str, stamp: &str) {
    f.write(
        &format!("tasks/.conflicts/{id}.{stamp}.md"),
        "---\nid: x\n---\nlocal copy\n",
    );
}

/// The task rows the way `shards_task_list` returns them: one JSON object per task, with `path`.
fn rows(f: &VaultFixture) -> Json {
    let server = Server::new(Some(f.config.clone()), None);
    let out = server
        .call("shards_task_list", &json!({ "limit": -1 }))
        .expect("shards_task_list");
    assert!(out.list, "a list tool answers rows");
    out.value
}

fn annotated(f: &VaultFixture) -> (Vec<Json>, Stats) {
    let mut value = rows(f);
    let cfg = load_config(Some(&f.config), None).expect("config");
    let stats = annotate(&cfg, &mut value);
    (value.as_array().expect("array").clone(), stats)
}

fn row_of<'a>(rows: &'a [Json], id: &str) -> &'a Json {
    rows.iter()
        .find(|r| r["id"] == json!(id))
        .unwrap_or_else(|| panic!("no row {id}: {rows:?}"))
}

#[test]
fn a_task_with_no_todoist_id_is_local_with_a_null_sync_state() {
    let f = fixture(r#"["Work"]"#);
    let id = new_task(&f, "Plain");
    let (rows, stats) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "local", "{row}");
    assert!(row["sync_state"].is_null(), "{row}");
    assert!(
        row.get("sync_state").is_some(),
        "the key is present, as null: {row}"
    );
    assert_eq!(
        stats,
        Stats::default(),
        "a vault with no link reads nothing extra"
    );
}

#[test]
fn a_linked_task_in_an_allow_listed_project_is_two_way_and_synced() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "todoist", "{row}");
    assert_eq!(row["sync_state"], "synced", "{row}");
}

#[test]
fn a_local_edit_of_a_two_way_task_is_pending() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    edit_title(&f, &id, "Ship it now");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "todoist", "{row}");
    assert_eq!(row["sync_state"], "pending", "{row}");
}

#[test]
fn a_linked_task_outside_the_allow_list_is_read_only_and_synced() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Read me", "102", "Someday");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "todoist_readonly", "{row}");
    assert_eq!(row["sync_state"], "synced", "{row}");
}

#[test]
fn a_local_edit_of_a_pull_only_task_is_diverged_never_pending() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Read me", "102", "Someday");
    edit_title(&f, &id, "Read me, edited");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "todoist_readonly", "{row}");
    assert_eq!(row["sync_state"], "diverged", "{row}");
}

#[test]
fn with_no_todoist_section_every_linked_task_is_read_only() {
    let f = VaultFixture::new();
    let id = linked_synced(&f, "Ship it", "101", "Work");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "todoist_readonly", "{row}");
    assert_eq!(row["sync_state"], "synced", "{row}");
}

#[test]
fn a_conflict_copy_makes_the_task_conflict_for_both_sources() {
    let f = fixture(r#"["Work"]"#);
    let two_way = linked_synced(&f, "Two way", "101", "Work");
    let pull_only = linked_synced(&f, "Pull only", "102", "Someday");
    let other = linked_synced(&f, "No copy", "103", "Work");
    add_conflict_copy(&f, &two_way, "2026-11-29T10-00-00Z");
    add_conflict_copy(&f, &pull_only, "2026-11-29T10-00-00Z");
    let (rows, _) = annotated(&f);
    assert_eq!(row_of(&rows, &two_way)["sync_state"], "conflict");
    assert_eq!(row_of(&rows, &two_way)["source"], "todoist");
    assert_eq!(row_of(&rows, &pull_only)["sync_state"], "conflict");
    assert_eq!(row_of(&rows, &pull_only)["source"], "todoist_readonly");
    assert_eq!(row_of(&rows, &other)["sync_state"], "synced");
}

#[test]
fn a_conflict_copy_of_a_local_task_leaves_it_local_with_a_null_state() {
    let f = fixture(r#"["Work"]"#);
    let id = new_task(&f, "Plain");
    add_conflict_copy(&f, &id, "2026-11-29T10-00-00Z");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "local", "{row}");
    assert!(row["sync_state"].is_null(), "{row}");
}

#[test]
fn a_conflict_copy_matches_the_whole_id_not_a_prefix_of_it() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    // `t-ab` must not claim `t-abc.<stamp>.md`.
    f.write(
        &format!("tasks/.conflicts/{id}x.2026-11-29T10-00-00Z.md"),
        "---\nid: x\n---\n",
    );
    f.write("tasks/.conflicts/README.md", "not a copy\n");
    let (rows, _) = annotated(&f);
    assert_eq!(row_of(&rows, &id)["sync_state"], "synced");
}

#[test]
fn a_missing_base_is_unknown_never_a_panic() {
    let f = fixture(r#"["Work"]"#);
    let id = new_task(&f, "Linked, never synced");
    link(&f, &id, "104", "Work");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["source"], "todoist", "{row}");
    assert_eq!(row["sync_state"], "unknown", "{row}");
}

#[test]
fn a_corrupt_base_is_unknown_and_never_echoed() {
    let f = fixture(r#"["Work"]"#);
    let id = new_task(&f, "Linked, corrupt base");
    link(&f, &id, "105", "Work");
    std::fs::create_dir_all(base_path(&f, "105").parent().expect("parent")).expect("dir");
    std::fs::write(
        base_path(&f, "105"),
        format!("{{ truncated {TOKEN_SENTINEL}"),
    )
    .expect("base");
    let (rows, _) = annotated(&f);
    let row = row_of(&rows, &id);
    assert_eq!(row["sync_state"], "unknown", "{row}");
    assert!(
        !serde_json::to_string(&rows)
            .expect("json")
            .contains(TOKEN_SENTINEL),
        "no error text from the base reaches a row"
    );
}

#[test]
fn an_unsafe_todoist_id_is_unknown_and_reads_no_file_outside_the_base_folder() {
    let f = fixture(r#"["Work"]"#);
    let id = new_task(&f, "Linked, hostile id");
    link(&f, &id, "../../secret", "Work");
    let (rows, _) = annotated(&f);
    assert_eq!(row_of(&rows, &id)["sync_state"], "unknown");
}

#[test]
fn an_unreadable_task_file_is_unknown() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    let mut value = rows(&f);
    let path = task_file(&f, &id);
    std::fs::write(&path, "---\nid: [truncated").expect("truncate");
    let cfg = load_config(Some(&f.config), None).expect("config");
    annotate(&cfg, &mut value);
    let row = value
        .as_array()
        .expect("array")
        .iter()
        .find(|r| r["id"] == json!(id))
        .expect("row")
        .clone();
    assert_eq!(row["sync_state"], "unknown", "{row}");
}

#[test]
fn a_single_task_object_is_annotated_like_a_row() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    let (rows, _) = annotated(&f);
    let mut one = row_of(&rows, &id).clone();
    one.as_object_mut().expect("object").remove("source");
    one.as_object_mut().expect("object").remove("sync_state");
    let cfg = load_config(Some(&f.config), None).expect("config");
    annotate(&cfg, &mut one);
    assert_eq!(one["source"], "todoist");
    assert_eq!(one["sync_state"], "synced");
}

#[test]
fn annotating_twice_gives_the_same_rows() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    let (mut rows, _) = annotated(&f);
    let before = rows.clone();
    let cfg = load_config(Some(&f.config), None).expect("config");
    let mut as_json = Json::Array(std::mem::take(&mut rows));
    annotate(&cfg, &mut as_json);
    assert_eq!(as_json, Json::Array(before));
    assert_eq!(
        row_of(as_json.as_array().expect("array"), &id)["source"],
        "todoist"
    );
}

#[test]
fn listing_many_tasks_lists_conflicts_once_and_reads_one_base_per_linked_task() {
    let f = fixture(r#"["Work"]"#);
    let mut linked: Vec<String> = Vec::new();
    for n in 0..12 {
        linked.push(linked_synced(
            &f,
            &format!("Linked {n}"),
            &format!("2{n:02}"),
            "Work",
        ));
    }
    for n in 0..8 {
        new_task(&f, &format!("Local {n}"));
    }
    // Many conflict copies for ids that match no listed task, plus one that does.
    for n in 0..300 {
        add_conflict_copy(&f, &format!("t-gone{n:04}"), "2026-11-29T10-00-00Z");
    }
    add_conflict_copy(&f, &linked[3], "2026-11-29T10-00-00Z");

    let (rows, stats) = annotated(&f);
    assert_eq!(stats.linked, 12);
    assert_eq!(
        stats.conflict_listings, 1,
        "one directory listing per call: {stats:?}"
    );
    // The one task with a conflict copy needs neither read: 11 of the 12 are compared.
    assert_eq!(
        stats.base_reads, 11,
        "one base read per compared task: {stats:?}"
    );
    assert_eq!(
        stats.task_reads, 11,
        "one file read per compared task: {stats:?}"
    );
    let conflicts: HashSet<&str> = rows
        .iter()
        .filter(|r| r["sync_state"] == "conflict")
        .map(|r| r["id"].as_str().expect("id"))
        .collect();
    assert_eq!(conflicts, HashSet::from([linked[3].as_str()]));
}

#[test]
fn a_linked_conflict_costs_no_base_or_task_read() {
    let f = fixture(r#"["Work"]"#);
    let id = linked_synced(&f, "Ship it", "101", "Work");
    add_conflict_copy(&f, &id, "2026-11-29T10-00-00Z");
    let (_, stats) = annotated(&f);
    assert_eq!(stats.base_reads, 0, "{stats:?}");
    assert_eq!(stats.task_reads, 0, "{stats:?}");
}
