//! `shards todoist sync` (three-way merge, allow-listed push, conflict copies) through the real
//! binary against the shared local fake Todoist API.

mod common;

use common::todoist::{project, FakeTodoist, TOKEN};
use common::VaultFixture;
use serde_json::{json, Value as Json};

fn sync(f: &VaultFixture, args: &[&str]) -> (String, String, i32) {
    let output = f
        .cmd()
        .env("TODOIST_API_TOKEN", TOKEN)
        .env("SHARDS_TRASH", "vault")
        .args(["todoist", "sync"])
        .args(args)
        .output()
        .expect("run shards todoist sync");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

fn sync_json(f: &VaultFixture) -> Json {
    let (stdout, stderr, code) = sync(f, &["--json"]);
    assert_eq!(code, 0, "stderr={stderr} stdout={stdout}");
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("json: {e}\n{stdout}"))
}

fn task_path(f: &VaultFixture, id: &str) -> String {
    f.files()
        .into_iter()
        .find(|path| path.ends_with(&format!("{id}.md")) && !path.contains(".conflicts"))
        .unwrap_or_else(|| panic!("no file for {id}: {:?}", f.files()))
}

fn conflict_copies(f: &VaultFixture, id: &str) -> Vec<String> {
    f.files()
        .into_iter()
        .filter(|path| path.contains(".conflicts/") && path.contains(id))
        .collect()
}

fn base_path(f: &VaultFixture, todoist_id: &str) -> std::path::PathBuf {
    f.vault
        .join(".shards")
        .join("todoist")
        .join(format!("{todoist_id}.json"))
}

fn edit_title(f: &VaultFixture, id: &str, title: &str) {
    let output = f
        .cmd()
        .args(["--quiet", "task", "update", id, "--title", title])
        .output()
        .expect("task update");
    assert!(output.status.success(), "{output:?}");
}

/// Seed one Work task (101), run the first sync, and return the vault id.
fn seeded(fake: &FakeTodoist, projects: &str) -> (VaultFixture, String) {
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![json!({
            "id": "101",
            "content": "Ship it",
            "description": "the body",
            "project_id": "p1",
            "labels": ["x"],
            "priority": 3
        })];
    }
    let f = fake.fixture_with_projects(projects);
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], 1, "{report}");
    let id = report["pulled"]["tasks"][0]["vault_id"]
        .as_str()
        .expect("vault id")
        .to_string();
    assert!(
        fake.state().posts.is_empty(),
        "the first sync posts nothing"
    );
    (f, id)
}

#[test]
fn local_title_edit_is_pushed_for_an_allow_listed_project() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    edit_title(&f, &id, "Ship it now");

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    let state = fake.state();
    assert_eq!(state.posts.len(), 1, "{:?}", state.posts);
    assert_eq!(state.posts[0].0, "/api/v1/tasks/101");
    let body: Json = serde_json::from_str(&state.posts[0].1).expect("json body");
    assert_eq!(body["content"], "Ship it now");
    assert!(body.get("description").is_none(), "{body}");
}

#[test]
fn a_local_edit_in_an_unlisted_project_is_never_pushed() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Someday"]"#);
    edit_title(&f, &id, "Ship it now");

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 0, "{report}");
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
    let text = f.read(&task_path(&f, &id));
    assert!(
        text.contains("Ship it now"),
        "the local edit is kept: {text}"
    );
}

#[test]
fn same_field_conflict_keeps_remote_and_copies_local_to_conflicts() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    edit_title(&f, &id, "Local title");
    fake.state().tasks[0]["content"] = json!("Remote title");

    let report = sync_json(&f);
    assert_eq!(report["conflicts"], 1, "{report}");
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains("Remote title"), "{text}");
    assert!(!text.contains("Local title"), "{text}");
    let copies = conflict_copies(&f, &id);
    assert_eq!(copies.len(), 1, "{:?}", f.files());
    assert!(f.read(&copies[0]).contains("Local title"));
}

#[test]
fn a_failed_push_leaves_the_base_and_the_retry_pushes_once() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let base_before = std::fs::read_to_string(base_path(&f, "101")).expect("base after first sync");
    edit_title(&f, &id, "Ship it now");

    fake.state().fail_posts = 1;
    let report = sync_json(&f);
    assert_eq!(report["pushed"], 0, "{report}");
    assert_eq!(
        report["failed"].as_array().map(Vec::len),
        Some(1),
        "{report}"
    );
    assert!(fake.state().posts.is_empty());
    assert_eq!(
        std::fs::read_to_string(base_path(&f, "101")).expect("base"),
        base_before,
        "a failed push must not move the base"
    );

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    assert_eq!(fake.state().posts.len(), 1, "{:?}", fake.state().posts);
    let base_after = std::fs::read_to_string(base_path(&f, "101")).expect("base");
    assert!(base_after.contains("Ship it now"), "{base_after}");
}

#[test]
fn a_second_sync_with_nothing_to_do_writes_nothing() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let file_before = std::fs::read(f.vault.join(&file)).expect("task file");
    let base_before = std::fs::read(base_path(&f, "101")).expect("base");

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 0);
    assert_eq!(report["conflicts"], 0);
    assert!(fake.state().posts.is_empty());
    assert_eq!(
        std::fs::read(f.vault.join(&file)).expect("file"),
        file_before
    );
    assert_eq!(
        std::fs::read(base_path(&f, "101")).expect("base"),
        base_before
    );
}

#[test]
fn dry_run_posts_nothing_and_writes_nothing() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    edit_title(&f, &id, "Ship it now");
    fake.state().tasks[0]["description"] = json!("remote body");
    let file = task_path(&f, &id);
    let file_before = std::fs::read(f.vault.join(&file)).expect("task file");
    let base_before = std::fs::read(base_path(&f, "101")).expect("base");
    let files_before = f.files();

    let (stdout, stderr, code) = sync(&f, &["--dry-run", "--json"]);
    assert_eq!(code, 0, "stderr={stderr}");
    let report: Json = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(report["dry_run"], true);
    assert_eq!(
        report["pushed"], 1,
        "the intended push is reported: {report}"
    );
    assert!(fake.state().posts.is_empty());
    assert_eq!(
        std::fs::read(f.vault.join(&file)).expect("file"),
        file_before
    );
    assert_eq!(
        std::fs::read(base_path(&f, "101")).expect("base"),
        base_before
    );
    assert_eq!(f.files(), files_before);
}

/// Every file under the vault's own Trash, which `SHARDS_TRASH=vault` pins for these tests.
fn trashed(f: &VaultFixture) -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&f.vault.join(".shards").join("trash"), &mut out);
    out
}

fn closes(fake: &FakeTodoist) -> Vec<String> {
    fake.state()
        .posts
        .iter()
        .filter(|(path, _)| path.ends_with("/close"))
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn a_task_deleted_in_todoist_is_trashed_not_unlinked() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let before = f.read(&file);
    fake.state().tasks.clear();

    // The first sync started this daemon with vault Trash. A later caller can refuse
    // this removal, preserving both the file and its link for the next sync.
    let refused = f
        .cmd()
        .env("TODOIST_API_TOKEN", TOKEN)
        .env("SHARDS_TRASH", "off")
        .args(["todoist", "sync", "--json"])
        .output()
        .expect("sync with deletion disabled");
    let refused: Json = serde_json::from_slice(&refused.stdout).expect("sync report");
    assert!(
        refused["failed"].to_string().contains("SHARDS_TRASH=off"),
        "{refused}"
    );
    assert_eq!(f.read(&file), before);
    assert!(base_path(&f, "101").exists());

    let report = sync_json(&f);
    assert!(
        !f.vault.join(&file).exists(),
        "the file must leave tasks/: {:?}",
        f.files()
    );
    let moved = trashed(&f);
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(std::fs::read_to_string(&moved[0]).expect("trashed"), before);
    assert!(
        report["removed"]
            .to_string()
            .contains(&*moved[0].to_string_lossy()),
        "the report names where it went: {report}"
    );
    assert_eq!(report["removed"][0]["action"], "trashed", "{report}");
    assert!(!base_path(&f, "101").exists(), "the link ended");
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
}

#[test]
fn a_task_completed_beyond_the_window_is_closed_not_trashed() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    {
        let mut state = fake.state();
        let mut gone = state.tasks.remove(0);
        gone["checked"] = json!(true);
        gone["is_completed"] = json!(true);
        gone["completed_at"] = json!("2026-01-01T00:00:00Z");
        state.hidden.push(gone);
    }

    let report = sync_json(&f);
    assert!(trashed(&f).is_empty(), "{:?}", trashed(&f));
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains("status: done"), "closed locally: {text}");
    assert!(task_path(&f, &id).contains("/done/"), "moved to done/");
    assert_eq!(report["removed"][0]["action"], "closed", "{report}");
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);

    // The next run knows it is terminal and asks nothing about it.
    let asked = fake.state().requests.len();
    let again = sync_json(&f);
    assert_eq!(
        again["removed"].as_array().map(Vec::len),
        Some(0),
        "{again}"
    );
    assert!(
        fake.state().requests[asked..]
            .iter()
            .all(|path| !path.ends_with("/tasks/101")),
        "{:?}",
        fake.state().requests
    );
}

#[test]
fn a_task_absent_from_the_lists_but_still_open_is_left_alone() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    {
        let mut state = fake.state();
        let still = state.tasks.remove(0);
        state.hidden.push(still);
    }

    let report = sync_json(&f);
    assert!(trashed(&f).is_empty());
    assert!(f.vault.join(task_path(&f, &id)).exists());
    assert_eq!(report["removed"][0]["action"], "kept", "{report}");
}

#[test]
fn a_locally_deleted_linked_task_is_closed_in_todoist() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let output = f
        .cmd()
        .env("SHARDS_TRASH", "vault")
        .args(["--quiet", "task", "delete", &id, "--force"])
        .output()
        .expect("task delete");
    assert!(output.status.success(), "{output:?}");

    let report = sync_json(&f);
    assert_eq!(closes(&fake), ["/api/v1/tasks/101/close"], "{report}");
    assert!(!base_path(&f, "101").exists(), "the link ended");
    assert_eq!(report["removed"][0]["action"], "closed_remote", "{report}");
    assert!(
        f.files()
            .iter()
            .all(|path| path.starts_with(".shards/") || !path.ends_with(&format!("{id}.md"))),
        "no copy came back: {:?}",
        f.files()
    );
}

#[test]
fn a_truncated_task_file_never_closes_or_deletes_remotely() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let full = std::fs::read_to_string(f.vault.join(&file)).expect("file");
    let cut = &full[..full.find("title:").expect("title key") + 3];
    std::fs::write(f.vault.join(&file), cut).expect("truncate");

    let report = sync_json(&f);
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
    assert_eq!(
        std::fs::read_to_string(f.vault.join(&file)).expect("file"),
        cut
    );
    assert!(trashed(&f).is_empty());
    assert!(base_path(&f, "101").exists(), "the link is kept");
    assert!(
        report["unreadable"].to_string().contains(&file),
        "listed as unreadable: {report}"
    );
    assert_eq!(
        f.files()
            .iter()
            .filter(|path| path.contains("/open/"))
            .count(),
        1,
        "no duplicate was created: {:?}",
        f.files()
    );
}

#[test]
fn a_task_moved_out_of_the_allow_list_stops_pushing_but_stays_local() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    edit_title(&f, &id, "Local edit");
    {
        let mut state = fake.state();
        state.projects.push(project("p2", "Other"));
        state.tasks[0]["project_id"] = json!("p2");
    }

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 0, "{report}");
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains("Local edit"), "{text}");
    assert!(trashed(&f).is_empty());
}

fn delete_locally(f: &VaultFixture, id: &str) {
    let output = f
        .cmd()
        .env("SHARDS_TRASH", "vault")
        .args(["--quiet", "task", "delete", id, "--force"])
        .output()
        .expect("task delete");
    assert!(output.status.success(), "{output:?}");
}

/// Todoist's view after a close: the task leaves the active list and enters the completed window.
fn complete_in_fake(fake: &FakeTodoist) {
    let mut state = fake.state();
    let mut done = state.tasks.remove(0);
    done["checked"] = json!(true);
    done["is_completed"] = json!(true);
    done["completed_at"] = json!("2026-11-29T10:00:00Z");
    state.completed.push(done);
}

fn open_files(f: &VaultFixture) -> usize {
    f.files()
        .iter()
        .filter(|path| {
            !path.starts_with(".shards/") && (path.contains("/open/") || path.contains("/done/"))
        })
        .count()
}

#[test]
fn a_locally_deleted_task_is_not_recreated_by_the_next_pull() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    delete_locally(&f, &id);
    let report = sync_json(&f);
    assert_eq!(closes(&fake), ["/api/v1/tasks/101/close"], "{report}");
    complete_in_fake(&fake);

    let again = sync_json(&f);
    assert_eq!(again["pulled"]["counts"]["created"], 0, "{again}");
    assert_eq!(open_files(&f), 0, "no file came back: {:?}", f.files());
    assert_eq!(closes(&fake).len(), 1, "{:?}", fake.state().posts);
    assert_eq!(fake.state().posts.len(), 1, "{:?}", fake.state().posts);
    assert!(
        again["pulled"]["tasks"]
            .to_string()
            .contains("deleted here"),
        "the skip is reported: {again}"
    );
}

#[test]
fn a_task_reopened_in_todoist_clears_its_tombstone_and_is_recreated() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    delete_locally(&f, &id);
    sync_json(&f);
    complete_in_fake(&fake);
    sync_json(&f);
    assert_eq!(open_files(&f), 0);

    {
        let mut state = fake.state();
        let mut back = state.completed.remove(0);
        back["checked"] = json!(false);
        back["is_completed"] = json!(false);
        back.as_object_mut().expect("object").remove("completed_at");
        state.tasks.push(back);
    }
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], 1, "{report}");
    assert_eq!(open_files(&f), 1, "{:?}", f.files());
    assert!(base_path(&f, "101").exists());
    assert!(
        !f.vault.join(".shards/todoist/deleted/101.json").exists(),
        "the tombstone is cleared"
    );
}

/// Seed one recurring Work task (101, "every day") and run the first sync.
fn seeded_recurring(fake: &FakeTodoist) -> (VaultFixture, String, Json) {
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![json!({
            "id": "101",
            "content": "Water plants",
            "project_id": "p1",
            "priority": 2,
            "due": {"date": "2026-11-30", "string": "every day", "is_recurring": true}
        })];
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], 1, "{report}");
    let id = report["pulled"]["tasks"][0]["vault_id"]
        .as_str()
        .expect("vault id")
        .to_string();
    (f, id, report)
}

fn tick_in_editor(f: &VaultFixture, id: &str) {
    let path = task_path(f, id);
    let text = f.read(&path);
    assert!(text.contains("- [ ] Water plants"), "{text}");
    f.write(
        &path,
        &text.replace("- [ ] Water plants", "- [x] Water plants"),
    );
}

#[test]
fn a_pulled_recurring_task_keeps_the_rule_in_the_base_and_reports_no_loss() {
    let fake = FakeTodoist::new();
    let (f, _id, report) = seeded_recurring(&fake);
    let base: Json =
        serde_json::from_str(&std::fs::read_to_string(base_path(&f, "101")).expect("base"))
            .expect("base json");
    assert_eq!(base["recur"], "every day", "{base}");
    let lost = report["pulled"]["tasks"][0]["unsupported"].to_string();
    assert!(!lost.contains("recurrence"), "{report}");
}

#[test]
fn ticking_a_pulled_recurring_task_in_an_editor_pushes_one_close_and_never_advances_due_locally() {
    let fake = FakeTodoist::new();
    let (f, id, _) = seeded_recurring(&fake);
    // An editor user may also have typed a rule of their own on the line.
    let output = f
        .cmd()
        .args(["--quiet", "task", "update", &id, "--recur", "FREQ=DAILY"])
        .output()
        .expect("task update");
    assert!(output.status.success(), "{output:?}");
    sync_json(&f);
    assert!(fake.state().posts.is_empty(), "a rule edit pushes nothing");
    let due_before = f
        .read(&task_path(&f, &id))
        .lines()
        .find(|line| line.starts_with("due:"))
        .expect("due line")
        .to_string();

    tick_in_editor(&f, &id);
    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    assert_eq!(closes(&fake), ["/api/v1/tasks/101/close"], "{report}");
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains(&due_before), "due must not move: {text}");
}

#[test]
fn after_todoist_advances_the_next_pull_sets_the_new_due_once() {
    let fake = FakeTodoist::new();
    let (f, id, _) = seeded_recurring(&fake);
    tick_in_editor(&f, &id);
    sync_json(&f);
    assert_eq!(closes(&fake).len(), 1, "{:?}", fake.state().posts);

    // Todoist closes the occurrence and moves the task to the next day.
    fake.state().tasks[0]["due"] =
        json!({"date": "2026-12-01", "string": "every day", "is_recurring": true});
    let report = sync_json(&f);
    assert_eq!(report["pushed"], 0, "{report}");
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains("due: 2026-12-01"), "{text}");
    assert!(text.contains("status: open"), "{text}");
    assert!(text.contains("- [ ] Water plants"), "{text}");
    assert!(
        task_path(&f, &id).contains("/open/"),
        "{}",
        task_path(&f, &id)
    );

    // Nothing more happens, and the tick was never turned into a second close.
    let again = sync_json(&f);
    assert_eq!(again["pushed"], 0, "{again}");
    assert_eq!(closes(&fake).len(), 1, "{:?}", fake.state().posts);
    assert_eq!(f.read(&task_path(&f, &id)), text);
}

#[test]
fn the_sync_json_has_one_retries_field_under_pulled() {
    let fake = FakeTodoist::new();
    let (f, _id) = seeded(&fake, r#"["Work"]"#);
    let report = sync_json(&f);
    assert!(report.get("retried").is_none(), "{report}");
    assert!(report["pulled"]["retries"].is_u64(), "{report}");
}

#[test]
fn the_human_sync_prints_exactly_one_summary_line() {
    let fake = FakeTodoist::new();
    let (f, _id) = seeded(&fake, r#"["Work"]"#);
    let (stdout, stderr, code) = sync(&f, &[]);
    assert_eq!(code, 0, "stderr={stderr}");
    let summaries: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("summary:"))
        .collect();
    assert_eq!(summaries.len(), 1, "{stdout}");
    for key in [
        "created=",
        "updated=",
        "pushed=",
        "conflicts=",
        "failed=",
        "retries=",
    ] {
        assert!(
            summaries[0].contains(key),
            "{key} missing: {}",
            summaries[0]
        );
    }
}

fn moves(fake: &FakeTodoist) -> Vec<(String, Json)> {
    fake.state()
        .posts
        .iter()
        .filter(|(path, _)| path.ends_with("/move"))
        .map(|(path, body)| (path.clone(), serde_json::from_str(body).expect("json body")))
        .collect()
}

fn update_task(f: &VaultFixture, id: &str, args: &[&str]) {
    let output = f
        .cmd()
        .args(["--quiet", "task", "update", id])
        .args(args)
        .output()
        .expect("task update");
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn a_local_project_change_posts_one_move_with_the_project_id() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    fake.state().projects.push(project("p3", "Dest"));
    let path = task_path(&f, &id);
    f.write(
        &path,
        &f.read(&path)
            .replace("todoist_project: Work", "todoist_project: Dest"),
    );

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    assert_eq!(
        moves(&fake),
        [(
            "/api/v1/tasks/101/move".to_string(),
            json!({"project_id": "p3"})
        )],
        "{:?}",
        fake.state().posts
    );
    assert_eq!(fake.state().posts.len(), 1, "{:?}", fake.state().posts);
}

#[test]
fn a_local_section_change_posts_one_move_with_the_section_id() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    fake.state().sections = vec![common::todoist::section("s1", "Later", "p1")];
    update_task(&f, &id, &["--section", "Later"]);

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    assert_eq!(
        moves(&fake),
        [(
            "/api/v1/tasks/101/move".to_string(),
            json!({"section_id": "s1"})
        )]
    );
    assert_eq!(fake.state().posts.len(), 1, "{:?}", fake.state().posts);
}

#[test]
fn a_local_parent_change_posts_one_move_with_the_parent_todoist_id() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    fake.state()
        .tasks
        .push(json!({"id": "102", "content": "Parent task", "project_id": "p1", "priority": 2}));
    let pulled = sync_json(&f);
    let parent = pulled["pulled"]["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .find(|row| row["todoist_id"] == "102")
        .and_then(|row| row["vault_id"].as_str())
        .expect("parent vault id")
        .to_string();
    update_task(&f, &id, &["--parent", &parent]);

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    assert_eq!(
        moves(&fake),
        [(
            "/api/v1/tasks/101/move".to_string(),
            json!({"parent_id": "102"})
        )]
    );
    assert_eq!(fake.state().posts.len(), 1, "{:?}", fake.state().posts);
}

#[test]
fn a_name_that_resolves_to_no_todoist_id_is_held_and_reported() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    update_task(&f, &id, &["--section", "Nowhere"]);

    let report = sync_json(&f);
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
    let rows = report["pulled"]["tasks"].to_string();
    assert!(rows.contains("unsupported push: section"), "{report}");
    assert!(rows.contains("no Todoist section named"), "{report}");
    assert!(f.read(&task_path(&f, &id)).contains("Nowhere"));
}

#[test]
fn finishing_a_linked_recurring_task_pushes_one_close_and_never_advances_due_locally() {
    let fake = FakeTodoist::new();
    let (f, id, _) = seeded_recurring(&fake);
    update_task(&f, &id, &["--recur", "FREQ=DAILY"]);
    sync_json(&f);
    assert!(fake.state().posts.is_empty(), "a rule edit pushes nothing");

    let output = f
        .cmd()
        .args(["--quiet", "task", "finish", &id])
        .output()
        .expect("task finish");
    assert!(output.status.success(), "{output:?}");
    let text = f.read(&task_path(&f, &id));
    assert!(
        text.contains("due: 2026-11-30"),
        "due must not move: {text}"
    );

    let report = sync_json(&f);
    assert_eq!(report["pushed"], 1, "{report}");
    assert_eq!(closes(&fake), ["/api/v1/tasks/101/close"], "{report}");

    // Todoist advances; the next pull sets the new due and nothing is closed twice.
    fake.state().tasks[0]["due"] =
        json!({"date": "2026-12-01", "string": "every day", "is_recurring": true});
    let again = sync_json(&f);
    assert_eq!(again["pushed"], 0, "{again}");
    assert_eq!(closes(&fake).len(), 1, "{:?}", fake.state().posts);
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains("due: 2026-12-01"), "{text}");
    assert!(text.contains("status: open"), "{text}");
}

#[test]
fn a_failed_local_write_after_a_close_never_causes_a_second_close() {
    use std::os::unix::fs::PermissionsExt;
    let fake = FakeTodoist::new();
    let (f, id, _) = seeded_recurring(&fake);
    tick_in_editor(&f, &id);
    let dir = f
        .vault
        .join(task_path(&f, &id))
        .parent()
        .expect("task dir")
        .to_path_buf();

    // The close goes out, then the local write fails: the folder cannot take the new file.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let first = sync_json(&f);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod back");
    assert_eq!(closes(&fake), ["/api/v1/tasks/101/close"], "{first}");
    assert!(
        first["failed"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "the failed write is reported: {first}"
    );

    // The retry must not close again, whatever Todoist now says.
    let second = sync_json(&f);
    assert_eq!(closes(&fake).len(), 1, "{second} {:?}", fake.state().posts);
    let third = sync_json(&f);
    assert_eq!(closes(&fake).len(), 1, "{third} {:?}", fake.state().posts);
}

#[test]
fn a_local_delete_in_a_pull_only_project_is_not_recreated_until_todoist_changes_it() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Someday"]"#);
    fake.state().tasks[0]["updated_at"] = json!("2026-11-29T09:00:00Z");
    sync_json(&f);
    delete_locally(&f, &id);

    let first = sync_json(&f);
    assert!(
        closes(&fake).is_empty(),
        "pull-only: nothing closed: {first}"
    );
    assert_eq!(open_files(&f), 0, "{:?}", f.files());

    // Still active and unchanged in Todoist: the delete stands, and the run says so.
    let second = sync_json(&f);
    assert_eq!(second["pulled"]["counts"]["created"], 0, "{second}");
    assert_eq!(open_files(&f), 0, "no file came back: {:?}", f.files());
    assert!(
        second["pulled"]["tasks"].to_string().contains(
            "deleted here; pull-only project, not closed in Todoist; ignored until reopened"
        ),
        "{second}"
    );
    assert!(closes(&fake).is_empty());

    // A later change in Todoist clears the marker: the task is a new one here.
    fake.state().tasks[0]["updated_at"] = json!("2026-11-30T09:00:00Z");
    let third = sync_json(&f);
    assert_eq!(third["pulled"]["counts"]["created"], 1, "{third}");
    assert_eq!(open_files(&f), 1, "{:?}", f.files());
}

#[test]
fn a_task_completed_sixty_days_ago_is_closed_not_trashed_even_though_by_id_says_404() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    {
        // Completed 60 days ago: inside Todoist's 3-month window, outside a 30-day one. The
        // by-id endpoint answers 404 for a completed task, exactly as for a deleted one.
        let mut state = fake.state();
        let mut gone = state.tasks.remove(0);
        let when = chrono::Utc::now() - chrono::Duration::days(60);
        gone["checked"] = json!(true);
        gone["is_completed"] = json!(true);
        gone["completed_at"] = json!(when.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        state.completed.push(gone);
    }

    let report = sync_json(&f);
    assert!(
        trashed(&f).is_empty(),
        "completed must never be trashed: {report}"
    );
    let text = f.read(&task_path(&f, &id));
    assert!(text.contains("status: done"), "closed locally: {text}");
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
}

/// Two linked Work tasks (101 "Alpha", 102 "Beta"), both pulled. Returns their vault ids.
fn seeded_pair(fake: &FakeTodoist) -> (VaultFixture, String, String) {
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![
            json!({"id": "101", "content": "Alpha", "project_id": "p1", "priority": 2}),
            json!({"id": "102", "content": "Beta", "project_id": "p1", "priority": 2}),
        ];
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    let vault_id = |todoist: &str| {
        report["pulled"]["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .find(|row| row["todoist_id"] == todoist)
            .and_then(|row| row["vault_id"].as_str())
            .expect("vault id")
            .to_string()
    };
    let (a, b) = (vault_id("101"), vault_id("102"));
    (f, a, b)
}

#[test]
fn a_task_edited_after_the_scan_is_not_pushed_from_the_stale_copy() {
    let fake = FakeTodoist::new();
    let (f, a, b) = seeded_pair(&fake);
    edit_title(&f, &a, "Alpha local");
    edit_title(&f, &b, "Beta local");
    let beta = f.vault.join(task_path(&f, &b));
    // While Alpha's push is in flight, an editor changes Beta's file.
    fake.state().on_post = Some(std::sync::Arc::new(move |route: &str| {
        if route == "/api/v1/tasks/101" {
            let text = std::fs::read_to_string(&beta).expect("beta");
            std::fs::write(&beta, text.replace("Beta local", "Beta raced")).expect("write");
        }
    }));

    let report = sync_json(&f);
    let paths: Vec<String> = fake.state().posts.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(paths, ["/api/v1/tasks/101"], "{report}");
    assert!(
        report["notes"]
            .to_string()
            .contains("changed during sync, retried next run"),
        "{report}"
    );
    assert!(f.read(&task_path(&f, &b)).contains("Beta raced"));

    fake.state().on_post = None;
    let again = sync_json(&f);
    assert_eq!(again["pushed"], 1, "{again}");
    let state = fake.state();
    let (path, body) = state.posts.last().expect("a post");
    assert_eq!(path, "/api/v1/tasks/102");
    assert!(body.contains("Beta raced"), "{body}");
}

#[test]
fn a_file_missing_from_the_scan_but_back_by_the_removal_pass_is_not_a_local_delete() {
    let fake = FakeTodoist::new();
    let (f, a, b) = seeded_pair(&fake);
    edit_title(&f, &a, "Alpha local");
    // Beta's file is out of the tasks folder while the scan walks (as in a concurrent move
    // between `open/` and `done/`), and back before the removal pass.
    let beta = f.vault.join(task_path(&f, &b));
    let stash = f.vault.join("stash.md");
    std::fs::rename(&beta, &stash).expect("stash");
    let (back_from, back_to) = (stash.clone(), beta.clone());
    fake.state().on_post = Some(std::sync::Arc::new(move |route: &str| {
        if route == "/api/v1/tasks/101" {
            std::fs::rename(&back_from, &back_to).expect("restore");
        }
    }));

    let report = sync_json(&f);
    assert!(
        closes(&fake).is_empty(),
        "{report} {:?}",
        fake.state().posts
    );
    assert!(base_path(&f, "102").exists(), "the link is kept: {report}");
    assert!(
        !f.vault.join(".shards/todoist/deleted/102.json").exists(),
        "no tombstone"
    );
    assert!(beta.exists());
    assert!(
        report["notes"]
            .to_string()
            .contains("reappeared during sync"),
        "{report}"
    );
}

#[test]
fn a_cleared_local_priority_is_not_reported_as_unknown_on_every_sync() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    update_task(&f, &id, &["--priority", ""]);

    for _ in 0..3 {
        let report = sync_json(&f);
        assert!(!report.to_string().contains("unknown priority"), "{report}");
        assert_eq!(report["pushed"], 0, "{report}");
    }
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
}

#[test]
fn a_task_created_by_sync_is_reported_once_as_created() {
    let fake = FakeTodoist::new();
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![json!({"id": "101", "content": "Ship it", "project_id": "p1"})];
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    let rows = report["pulled"]["tasks"].as_array().expect("rows");
    let for_task: Vec<&Json> = rows.iter().filter(|r| r["todoist_id"] == "101").collect();
    assert_eq!(for_task.len(), 1, "one row per task: {report}");
    assert_eq!(for_task[0]["action"], "created", "{report}");
    assert_eq!(report["pulled"]["counts"]["unchanged"], 0, "{report}");
}

#[test]
fn updated_at_is_not_reported_as_an_unsupported_field() {
    // `updated_at` is the sync stamp (the base keeps it), not a vault field.
    let fake = FakeTodoist::new();
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![json!({
            "id": "101",
            "content": "Ship it",
            "project_id": "p1",
            "updated_at": "2026-11-29T09:00:00Z"
        })];
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    let lost = report["pulled"]["tasks"][0]["unsupported"].to_string();
    assert!(!lost.contains("updated_at"), "{report}");
}

/// Seed `n` Work tasks (ids 201..) and run the first sync. Returns the vault ids in order.
fn seeded_many(fake: &FakeTodoist, n: usize) -> (VaultFixture, Vec<String>) {
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = (0..n)
            .map(|i| {
                json!({
                    "id": format!("{}", 201 + i),
                    "content": format!("Task number {i}"),
                    "project_id": "p1",
                    "priority": 2
                })
            })
            .collect();
    }
    let f = fake.fixture_with_projects(r#"["Work"]"#);
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], n, "{report}");
    let mut by_todoist: Vec<(String, String)> = Vec::new();
    for row in report["pulled"]["tasks"].as_array().expect("rows") {
        by_todoist.push((
            row["todoist_id"].as_str().expect("tid").to_string(),
            row["vault_id"].as_str().expect("vid").to_string(),
        ));
    }
    by_todoist.sort();
    (f, by_todoist.into_iter().map(|(_, v)| v).collect())
}

#[test]
fn a_missing_tasks_folder_closes_and_trashes_nothing() {
    let fake = FakeTodoist::new();
    let (f, _id) = seeded(&fake, r#"["Work"]"#);
    std::fs::remove_dir_all(f.vault.join("tasks")).expect("remove tasks folder");

    let (stdout, stderr, status) = sync(&f, &["--json"]);
    assert_ne!(
        status, 0,
        "sync requires a rebind after its pinned root disappeared"
    );
    assert!(format!("{stdout}{stderr}").contains("rebind"));
    assert!(fake.state().posts.is_empty());
    assert!(base_path(&f, "101").exists());
    assert!(!f.vault.join(".shards/todoist/deleted/101.json").exists());
    f.cmd().args(["daemon", "stop"]).assert().success();

    let report = sync_json(&f);
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
    assert!(base_path(&f, "101").exists(), "the link is kept");
    assert!(
        !f.vault.join(".shards/todoist/deleted/101.json").exists(),
        "no tombstone"
    );
    assert_eq!(
        report["removed"].as_array().map(Vec::len),
        Some(0),
        "{report}"
    );
    assert!(
        report["notes"].to_string().contains(
            "tasks folder missing or empty while 1 links exist; local deletions not processed"
        ),
        "{report}"
    );
    assert_eq!(open_files(&f), 0, "nothing was re-created: {:?}", f.files());
}

#[test]
fn local_delete_closes_are_capped_per_run_and_the_rest_wait() {
    let fake = FakeTodoist::new();
    let (f, ids) = seeded_many(&fake, 12);
    // Keep one task so the folder is not empty; delete the other 11? The spec case is 12
    // deleted: add a surviving unrelated local task to keep the folder populated.
    let keep = f
        .cmd()
        .args(["--quiet", "task", "new", "Local only"])
        .output()
        .expect("task new");
    assert!(keep.status.success(), "{keep:?}");
    for id in &ids {
        delete_locally(&f, id);
    }

    let first = sync_json(&f);
    assert_eq!(closes(&fake).len(), 10, "{first}");
    assert!(
        first["notes"]
            .to_string()
            .contains("cap reached, 2 pending"),
        "{first}"
    );

    let second = sync_json(&f);
    assert_eq!(closes(&fake).len(), 12, "{second}");
    assert!(
        !second["notes"].to_string().contains("cap reached"),
        "{second}"
    );
}

#[test]
fn deleting_a_recurring_task_locally_never_closes_it_in_todoist() {
    let fake = FakeTodoist::new();
    let (f, id, _) = seeded_recurring(&fake);
    fake.state().tasks[0]["updated_at"] = json!("2026-11-29T08:00:00Z");
    delete_locally(&f, &id);

    let first = sync_json(&f);
    assert!(closes(&fake).is_empty(), "{:?}", fake.state().posts);
    assert!(
        first["notes"].to_string().contains(
            "recurring task deleted locally; left open in Todoist, ignored until its next change"
        ),
        "{first}"
    );
    let second = sync_json(&f);
    assert!(closes(&fake).is_empty(), "{:?}", fake.state().posts);
    assert_eq!(second["pulled"]["counts"]["created"], 0, "{second}");
    assert_eq!(open_files(&f), 0, "not recreated: {:?}", f.files());

    // A later Todoist change brings it back.
    fake.state().tasks[0]["updated_at"] = json!("2026-11-30T08:00:00Z");
    let third = sync_json(&f);
    assert_eq!(third["pulled"]["counts"]["created"], 1, "{third}");
}

#[test]
fn a_failed_base_removal_is_a_per_task_failure_not_a_run_abort() {
    let fake = FakeTodoist::new();
    let (f, ids) = seeded_many(&fake, 2);
    fake.state().tasks.clear();
    // Make the first base impossible to delete: a non-empty directory where the file was.
    let broken = base_path(&f, "201");
    std::fs::remove_file(&broken).expect("rm base");
    std::fs::create_dir_all(&broken).expect("dir base");
    std::fs::write(broken.join("x"), "x").expect("fill");

    let report = sync_json(&f);
    assert!(
        report["failed"].to_string().contains("201"),
        "failure recorded: {report}"
    );
    assert!(
        report["removed"].to_string().contains("202"),
        "later task still processed: {report}"
    );
    assert!(!base_path(&f, "202").exists());
    assert_eq!(ids.len(), 2);
}

fn mark_path(f: &VaultFixture, todoist_id: &str) -> std::path::PathBuf {
    f.vault
        .join(".shards")
        .join("todoist")
        .join("deleted")
        .join(format!("{todoist_id}.json"))
}

/// What a sync merge or an undo does: the deleted task's text is back, with its link fields.
fn bring_back(f: &VaultFixture, path: &str, text: &str) {
    std::fs::write(f.vault.join(path), text).expect("bring the file back");
}

/// The daemon's watcher refreshes `line_digest` some time after a file is edited from outside.
fn without_line_digest(text: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with("line_digest: "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_unlinked(text: &str) {
    for key in ["todoist_id", "todoist_project", "todoist_digest"] {
        assert!(!text.contains(key), "{key} is still there: {text}");
    }
}

#[test]
fn a_task_back_after_a_todoist_delete_loses_its_link_and_stays() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let edited = f.read(&file).replace("Ship it", "Edited elsewhere");
    fake.state().tasks.clear();
    sync_json(&f);
    assert!(
        mark_path(&f, "101").exists(),
        "a Todoist delete leaves a mark"
    );
    assert!(!base_path(&f, "101").exists());
    bring_back(&f, &file, &edited);
    let mark = std::fs::read(mark_path(&f, "101")).expect("mark");

    let (stdout, stderr, code) = sync(&f, &["--dry-run", "--json"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.contains("would drop its Todoist link"), "{stdout}");
    assert_eq!(
        without_line_digest(&f.read(&file)),
        without_line_digest(&edited),
        "a dry run writes nothing"
    );
    assert_eq!(std::fs::read(mark_path(&f, "101")).expect("mark"), mark);

    // An item with no mark is imported as ever, in the same run.
    fake.state().tasks =
        vec![json!({ "id": "102", "content": "New one", "project_id": "p1", "priority": 1 })];
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], 1, "{report}");
    assert!(
        report["notes"]
            .to_string()
            .contains("dropped its Todoist link"),
        "{report}"
    );
    assert_eq!(report["removed"], json!([]), "{report}");
    for report in [report, sync_json(&f)] {
        let text = f.read(&file);
        assert!(text.contains("Edited elsewhere"), "{report} {text}");
        assert_unlinked(&text);
    }
    assert_eq!(trashed(&f).len(), 1, "not trashed a second time");
    assert!(!base_path(&f, "101").exists());
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
}

#[test]
fn a_task_restored_after_its_item_was_closed_is_local_and_never_imported_again() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let before = f.read(&file);
    delete_locally(&f, &id);
    sync_json(&f);
    complete_in_fake(&fake);
    bring_back(&f, &file, &before);

    sync_json(&f);
    let text = f.read(&file);
    assert_unlinked(&text);
    assert!(text.contains("status: open"), "not closed here: {text}");
    assert_eq!(closes(&fake).len(), 1, "{:?}", fake.state().posts);

    // Reopened and changed in Todoist: the mark of a returned task still holds.
    {
        let mut state = fake.state();
        let mut back = state.completed.remove(0);
        back["checked"] = json!(false);
        back["is_completed"] = json!(false);
        back["updated_at"] = json!("2026-12-01T09:00:00Z");
        back.as_object_mut().expect("object").remove("completed_at");
        state.tasks.push(back);
    }
    let report = sync_json(&f);
    assert_eq!(report["pulled"]["counts"]["created"], 0, "{report}");
    assert!(
        report["pulled"]["tasks"]
            .to_string()
            .contains("not imported again"),
        "{report}"
    );
    assert_eq!(open_files(&f), 1, "{:?}", f.files());
    assert_eq!(fake.state().posts.len(), 1, "{:?}", fake.state().posts);
}

#[test]
fn an_undo_before_the_sync_hears_of_the_delete_keeps_the_link() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let before = f.read(&file);
    delete_locally(&f, &id);
    bring_back(&f, &file, &before);

    sync_json(&f);
    assert_eq!(f.read(&file), before);
    assert!(base_path(&f, "101").exists());
    assert!(!mark_path(&f, "101").exists());
    assert!(fake.state().posts.is_empty(), "{:?}", fake.state().posts);
}

#[test]
fn a_crash_between_the_mark_and_the_trash_still_trashes() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    std::fs::create_dir_all(mark_path(&f, "101").parent().expect("dir")).expect("mkdir");
    std::fs::write(mark_path(&f, "101"), r#"{"todoist_id":"101"}"#).expect("mark");
    fake.state().tasks.clear();

    let report = sync_json(&f);
    assert_eq!(report["removed"][0]["action"], "trashed", "{report}");
    assert!(!f.vault.join(&file).exists());
    assert!(!base_path(&f, "101").exists());
}

#[test]
fn a_pull_drops_the_link_of_a_returned_task_instead_of_updating_it() {
    let fake = FakeTodoist::new();
    let (f, id) = seeded(&fake, r#"["Work"]"#);
    let file = task_path(&f, &id);
    let before = f.read(&file);
    delete_locally(&f, &id);
    sync_json(&f);
    complete_in_fake(&fake);
    bring_back(&f, &file, &before);

    let output = f
        .cmd()
        .env("TODOIST_API_TOKEN", TOKEN)
        .args(["todoist", "pull", "--json"])
        .output()
        .expect("pull");
    assert!(output.status.success(), "{output:?}");
    let text = f.read(&file);
    assert_unlinked(&text);
    assert!(text.contains("status: open"), "{text}");
    assert_eq!(open_files(&f), 1, "{:?}", f.files());
}
