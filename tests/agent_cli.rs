//! Integration tests for agent folders (`shards agent …`), driven through the real binary.

mod common;

use common::VaultFixture;
use predicates::prelude::*;
use serde_json::Value as Json;

const ROSTER: &str = "[core]\nvault_path = \"{VAULT}\"\nagent = \"test-agent\"\n\n\
                      [tasks]\ncollections = [\"test-agent\"]\n";

fn json(f: &VaultFixture, args: &[&str]) -> Json {
    let out = f.cmd().args(args).output().expect("run shards");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json on stdout")
}

fn write(f: &VaultFixture, rel: &str, body: &str) {
    let path = f.vault.join(rel);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, body).expect("write");
}

fn names(list: &Json) -> Vec<&str> {
    list.as_array()
        .expect("array")
        .iter()
        .filter_map(|a| a["name"].as_str())
        .collect()
}

#[test]
fn new_creates_the_standard_files_and_keeps_what_is_there() {
    let f = VaultFixture::new();
    write(&f, "agents/triage/AGENTS.md", "# Mine\n");

    let out = json(&f, &["agent", "new", "triage", "--json"]);

    assert_eq!(f.read("agents/triage/AGENTS.md"), "# Mine\n");
    let created: Vec<&str> = out["created"]
        .as_array()
        .expect("created")
        .iter()
        .filter_map(Json::as_str)
        .collect();
    assert_eq!(
        created,
        ["STATE.md", "ROUTINES.md", "lessons.md", "skills/"]
    );
    assert!(f.vault.join("agents/triage/skills").is_dir());
    let again = json(&f, &["agent", "new", "triage", "--json"]);
    assert_eq!(again["created"], serde_json::json!([]));
}

#[test]
fn new_refuses_a_name_that_is_not_a_slug() {
    let f = VaultFixture::new();
    for name in ["../escape", "Two Words", "a/b", ".hidden"] {
        f.cmd()
            .args(["agent", "new", name])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("invalid agent name"));
    }
    assert!(!f.dir.path().join("escape").exists());
}

#[test]
fn list_counts_only_folders_that_describe_an_agent() {
    let f = VaultFixture::new();
    write(&f, "agents/triage/AGENTS.md", "x\n");
    write(&f, "agents/legacy_one/CLAUDE.md", "x\n");
    write(&f, "agents/notes-only/readme.md", "x\n");
    write(&f, "agents/.hidden/AGENTS.md", "x\n");

    let out = json(&f, &["agent", "list", "--json"]);

    assert_eq!(names(&out), ["legacy_one", "triage"]);
}

#[cfg(unix)]
#[test]
fn a_symlink_cannot_make_an_agent_or_leak_a_file() {
    let f = VaultFixture::new();
    let outside = f.dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("AGENTS.md"), "x\n").expect("write");
    std::fs::write(outside.join("ROUTINES.md"), "## Secret\n").expect("write");
    write(&f, "agents/triage/AGENTS.md", "x\n");
    std::os::unix::fs::symlink(&outside, f.vault.join("agents/linked")).expect("link");
    std::os::unix::fs::symlink(
        outside.join("ROUTINES.md"),
        f.vault.join("agents/triage/ROUTINES.md"),
    )
    .expect("link");

    assert_eq!(names(&json(&f, &["agent", "list", "--json"])), ["triage"]);
    let shown = json(&f, &["agent", "show", "triage", "--json"]);
    assert_eq!(shown["routines"], serde_json::json!([]));
}

#[test]
fn show_reports_files_routines_and_unfinished_tasks() {
    let f = VaultFixture::new();
    write(&f, "agents/triage/AGENTS.md", "x\n");
    write(
        &f,
        "agents/triage/ROUTINES.md",
        "# Routines\n\n## Morning sweep\nSchedule: weekdays 08:00\nSort the inbox.\n\n\
         ```\n## not a routine\n```\n\n## Weekly review\nLook back.\n",
    );
    write(&f, "agents/triage/research/deep/note.md", "x\n");
    f.cmd()
        .args(["task", "new", "Sort the inbox", "--owner", "triage"])
        .assert()
        .success();

    let out = json(&f, &["agent", "show", "triage", "--json"]);

    assert_eq!(
        out["files"],
        serde_json::json!(["AGENTS.md", "ROUTINES.md", "research/"])
    );
    assert_eq!(out["routines"][0]["name"], "Morning sweep");
    assert_eq!(out["routines"][0]["schedule"], "weekdays 08:00");
    assert_eq!(out["routines"][1]["name"], "Weekly review");
    assert_eq!(out["routines"][1]["schedule"], Json::Null);
    assert_eq!(out["routines"].as_array().map(Vec::len), Some(2));
    assert_eq!(out["tasks"][0]["title"], "Sort the inbox");
    let listed = json(&f, &["agent", "list", "--json"]);
    assert_eq!(listed[0]["routines"], 2);
    assert_eq!(listed[0]["open_tasks"], 1);
    f.cmd()
        .args(["agent", "show", "triage"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "routine: Morning sweep\tweekdays 08:00",
        ));
}

#[test]
fn show_of_an_unknown_agent_is_not_found() {
    let f = VaultFixture::new();
    f.cmd()
        .args(["agent", "show", "nobody"])
        .assert()
        .code(3)
        .stderr(predicate::str::contains("agent not found: nobody"));
}

#[test]
fn an_agent_folder_can_own_tasks_although_the_roster_does_not_list_it() {
    let f = VaultFixture::with(ROSTER);
    let task = ["task", "new", "Sort the inbox", "--owner", "triage"];
    f.cmd()
        .args(task)
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unknown owner: 'triage'"));

    f.cmd().args(["agent", "new", "triage"]).assert().success();

    f.cmd().args(task).assert().success();
}

#[test]
fn the_agents_folder_is_configurable() {
    let moved = format!("{ROSTER}\n[agents]\ndir = \"team\"\n");
    let f = VaultFixture::with(&moved);
    write(&f, "team/ops/AGENTS.md", "x\n");
    write(&f, "agents/triage/AGENTS.md", "x\n");
    assert_eq!(names(&json(&f, &["agent", "list", "--json"])), ["ops"]);

    let off = format!("{ROSTER}\n[agents]\ndir = false\n");
    let f = VaultFixture::with(&off);
    write(&f, "agents/triage/AGENTS.md", "x\n");
    f.cmd()
        .args(["agent", "list"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("disabled"));
    f.cmd()
        .args(["task", "new", "x", "--owner", "triage"])
        .assert()
        .code(2);

    let escaping = format!("{ROSTER}\n[agents]\ndir = \"../out\"\n");
    VaultFixture::with(&escaping)
        .cmd()
        .args(["agent", "list"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("escapes the vault"));
}

#[test]
fn show_lists_sorted_role_local_skills_under_an_absolute_sibling_root() {
    let f = VaultFixture::with(ROSTER);
    let agents_dir = f.vault.with_file_name("agents");
    let config = format!(
        "{ROSTER}\n[agents]\ndir = {}\n",
        toml::Value::String(agents_dir.display().to_string())
    );
    std::fs::write(
        &f.config,
        config.replace("{VAULT}", &f.vault.to_string_lossy()),
    )
    .expect("write config");
    for path in [
        "../agents/triage/AGENTS.md",
        "../agents/triage/skills/shared/SKILL.md",
        "../agents/triage/.agents/skills/shared/SKILL.md",
        "../agents/triage/.claude/skills/shared/SKILL.md",
        "../agents/triage/skills/alpha/SKILL.md",
        "../agents/triage/skills/.hidden/SKILL.md",
        "../agents/triage/skills/new\nline/SKILL.md",
        "../agents/triage/skills/SKILL.md",
        "../agents/triage/skills/wrapper/nested/SKILL.md",
        "../agents/triage/skills/directory/SKILL.md/file",
        "../agents/other/CLAUDE.md",
        "../agents/other/skills/other-role/SKILL.md",
        "agents/triage/AGENTS.md",
        "agents/triage/skills/vault-role/SKILL.md",
        ".agents/skills/vault-wide/SKILL.md",
    ] {
        write(&f, path, "# Test");
    }

    let shown = json(&f, &["agent", "show", "triage", "--json"]);
    assert_eq!(
        shown["path"],
        agents_dir.join("triage").display().to_string()
    );
    assert_eq!(
        shown["skills"],
        serde_json::json!([
            ".agents/skills/shared/SKILL.md",
            ".claude/skills/shared/SKILL.md",
            "skills/alpha/SKILL.md",
            "skills/shared/SKILL.md"
        ])
    );
    let shown = f
        .cmd()
        .args(["agent", "show", "triage"])
        .output()
        .expect("show");
    assert!(shown.status.success());
    let output = String::from_utf8(shown.stdout).expect("text output");
    assert_eq!(
        output
            .lines()
            .filter(|line| line.starts_with("skill: "))
            .collect::<Vec<_>>(),
        [
            "skill: .agents/skills/shared/SKILL.md",
            "skill: .claude/skills/shared/SKILL.md",
            "skill: skills/alpha/SKILL.md",
            "skill: skills/shared/SKILL.md",
        ]
    );
    f.cmd()
        .args(["agent", "show", "triage", "--quiet"])
        .assert()
        .success()
        .stdout(format!("{}\n", agents_dir.join("triage").display()));
}

#[cfg(unix)]
#[test]
fn show_skips_linked_skill_manifests_and_directories() {
    use std::os::unix::fs::symlink;

    let f = VaultFixture::new();
    for path in [
        "agents/triage/AGENTS.md",
        "agents/triage/skills/real/SKILL.md",
        "agents/triage/skills/linked-manifest/readme.md",
        "agents/triage/.claude/readme.md",
        "external/skills/external/SKILL.md",
    ] {
        write(&f, path, "# Test");
    }
    let folder = f.vault.join("agents/triage");
    let external = f.vault.join("external");
    for (target, link) in [
        (external.clone(), ".agents"),
        (external.join("skills"), ".claude/skills"),
        (folder.join("skills/real"), "skills/linked-directory"),
        (
            folder.join("skills/real/SKILL.md"),
            "skills/linked-manifest/SKILL.md",
        ),
    ] {
        symlink(target, folder.join(link)).expect("symlink");
    }

    let shown = json(&f, &["agent", "show", "triage", "--json"]);
    assert_eq!(shown["skills"], serde_json::json!(["skills/real/SKILL.md"]));
}

#[test]
fn show_keeps_the_folder_identity_when_role_instructions_change() {
    let f = VaultFixture::with(ROSTER);
    write(&f, "agents/triage/AGENTS.md", "# First role name");
    let task = json(
        &f,
        &[
            "task",
            "new",
            "Assigned work",
            "--owner",
            "triage",
            "--json",
        ],
    );

    std::fs::remove_file(f.vault.join("agents/triage/AGENTS.md")).expect("remove instructions");
    write(&f, "agents/triage/CLAUDE.md", "# New role name");
    write(
        &f,
        "agents/triage/.claude/skills/new-skill/SKILL.md",
        "# Test",
    );

    let shown = json(&f, &["agent", "show", "triage", "--json"]);
    assert_eq!(shown["name"], "triage");
    assert_eq!(shown["tasks"][0]["id"], task["id"]);
    assert_eq!(shown["tasks"][0]["title"], "Assigned work");
    assert_eq!(
        shown["skills"],
        serde_json::json!([".claude/skills/new-skill/SKILL.md"])
    );
}

#[test]
fn two_workspaces_keep_their_agents_apart() {
    let work = VaultFixture::new();
    let personal = VaultFixture::new();
    work.cmd()
        .args(["agent", "new", "triage"])
        .assert()
        .success();

    assert_eq!(
        json(&personal, &["agent", "list", "--json"]),
        serde_json::json!([])
    );
}

#[test]
fn the_agents_folder_can_be_set_from_the_cli() {
    let f = VaultFixture::new();
    write(&f, "team/ops/AGENTS.md", "x\n");

    f.cmd()
        .args(["config", "set", "agents.dir", "team"])
        .assert()
        .success();

    assert_eq!(names(&json(&f, &["agent", "list", "--json"])), ["ops"]);
}
