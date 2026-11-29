//! `shards task` lifecycle verbs, driven through the real binary.

mod common;

use common::VaultFixture;
use predicates::prelude::*;
use serde_json::Value as Json;

// ---------------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------------

/// Run a command and return `(stdout, stderr, exit code)`.
fn run(f: &VaultFixture, args: &[&str]) -> (String, String, i32) {
    let out = f.cmd().args(args).output().expect("run shards");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

/// Run and assert exit 0, returning trimmed stdout.
fn ok(f: &VaultFixture, args: &[&str]) -> String {
    let (stdout, stderr, code) = run(f, args);
    assert_eq!(code, 0, "args={args:?} stderr={stderr}");
    stdout.trim_end().to_string()
}

/// The id `task new` reports under `--quiet`.
fn new_task(f: &VaultFixture, args: &[&str]) -> String {
    let mut argv = vec!["--quiet", "task", "new"];
    argv.extend_from_slice(args);
    ok(f, &argv)
}

fn json(text: &str) -> Json {
    serde_json::from_str(text.trim()).expect("valid json")
}

/// The vault-relative path of a task file, whichever folder it is in.
fn task_path(f: &VaultFixture, id: &str) -> String {
    f.files()
        .into_iter()
        .find(|p| p.ends_with(&format!("{id}.md")))
        .unwrap_or_else(|| panic!("no file for {id}"))
}

fn bytes(f: &VaultFixture, id: &str) -> String {
    f.read(&task_path(f, id))
}

// ---------------------------------------------------------------------------------------
// task new
// ---------------------------------------------------------------------------------------

#[test]
fn new_creates_an_open_task_in_the_open_folder() {
    let f = VaultFixture::new();
    let out = ok(&f, &["task", "new", "Ship it", "--body", "Original body."]);
    assert!(out.starts_with("created t-"), "{out}");
    let id = out.trim_start_matches("created ").to_string();
    assert_eq!(task_path(&f, &id), format!("tasks/open/{id}.md"));
    let text = bytes(&f, &id);
    assert!(text.contains("status: open"));
    assert!(text.contains("type: task"));
    assert!(text.ends_with("Original body.\n"), "{text}");
}

#[test]
fn new_writes_the_v1_keys_then_the_line_baseline_in_declaration_order() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["Ship it"]);
    let text = bytes(&f, &id);
    let keys: Vec<&str> = text
        .lines()
        .skip(1)
        .take_while(|l| *l != "---")
        .filter_map(|l| l.split(':').next())
        .filter(|k| !k.starts_with("  ") && !k.starts_with('-'))
        .collect();
    assert_eq!(
        keys,
        [
            "id",
            "type",
            "title",
            "tags",
            "owner",
            "created",
            "updated",
            "related",
            "status",
            "priority",
            "claimed_by",
            "project",
            "blocks",
            "blocked_by",
            "created_by",
            "updated_by",
            "line_digest"
        ]
    );
    // Written as null, never omitted.
    assert!(text.contains("priority: null"));
    assert!(text.contains("claimed_by: null"));
    assert!(text.contains("project: null"));
}

#[test]
fn new_json_is_id_status_updated_in_that_order() {
    let f = VaultFixture::new();
    let (stdout, _, code) = run(&f, &["--json", "task", "new", "T"]);
    assert_eq!(code, 0);
    let value = json(&stdout);
    let keys: Vec<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["id", "status", "updated"]);
    assert_eq!(value["status"], Json::String("open".into()));
    assert!(value["updated"].as_str().expect("updated").ends_with('Z'));
}

#[test]
fn new_quiet_prints_the_bare_id_and_beats_json() {
    let f = VaultFixture::new();
    let out = ok(&f, &["--json", "--quiet", "task", "new", "T"]);
    assert!(out.starts_with("t-"), "{out}");
    assert!(!out.contains('{'), "{out}");
}

#[test]
fn new_rejects_a_bad_priority_before_writing_anything() {
    let f = VaultFixture::new();
    let (_, stderr, code) = run(&f, &["task", "new", "T", "--priority", "critical"]);
    assert_eq!(code, 2);
    assert_eq!(
        stderr.trim_end(),
        "invalid priority: 'critical' (use urgent, high, normal, low)"
    );
    assert!(f.files().is_empty(), "{:?}", f.files());
}

#[test]
fn new_rejects_an_owner_outside_a_configured_roster() {
    let f = VaultFixture::with(
        "[core]\nvault_path = \"{VAULT}\"\nagent = \"alice\"\n\n[tasks]\ncollections = [\"alice\"]\n",
    );
    let (_, stderr, code) = run(&f, &["task", "new", "T", "--owner", "ghost"]);
    assert_eq!(code, 2);
    assert_eq!(stderr.trim_end(), "unknown owner: 'ghost'");
    assert!(f.files().is_empty());
}

#[test]
fn new_warns_about_a_duplicate_title_but_still_creates() {
    let f = VaultFixture::new();
    let first = new_task(&f, &["Japan Visa"]);
    let (stdout, stderr, code) = run(&f, &["task", "new", "japan  visa"]);
    assert_eq!(code, 0);
    assert_eq!(
        stderr.trim_end(),
        format!("task new: duplicate title, also used by {first}")
    );
    assert!(stdout.starts_with("created t-"));
    // The advisory never reaches the payload and is suppressed by --quiet.
    let (stdout, stderr, _) = run(&f, &["--json", "task", "new", "Japan Visa"]);
    assert!(!stdout.contains("duplicate"));
    assert!(stderr.contains("duplicate"));
    let (_, stderr, _) = run(&f, &["--quiet", "task", "new", "Japan Visa"]);
    assert_eq!(stderr, "");
}

#[test]
fn new_parses_csv_flags_and_records_the_project_link() {
    let f = VaultFixture::new();
    let id = new_task(
        &f,
        &[
            "T",
            "--tags",
            " a , b ,, a ",
            "--project",
            "n-P",
            "--priority",
            "high",
        ],
    );
    let text = bytes(&f, &id);
    assert!(text.contains("tags:\n  - a\n  - b\n"), "{text}");
    assert!(text.contains("project: n-P"));
    assert!(text.contains("priority: high"));
}

#[test]
fn an_empty_title_is_a_validation_error_never_a_blank_task() {
    // shards#39 residue: `task new ''` exited 0 and wrote `title: ""` — a task no surface can
    // render and nothing can find by title. A create has no clear, so a blank title loses the
    // capture either way; saying so is the honest answer.
    let f = VaultFixture::new();
    for title in ["", "   "] {
        let (_, stderr, code) = run(&f, &["task", "new", title]);
        assert_eq!(code, 2, "{title:?} -> {code}, stderr {stderr}");
        assert_eq!(
            stderr.trim_end(),
            format!("invalid title: '{title}' (needs a title)"),
            "{title:?}"
        );
    }
    // The `--json` envelope keeps its one shape and reuses the existing kind.
    let (_, stderr, code) = run(&f, &["--json", "task", "new", ""]);
    assert_eq!(code, 2, "{stderr}");
    let payload: Json = serde_json::from_str(stderr.trim_end()).expect("json envelope");
    assert_eq!(payload["kind"], "validation", "{payload}");
    assert_eq!(payload["message"], "invalid title: '' (needs a title)");
    assert!(
        f.files().is_empty(),
        "a rejected capture wrote {:?}",
        f.files()
    );
    // A real title is unaffected.
    let id = new_task(&f, &["Ship it"]);
    assert_eq!(
        json(&ok(&f, &["--json", "task", "get", &id]))["title"],
        "Ship it"
    );
}

// ---------------------------------------------------------------------------------------
// task update
// ---------------------------------------------------------------------------------------

#[test]
fn update_changes_only_the_supplied_fields() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--tags", "a"]);
    ok(&f, &["task", "claim", &id]);
    let out = ok(&f, &["task", "update", &id, "--title", "Renamed"]);
    assert_eq!(out, format!("updated {id}"));
    let text = bytes(&f, &id);
    assert!(text.contains("title: Renamed"));
    assert!(text.contains("tags:\n  - a\n"));
    // Reassignment never touches the claim.
    assert!(text.contains("claimed_by: test-agent"));
    assert!(text.contains("status: claimed"));
}

#[test]
fn update_owner_reassigns_without_acting_as_that_owner() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["task", "claim", &id]);
    ok(&f, &["task", "update", &id, "--owner", "bob"]);
    let text = bytes(&f, &id);
    assert!(text.contains("owner: bob"));
    assert!(text.contains("claimed_by: test-agent"));
}

#[test]
fn update_tags_use_the_shared_spec_grammar() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--tags", "a,b"]);
    ok(&f, &["task", "update", &id, "--tags", "+c,-a"]);
    assert!(bytes(&f, &id).contains("tags:\n  - b\n  - c\n"));
    let (_, stderr, code) = run(&f, &["task", "update", &id, "--tags", "+c,d"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("ambiguous tag spec"), "{stderr}");
}

#[test]
fn update_replaces_the_edge_lists() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A"]);
    let b = new_task(&f, &["B"]);
    let c = new_task(&f, &["C", "--blocked-by", &a]);
    assert!(bytes(&f, &c).contains(&format!("blocked_by:\n  - {a}")));
    ok(&f, &["task", "update", &c, "--blocked-by", &b]);
    let text = bytes(&f, &c);
    assert!(text.contains(&format!("blocked_by:\n  - {b}")));
    assert!(!text.contains(&format!("  - {a}")));
    // The dropped mirror is retracted, so the union rule cannot resurrect the edge.
    assert!(bytes(&f, &a).contains("blocks: []"));
}

#[test]
fn update_on_a_missing_task_is_exit_three() {
    let f = VaultFixture::new();
    let (_, stderr, code) = run(&f, &["task", "update", "t-NOPE", "--title", "x"]);
    assert_eq!(code, 3);
    assert_eq!(stderr.trim_end(), "task not found: t-NOPE");
}

#[test]
fn an_empty_or_traversing_task_id_is_an_id_error_not_a_sandbox_escape() {
    // shards#39: locking happens before resolution, so `task update '' --priority high`
    // reported "path escapes sandbox <tasks dir>:" — the filesystem named for a bad id.
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    let cases: [Vec<&str>; 7] = [
        vec!["task", "get", ""],
        vec!["task", "update", "", "--priority", "high"],
        vec!["task", "claim", ""],
        vec!["task", "finish", ""],
        vec!["task", "block", "", "--on", id.as_str()],
        vec!["task", "delete", "", "--force"],
        vec!["task", "get", "t-9/../x"],
    ];
    for args in cases {
        let (_, stderr, code) = run(&f, &args);
        assert_eq!(code, 2, "{args:?} -> {code}, stderr {stderr}");
        assert!(
            stderr.starts_with("invalid task id: '"),
            "{args:?} {stderr}"
        );
        assert!(!stderr.contains("sandbox"), "{args:?} {stderr}");
    }
    // A non-empty id that simply does not exist keeps its not-found message.
    assert_eq!(
        run(&f, &["task", "get", "t-NOPE"]).1.trim_end(),
        "task not found: t-NOPE"
    );
    // None of it touched the real task.
    assert_eq!(
        json(&ok(&f, &["--json", "task", "get", &id]))["status"],
        "open"
    );
}

// ---------------------------------------------------------------------------------------
// task append
// ---------------------------------------------------------------------------------------

#[test]
fn append_adds_a_block_and_never_transitions() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "start"]);
    ok(&f, &["task", "finish", &id]);
    let out = ok(&f, &["task", "append", &id, "more"]);
    assert_eq!(out, format!("appended {id}"));
    let text = bytes(&f, &id);
    assert_eq!(text.matches("## Outcome").count(), 1);
    assert!(text.contains("status: done"));
    assert!(text.ends_with("more\n"), "{text}");
    assert_eq!(task_path(&f, &id), format!("tasks/done/{id}.md"));
}

#[test]
fn append_under_a_section_and_with_a_timestamp() {
    let f = VaultFixture::new();
    let id = new_task(
        &f,
        &["T", "--body", "Intro.\n\n## A\n\nitem1\n\n## B\n\nitem2"],
    );
    ok(&f, &["task", "append", &id, "NEW", "--section", "A"]);
    let text = bytes(&f, &id);
    assert!(
        text.contains("## A\n\nitem1\n\nNEW\n\n## B\n\nitem2"),
        "{text}"
    );
    ok(
        &f,
        &[
            "--owner",
            "carol",
            "task",
            "append",
            &id,
            "stamped",
            "--timestamp",
        ],
    );
    assert!(bytes(&f, &id).contains(" — carol\nstamped"));
}

#[test]
fn append_json_reports_the_status() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    let value = json(&ok(&f, &["--json", "task", "append", &id, "x"]));
    assert_eq!(value["id"], Json::String(id));
    assert_eq!(value["status"], Json::String("open".into()));
}

// ---------------------------------------------------------------------------------------
// task claim / release
// ---------------------------------------------------------------------------------------

#[test]
fn claim_is_an_atomic_test_and_set() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    assert_eq!(ok(&f, &["task", "claim", &id]), format!("claimed {id}"));
    let text = bytes(&f, &id);
    assert!(text.contains("status: claimed"));
    assert!(text.contains("claimed_by: test-agent"));
    // A claim never moves the file.
    assert_eq!(task_path(&f, &id), format!("tasks/open/{id}.md"));
}

#[test]
fn cli_task_claim_accepts_session_flags() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    assert_eq!(
        ok(
            &f,
            &[
                "task",
                "claim",
                &id,
                "--harness",
                "codex",
                "--session",
                "s-1",
                "--label",
                "me"
            ]
        ),
        format!("claimed {id}")
    );
    let text = bytes(&f, &id);
    assert!(text.contains("claim_harness: codex"), "{text}");
    assert!(text.contains("claim_session: s-1"), "{text}");
    assert!(text.contains("claim_label: me"), "{text}");
    ok(
        &f,
        &[
            "task",
            "release",
            &id,
            "--harness",
            "codex",
            "--session",
            "s-1",
        ],
    );
    assert!(!bytes(&f, &id).contains("claim_session"));
    // A harness without a session teaches the corrected call.
    let id2 = new_task(&f, &["U"]);
    let (_, stderr, code) = run(&f, &["task", "claim", &id2, "--harness", "codex"]);
    assert_ne!(code, 0);
    assert!(stderr.contains("session"), "{stderr}");
}

#[test]
fn claim_accepts_owner_before_the_verb() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    // Issue #71: the global side is the spelling the README documents for `--owner`.
    assert_eq!(
        ok(&f, &["--owner", "comet", "task", "claim", &id]),
        format!("claimed {id}")
    );
    let text = bytes(&f, &id);
    assert!(text.contains("status: claimed"));
    assert!(text.contains("claimed_by: comet"));
    assert!(text.contains("owner: test-agent"));
}

#[test]
fn claim_rejects_owner_after_the_verb() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    // The other half of #71: `claim` does not declare an `--owner` of its own, so the trailing
    // spelling is exit 2. The README states this rather than promising either side.
    let out = f
        .cmd()
        .args(["task", "claim", &id, "--owner", "comet"])
        .output()
        .expect("run task claim");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unexpected argument"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        bytes(&f, &id).contains("claimed_by: null"),
        "the claim must not run"
    );
}

#[test]
fn owner_on_both_sides_is_the_actor_and_the_reassignment() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    // `task update` declares its own `--owner`. The global spelling is the acting identity and
    // the trailing one is the reassignment; they are two arguments, not a conflict.
    ok(
        &f,
        &[
            "--owner", "alice", "task", "update", &id, "--owner", "comet",
        ],
    );
    assert!(bytes(&f, &id).contains("owner: comet"));

    // The global spelling alone never reassigns (`task update` folds None into the actor).
    ok(
        &f,
        &["--owner", "alice", "task", "update", &id, "--tags", "x"],
    );
    assert!(bytes(&f, &id).contains("owner: comet"));
}

#[test]
fn owner_matches_the_owner_field_while_mine_covers_the_claim() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "comet", "task", "claim", &id]);
    // The creator is still `test-agent` and `--owner` is an exact `owner` match, so this is
    // empty even though comet holds the claim. `--mine` is the owner-or-claimed_by lens against
    // the acting identity, so the same invocation with comet as the agent shows the row.
    assert_eq!(ok(&f, &["task", "list", "--owner", "comet"]), "");
    let out = f
        .cmd()
        .env("SHARDS_AGENT", "comet")
        .args(["task", "list", "--mine"])
        .output()
        .expect("run task list --mine");
    assert_eq!(out.status.code(), Some(0), "{}", out.status);
    let rows = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    assert!(rows.contains(&id), "{rows}");
}

#[test]
fn a_same_agent_reclaim_leaves_the_bytes_untouched() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["task", "claim", &id]);
    let before = bytes(&f, &id);
    ok(&f, &["task", "claim", &id]);
    assert_eq!(bytes(&f, &id), before);
}

#[test]
fn a_foreign_claim_is_exit_four_and_writes_nothing() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    let before = bytes(&f, &id);
    let (_, stderr, code) = run(&f, &["--owner", "bob", "task", "claim", &id]);
    assert_eq!(code, 4);
    assert_eq!(
        stderr.trim_end(),
        format!("task {id} already claimed by alice")
    );
    assert_eq!(bytes(&f, &id), before);
}

#[test]
fn a_claim_conflict_json_envelope_carries_the_holder() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    let (_, stderr, code) = run(&f, &["--json", "--owner", "bob", "task", "claim", &id]);
    assert_eq!(code, 4);
    let value = json(&stderr);
    assert_eq!(value["kind"], Json::String("claim_conflict".into()));
    assert_eq!(value["task_id"], Json::String(id));
    assert_eq!(value["existing_owner"], Json::String("alice".into()));
    // `retry_after_ms` is advice for a contended lock, not for a durable claim.
    assert!(value.get("retry_after_ms").is_none());
}

#[test]
fn claiming_a_terminal_task_is_a_no_op_for_anyone() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    ok(&f, &["--owner", "alice", "task", "finish", &id]);
    let before = bytes(&f, &id);
    let out = ok(&f, &["--owner", "bob", "task", "claim", &id]);
    assert_eq!(out, format!("claimed {id}"));
    assert_eq!(bytes(&f, &id), before);
    // finish never clears claimed_by.
    assert!(before.contains("claimed_by: alice"));
}

#[test]
fn claim_without_an_identity_is_exit_two() {
    let f = VaultFixture::with("[core]\nvault_path = \"{VAULT}\"\n\n[tasks]\ncollections = []\n");
    let id = new_task(&f, &["T"]);
    let (_, stderr, code) = run(&f, &["task", "claim", &id]);
    assert_eq!(code, 2);
    assert_eq!(
        stderr.trim_end(),
        "no agent identity: set [core].agent or pass --owner"
    );
}

#[test]
fn releasing_an_unclaimed_task_leaves_the_bytes_untouched() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    let before = bytes(&f, &id);
    assert_eq!(ok(&f, &["task", "release", &id]), format!("released {id}"));
    assert_eq!(bytes(&f, &id), before);
}

#[test]
fn release_needs_force_to_break_a_foreign_claim() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    let (_, _, code) = run(&f, &["--owner", "bob", "task", "release", &id]);
    assert_eq!(code, 4);
    ok(&f, &["--owner", "bob", "task", "release", &id, "--force"]);
    let text = bytes(&f, &id);
    assert!(text.contains("status: open"));
    assert!(text.contains("claimed_by: null"));
}

#[test]
fn release_note_appends_one_stamped_block_attributed_to_the_releaser() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "start"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    ok(
        &f,
        &[
            "--owner",
            "alice",
            "task",
            "release",
            &id,
            "--note",
            "handing off",
        ],
    );
    let text = bytes(&f, &id);
    assert_eq!(text.matches("handing off").count(), 1);
    assert!(text.contains(" — alice\nhanding off"), "{text}");
    assert!(text.contains("status: open"));
}

/// Age a claim by rewriting its `updated` stamp — a claim's only age signal. This is the edit
/// the issue's repro does by hand after SIGKILLing the holder.
fn age_claim(f: &VaultFixture, id: &str, stamp: &str) {
    let path = task_path(f, id);
    let text = f.read(&path);
    let aged: Vec<String> = text
        .lines()
        .map(|line| match line.strip_prefix("updated:") {
            Some(_) => format!("updated: {stamp}"),
            None => line.to_string(),
        })
        .collect();
    f.write(&path, &format!("{}\n", aged.join("\n")));
}

#[test]
fn takeover_cannot_break_a_fresh_claim() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    let before = bytes(&f, &id);

    let (_, stderr, code) = run(&f, &["--owner", "bob", "task", "claim", &id, "--takeover"]);
    assert_eq!(code, 4, "stderr={stderr}");
    assert_eq!(
        stderr.trim_end(),
        format!("task {id} already claimed by alice")
    );
    let (_, stderr, code) = run(
        &f,
        &["--owner", "bob", "task", "release", &id, "--takeover"],
    );
    assert_eq!(code, 4, "stderr={stderr}");
    assert_eq!(bytes(&f, &id), before);
}

#[test]
fn claim_takeover_recovers_an_abandoned_claim_and_records_the_holder() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "work"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    age_claim(&f, &id, "2020-01-01T00:00:00Z");

    assert_eq!(
        ok(&f, &["--owner", "bob", "task", "claim", &id, "--takeover"]),
        format!("claimed {id}")
    );
    let text = bytes(&f, &id);
    assert!(text.contains("claimed_by: bob"), "{text}");
    assert!(text.contains("status: claimed"), "{text}");
    assert!(text.contains("## Claim history"), "{text}");
    assert!(
        text.contains("took over alice's claim (last updated 2020-01-01T00:00:00Z"),
        "{text}"
    );

    // Idempotent for the new owner: a second takeover is the same-owner no-op.
    let before = bytes(&f, &id);
    ok(&f, &["--owner", "bob", "task", "claim", &id, "--takeover"]);
    assert_eq!(bytes(&f, &id), before);
}

#[test]
fn release_takeover_clears_an_abandoned_claim_and_records_the_holder() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    age_claim(&f, &id, "2020-01-01T00:00:00Z");

    assert_eq!(
        ok(
            &f,
            &["--owner", "bob", "task", "release", &id, "--takeover"]
        ),
        format!("released {id}")
    );
    let text = bytes(&f, &id);
    assert!(text.contains("status: open"), "{text}");
    assert!(text.contains("claimed_by: null"), "{text}");
    assert!(
        text.contains("released alice's claim (last updated 2020-01-01T00:00:00Z"),
        "{text}"
    );

    // The task is unclaimed now, so the retry is the unclaimed no-op.
    let before = bytes(&f, &id);
    ok(
        &f,
        &["--owner", "bob", "task", "release", &id, "--takeover"],
    );
    assert_eq!(bytes(&f, &id), before);
}

#[test]
fn task_list_marks_a_stale_claim_recoverable() {
    let f = VaultFixture::new();
    let stale = new_task(&f, &["Abandoned"]);
    let fresh = new_task(&f, &["Live"]);
    ok(&f, &["--owner", "alice", "task", "claim", &stale]);
    ok(&f, &["--owner", "bob", "task", "claim", &fresh]);
    age_claim(&f, &stale, "2020-01-01T00:00:00Z");

    let listed = json(&ok(&f, &["--json", "task", "list", "--status", "claimed"]));
    let rows = listed["tasks"].as_array().expect("tasks array");
    let stale_row = rows
        .iter()
        .find(|row| row["id"] == Json::String(stale.clone()))
        .expect("the stale row");
    let fresh_row = rows
        .iter()
        .find(|row| row["id"] == Json::String(fresh.clone()))
        .expect("the fresh row");
    assert_eq!(stale_row["claim_recoverable"], Json::Bool(true));
    // A live claim keeps its pre-change shape: no marker key at all.
    assert!(fresh_row.get("claim_recoverable").is_none());

    let human = ok(&f, &["task", "list", "--status", "claimed"]);
    let stale_line = human
        .lines()
        .find(|line| line.starts_with(&format!("{stale}\t")))
        .expect("the stale line");
    assert!(
        stale_line.ends_with("\t(stale claim: takeover available)"),
        "{stale_line}"
    );
    let fresh_line = human
        .lines()
        .find(|line| line.starts_with(&format!("{fresh}\t")))
        .expect("the fresh line");
    assert_eq!(fresh_line.matches('\t').count(), 5, "{fresh_line}");
}

#[test]
fn a_stale_claim_survives_an_append_that_resets_the_window() {
    // `updated` is the claim's only age signal, so any write to the task restarts the clock.
    // That is the documented cost of the no-new-field route; the takeover gate must honour it.
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "claim", &id]);
    age_claim(&f, &id, "2020-01-01T00:00:00Z");
    ok(
        &f,
        &["--owner", "alice", "task", "append", &id, "still here"],
    );

    let (_, _, code) = run(&f, &["--owner", "bob", "task", "claim", &id, "--takeover"]);
    assert_eq!(code, 4);
}

// ---------------------------------------------------------------------------------------
// task finish / cancel
// ---------------------------------------------------------------------------------------

#[test]
fn finish_writes_an_outcome_section_and_moves_the_file() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "Original body."]);
    let out = ok(
        &f,
        &[
            "--owner",
            "alice",
            "task",
            "finish",
            &id,
            "--outcome",
            "Shipped.",
        ],
    );
    assert_eq!(out, format!("finished {id}"));
    assert_eq!(task_path(&f, &id), format!("tasks/done/{id}.md"));
    let text = bytes(&f, &id);
    assert!(text.contains("status: done"));
    assert!(text.contains("Original body.\n\n## Outcome\n\n"), "{text}");
    assert!(text.trim_end().ends_with(" — alice\nShipped."), "{text}");
}

#[test]
fn cancel_writes_a_cancelled_section() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    let out = ok(&f, &["task", "cancel", &id, "--reason", "not needed"]);
    assert_eq!(out, format!("cancelled {id}"));
    let text = bytes(&f, &id);
    assert!(text.contains("status: cancelled"));
    assert!(text.contains("## Cancelled\n\n"));
    assert!(text.trim_end().ends_with(" — test-agent\nnot needed"));
}

#[test]
fn a_second_terminal_call_is_a_pure_no_op() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["task", "finish", &id, "--outcome", "one"]);
    let before = bytes(&f, &id);
    ok(&f, &["task", "finish", &id, "--outcome", "two"]);
    assert_eq!(bytes(&f, &id), before);
    // A cross-transition is refused as a no-op too.
    ok(&f, &["task", "cancel", &id]);
    assert_eq!(bytes(&f, &id), before);
    assert_eq!(before.matches("## Outcome").count(), 1);
    assert!(!before.contains("## Cancelled"));
}

#[test]
fn a_crash_stranded_terminal_file_is_reconciled_into_done() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    // Simulate a crash between the in-place write and the rename: both the frontmatter and
    // the managed line are written by the same `persist`, so a stranded file says done twice.
    let stranded = f
        .read(&format!("tasks/open/{id}.md"))
        .replace("status: open", "status: done")
        .replace("- [ ] T", "- [x] T");
    f.write(&format!("tasks/open/{id}.md"), &stranded);
    ok(&f, &["task", "finish", &id]);
    assert_eq!(task_path(&f, &id), format!("tasks/done/{id}.md"));
    assert!(!f.files().contains(&format!("tasks/open/{id}.md")));
    // No second section was appended by the reconcile.
    assert!(!bytes(&f, &id).contains("## Outcome"));
}

#[test]
fn finish_with_no_outcome_is_heading_plus_stamp_only() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["--owner", "alice", "task", "finish", &id]);
    let text = bytes(&f, &id);
    let body = text.rsplit("---\n").next().unwrap_or_default();
    let lines: Vec<&str> = body.trim().lines().collect();
    // The managed task line leads the body; the outcome section follows it.
    assert!(
        lines.first().is_some_and(|l| l.starts_with("- [x] T ")),
        "{lines:?}"
    );
    assert_eq!(lines.get(1).copied(), Some(""));
    assert_eq!(lines.get(2).copied(), Some("## Outcome"));
    assert_eq!(lines.get(3).copied(), Some(""));
    assert!(lines
        .get(4)
        .copied()
        .unwrap_or_default()
        .ends_with(" — alice"));
    assert_eq!(lines.len(), 5);
}

#[test]
fn finish_reports_the_newly_unblocked_dependents() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A"]);
    let b = new_task(&f, &["B", "--blocked-by", &a]);
    let (stdout, stderr, code) = run(&f, &["task", "finish", &a]);
    assert_eq!(code, 0);
    assert_eq!(stdout.trim_end(), format!("finished {a}"));
    assert_eq!(stderr.trim_end(), format!("unblocked: {b}"));

    let a2 = new_task(&f, &["A2"]);
    let b2 = new_task(&f, &["B2", "--blocked-by", &a2]);
    let value = json(&ok(&f, &["--json", "task", "cancel", &a2]));
    let keys: Vec<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["id", "status", "unblocked", "updated"]);
    assert_eq!(value["unblocked"], serde_json::json!([b2]));
}

#[test]
fn the_unblocked_notice_is_suppressed_by_quiet() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A"]);
    new_task(&f, &["B", "--blocked-by", &a]);
    let (stdout, stderr, code) = run(&f, &["--quiet", "task", "finish", &a]);
    assert_eq!(code, 0);
    assert_eq!(stdout.trim_end(), a);
    assert_eq!(stderr, "");
}

// ---------------------------------------------------------------------------------------
// task get
// ---------------------------------------------------------------------------------------

#[test]
fn get_prints_the_meta_lines_then_ready_then_the_preview() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "the body", "--priority", "high"]);
    let out = ok(&f, &["task", "get", &id]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 20, "{out}");
    assert_eq!(
        lines
            .iter()
            .take(17)
            .map(|l| l.split(':').next().unwrap_or(""))
            .collect::<Vec<_>>(),
        [
            "id",
            "type",
            "title",
            "status",
            "priority",
            "owner",
            "claimed_by",
            "project",
            "tags",
            "blocks",
            "blocked_by",
            "created",
            "updated",
            "related",
            "created_by",
            "updated_by",
            "line_digest"
        ]
    );
    assert_eq!(lines.get(17).copied(), Some("ready: true"));
    assert_eq!(lines.get(18).copied(), Some(""));
    assert_eq!(lines.get(19).copied(), Some("the body"));
}

#[test]
fn get_meta_only_drops_the_preview_and_the_body_key() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "the body"]);
    let out = ok(&f, &["task", "get", &id, "--meta-only"]);
    assert_eq!(out.lines().count(), 18);
    assert!(!out.contains("the body"));
    let value = json(&ok(&f, &["--json", "task", "get", &id, "--meta-only"]));
    assert!(value.get("body").is_none());
    assert_eq!(value["ready"], Json::Bool(true));
}

#[test]
fn get_json_is_the_frontmatter_plus_body_then_ready() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "the body"]);
    let value = json(&ok(&f, &["--json", "task", "get", &id]));
    let keys: Vec<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "id",
            "type",
            "title",
            "tags",
            "owner",
            "created",
            "updated",
            "related",
            "status",
            "priority",
            "claimed_by",
            "project",
            "blocks",
            "blocked_by",
            "created_by",
            "updated_by",
            "line_digest",
            "body",
            "ready",
            "body_sha256"
        ]
    );
    assert_eq!(value["body"], Json::String("the body".into()));
    // The token `task set-body --expect-sha256` takes back is the hash of exactly this body.
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut hasher, b"the body");
    let expected: String = sha2::Digest::finalize(hasher)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(value["body_sha256"], Json::String(expected));
}

#[test]
fn get_reports_readiness_from_the_derived_graph() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A"]);
    let b = new_task(&f, &["B", "--blocked-by", &a]);
    assert!(ok(&f, &["task", "get", &b]).contains("ready: false"));
    ok(&f, &["task", "finish", &a]);
    assert!(ok(&f, &["task", "get", &b]).contains("ready: true"));
}

#[test]
fn get_quiet_prints_the_id_but_json_wins() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    assert_eq!(ok(&f, &["--quiet", "task", "get", &id]), id);
    assert!(ok(&f, &["--json", "--quiet", "task", "get", &id]).starts_with('{'));
}

#[test]
fn get_truncates_the_preview_at_two_hundred_code_points() {
    let f = VaultFixture::new();
    let body = "é".repeat(300);
    let id = new_task(&f, &["T", "--body", &body]);
    let out = ok(&f, &["task", "get", &id]);
    let preview = out.lines().last().unwrap_or_default();
    assert_eq!(preview.chars().count(), 200);
    let out = ok(&f, &["task", "get", &id, "--full"]);
    assert_eq!(out.lines().last().unwrap_or_default().chars().count(), 300);
}

#[test]
fn get_never_resolves_a_title_slug() {
    let f = VaultFixture::new();
    new_task(&f, &["Ship it"]);
    let (_, stderr, code) = run(&f, &["task", "get", "ship-it"]);
    assert_eq!(code, 3);
    assert_eq!(stderr.trim_end(), "task not found: ship-it");
}

#[test]
fn a_corrupt_task_is_not_found_on_read_and_amend_but_still_deletable() {
    let f = VaultFixture::new();
    f.write("tasks/open/t-BAD.md", "---\n: : :\n---\n\nbroken\n");
    for args in [
        vec!["task", "get", "t-BAD"],
        vec!["task", "append", "t-BAD", "x"],
        vec!["task", "update", "t-BAD", "--title", "x"],
        vec!["task", "claim", "t-BAD"],
        vec!["task", "finish", "t-BAD"],
    ] {
        let (_, _, code) = run(&f, &args);
        assert_eq!(code, 3, "{args:?}");
    }
    // Listings skip it silently.
    assert_eq!(ok(&f, &["task", "list"]), "");
    ok(&f, &["task", "delete", "t-BAD", "--force"]);
    assert!(!f.files().contains(&"tasks/open/t-BAD.md".to_string()));
}

#[test]
fn a_not_found_json_envelope_carries_candidates() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    let (_, stderr, code) = run(&f, &["--json", "task", "get", "t-ZZZZ"]);
    assert_eq!(code, 3);
    let value = json(&stderr);
    assert_eq!(value["kind"], Json::String("not_found".into()));
    assert_eq!(
        value["message"],
        Json::String("task not found: t-ZZZZ".into())
    );
    let candidates = value["candidates"].as_array().expect("candidates");
    assert!(candidates.contains(&Json::String(id)), "{candidates:?}");
}

// ---------------------------------------------------------------------------------------
// task list
// ---------------------------------------------------------------------------------------

#[test]
fn list_rows_are_tab_separated_with_a_dash_for_an_unclaimed_holder() {
    let f = VaultFixture::new();
    let open = new_task(&f, &["Open Task"]);
    // Due and priority are visible columns, so `task list` and `task next` show the fields
    // their ordering is computed from. `title` stays last as the only free-text column.
    let held = new_task(
        &f,
        &["Held Task", "--priority", "high", "--due", "2026-03-04"],
    );
    ok(&f, &["--owner", "agent-a", "task", "claim", &held]);
    let out = ok(&f, &["task", "list", "--sort", "title"]);
    let rows: Vec<Vec<&str>> = out.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(
        rows,
        [
            vec![
                held.as_str(),
                "claimed",
                "agent-a",
                "2026-03-04",
                "high",
                "Held Task"
            ],
            vec![open.as_str(), "open", "-", "-", "-", "Open Task"],
        ]
    );
}

#[test]
fn list_json_is_a_tasks_envelope_of_full_model_dumps_with_the_true_total() {
    let f = VaultFixture::new();
    new_task(&f, &["T"]);
    let value = json(&ok(&f, &["--json", "task", "list"]));
    let rows = value["tasks"].as_array().expect("tasks array");
    assert_eq!(rows.len(), 1);
    assert_eq!(value["total"], Json::from(1));
    let keys: Vec<&str> = rows[0]
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys.first().copied(), Some("id"));
    assert_eq!(keys.len(), 17);
    assert!(keys.contains(&"line_digest"));
    assert!(!keys.contains(&"body"));
    assert!(!keys.contains(&"path"));
}

#[test]
fn list_quiet_prints_one_id_per_line() {
    let f = VaultFixture::new();
    new_task(&f, &["A"]);
    new_task(&f, &["B"]);
    let out = ok(&f, &["--quiet", "task", "list"]);
    assert_eq!(out.lines().count(), 2);
    assert!(out.lines().all(|l| l.starts_with("t-")));
}

/// Every task file on disk, not just the ones under the default cap.
fn task_file_count(f: &VaultFixture) -> usize {
    f.files()
        .into_iter()
        .filter(|p| p.starts_with("tasks/") && p.ends_with(".md"))
        .count()
}

#[test]
fn list_all_enumerates_every_task_in_the_vault() {
    // shards#72: a 25-task vault used to answer 20 rows and say nothing. `--all` is the
    // named spelling for the whole set, and its row count is the file count on disk.
    let f = VaultFixture::new();
    for n in 0..25 {
        new_task(&f, &[&format!("Task {n}")]);
    }
    assert_eq!(task_file_count(&f), 25);
    let out = ok(&f, &["--quiet", "task", "list", "--all"]);
    assert_eq!(out.lines().count(), task_file_count(&f));
    assert_eq!(out.lines().count(), 25);
    // The two spellings cannot be combined: `--all` conflicts with an explicit `--limit`.
    let (_, stderr, code) = run(&f, &["task", "list", "--all", "--limit=-1"]);
    assert_eq!(code, 2);
    assert!(
        stderr.contains("--all") && stderr.contains("--limit"),
        "{stderr}"
    );
}

#[test]
fn a_truncated_list_names_the_flag_and_carries_the_true_total() {
    let f = VaultFixture::new();
    for n in 0..25 {
        new_task(&f, &[&format!("Task {n}")]);
    }
    // Human output: 20 rows plus one stderr line that names the remedy.
    let (stdout, stderr, code) = run(&f, &["task", "list"]);
    assert_eq!(code, 0);
    assert_eq!(stdout.lines().count(), 20);
    assert_eq!(stderr.trim_end(), "showing 20 of 25 tasks — use --all");
    // `--quiet` keeps ids only and suppresses the notice.
    let (stdout, stderr, code) = run(&f, &["--quiet", "task", "list"]);
    assert_eq!(code, 0);
    assert_eq!(stdout.lines().count(), 20);
    assert_eq!(stderr, "");
    // `--json` keeps the true total beside the capped rows.
    let payload = json(&ok(&f, &["--json", "task", "list"]));
    let rows = payload["tasks"].as_array().expect("tasks array");
    assert_eq!(rows.len(), 20);
    assert_eq!(payload["total"], Json::from(25));
    assert!(payload["total"].as_u64().unwrap_or(0) > rows.len() as u64);
    // A complete result keeps the same shape and total == rows.
    let payload = json(&ok(&f, &["--json", "task", "list", "--all"]));
    let rows = payload["tasks"].as_array().expect("tasks array");
    assert_eq!(rows.len(), 25);
    assert_eq!(payload["total"], Json::from(25));
}

#[test]
fn limit_zero_is_rejected_and_names_all() {
    // Zero used to return an empty list with exit 0, which reads as "this vault is empty".
    let f = VaultFixture::new();
    new_task(&f, &["A"]);
    let (_, stderr, code) = run(&f, &["task", "list", "--limit", "0"]);
    assert_eq!(code, 2);
    assert_eq!(
        stderr.trim_end(),
        "invalid limit: 0 (use --all to list every task)"
    );
    // The JSON envelope keeps its one shape.
    let (_, stderr, code) = run(&f, &["--json", "task", "list", "--limit", "0"]);
    assert_eq!(code, 2);
    let payload: Json = serde_json::from_str(stderr.trim_end()).expect("json envelope");
    assert_eq!(payload["kind"], "validation");
    assert_eq!(
        payload["message"],
        "invalid limit: 0 (use --all to list every task)"
    );
}

#[test]
fn list_status_filter_is_a_union_and_rejects_unknowns() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A"]);
    let b = new_task(&f, &["B"]);
    ok(&f, &["task", "claim", &b]);
    let c = new_task(&f, &["C"]);
    ok(&f, &["task", "finish", &c]);
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--status", "open"])
            .lines()
            .count(),
        1
    );
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--status", "open,claimed"])
            .lines()
            .count(),
        2
    );
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--status", " , "])
            .lines()
            .count(),
        3
    );
    let (_, stderr, code) = run(&f, &["task", "list", "--status", "open,wat,nope"]);
    assert_eq!(code, 2);
    assert_eq!(
        stderr.trim_end(),
        "unknown status: wat, nope (use open, claimed, done, cancelled)"
    );
    let _ = (a, b);
}

#[test]
fn available_defaults_the_sort_to_priority_but_an_explicit_sort_wins() {
    let f = VaultFixture::new();
    let low = new_task(&f, &["low", "--priority", "low"]);
    let high = new_task(&f, &["high", "--priority", "high"]);
    let out = ok(&f, &["--quiet", "task", "list", "--available"]);
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [high.as_str(), low.as_str()]
    );
    let out = ok(
        &f,
        &[
            "--quiet",
            "task",
            "list",
            "--available",
            "--sort",
            "created",
        ],
    );
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [high.as_str(), low.as_str()]
    );
    // Without --available the default is `updated`, newest first.
    let out = ok(&f, &["--quiet", "task", "list"]);
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [high.as_str(), low.as_str()]
    );
}

#[test]
fn available_excludes_a_hand_edited_open_task_carrying_a_claim() {
    let f = VaultFixture::new();
    f.write(
        "tasks/open/t-STALE.md",
        "---\nid: t-STALE\ntype: task\ntitle: Stale\ncreated: 2026-01-01T00:00:00Z\n\
         updated: 2026-01-01T00:00:00Z\nstatus: open\nclaimed_by: ghost\n---\n\nx\n",
    );
    assert_eq!(ok(&f, &["--quiet", "task", "list"]), "t-STALE");
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--available"]), "");
    // …but --status open still shows it. That is the difference between the two.
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--status", "open"]),
        "t-STALE"
    );
}

#[test]
fn mine_with_no_identity_matches_nothing() {
    let f = VaultFixture::with("[core]\nvault_path = \"{VAULT}\"\n\n[tasks]\ncollections = []\n");
    f.write(
        "tasks/open/t-ANON.md",
        "---\nid: t-ANON\ntype: task\ntitle: Anon\ncreated: 2026-01-01T00:00:00Z\n\
         updated: 2026-01-01T00:00:00Z\nstatus: open\nowner: null\n---\n\nx\n",
    );
    assert_eq!(ok(&f, &["--quiet", "task", "list"]), "t-ANON");
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--mine"]), "");
}

#[test]
fn mine_matches_what_i_own_or_have_claimed() {
    let f = VaultFixture::new();
    let mine = new_task(&f, &["Mine"]);
    let theirs = new_task(&f, &["Theirs", "--owner", "bob"]);
    ok(&f, &["task", "claim", &theirs]);
    let out = ok(
        &f,
        &["--quiet", "task", "list", "--mine", "--sort", "title"],
    );
    assert_eq!(out.lines().count(), 2);
    let hidden = new_task(&f, &["Hidden", "--owner", "carol"]);
    let out = ok(&f, &["--quiet", "task", "list", "--mine"]);
    assert!(!out.contains(&hidden));
    assert!(out.contains(&mine));
}

#[test]
fn list_filters_by_tags_project_and_limit() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A", "--tags", "x,y", "--project", "n-P"]);
    let b = new_task(&f, &["B", "--tags", "x"]);
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--tags", "x,y"]), a);
    assert_eq!(
        ok(
            &f,
            &["--quiet", "task", "list", "--tags", "x,y", "--any-tag"]
        )
        .lines()
        .count(),
        2
    );
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--project", "n-P"]), a);
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--limit", "1"])
            .lines()
            .count(),
        1
    );
    // `--all` lifts the cap and is the one named spelling for complete enumeration;
    // `--limit 0` is a usage error (see `limit_zero_is_rejected_and_names_all`).
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--all"])
            .lines()
            .count(),
        2
    );
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--limit=-1"])
            .lines()
            .count(),
        2
    );
    let _ = b;
}

#[test]
fn since_is_a_floor_and_stale_a_ceiling() {
    let f = VaultFixture::new();
    f.write(
        "tasks/open/t-OLD.md",
        "---\nid: t-OLD\ntype: task\ntitle: Old\ncreated: 2020-01-01T00:00:00Z\n\
         updated: 2020-01-01T00:00:00Z\nstatus: open\n---\n\nx\n",
    );
    let fresh = new_task(&f, &["Fresh"]);
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--since", "7d"]), fresh);
    assert_eq!(
        ok(&f, &["--quiet", "task", "list", "--stale", "7d"]),
        "t-OLD"
    );
}

#[test]
fn an_invalid_sort_names_the_six_task_keys() {
    let f = VaultFixture::new();
    let (_, stderr, code) = run(&f, &["task", "list", "--sort", "bogus"]);
    assert_eq!(code, 2);
    assert_eq!(
        stderr.trim_end(),
        "invalid sort field: 'bogus' (use updated, created, title, priority, due, order)"
    );
}

// ---------------------------------------------------------------------------------------
// task delete
// ---------------------------------------------------------------------------------------

#[test]
fn delete_refuses_a_machine_path_without_force() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    let (_, stderr, code) = run(&f, &["--json", "task", "delete", &id]);
    assert_eq!(code, 2);
    assert!(stderr.contains("refusing to delete on a non-interactive path"));
    assert!(f.files().iter().any(|p| p.ends_with(&format!("{id}.md"))));
}

#[test]
fn delete_with_force_removes_the_file_in_any_state() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["task", "finish", &id]);
    let line = ok(&f, &["task", "delete", &id, "--force"]);
    assert!(
        line.starts_with(&format!("deleted {id} (moved to the Trash: ")),
        "{line}"
    );
    assert!(line.ends_with(&format!("{id}.md)")), "{line}");
    assert!(!f.files().iter().any(|p| p.ends_with(&format!("{id}.md"))));
    let (_, _, code) = run(&f, &["task", "delete", &id, "--force"]);
    assert_eq!(code, 3);
}

#[test]
fn delete_json_and_quiet_shapes() {
    let f = VaultFixture::new();
    let a = new_task(&f, &["A"]);
    let b = new_task(&f, &["B"]);
    let value = json(&ok(&f, &["--json", "task", "delete", &a, "--force"]));
    assert_eq!(value["id"], Json::String(a.clone()));
    assert_eq!(value["deleted"], Json::Bool(true));
    // The payload names the file in the Trash, and that is where it is.
    let trash = value["trash"]["path"].as_str().expect("trash path");
    assert!(trash.ends_with(&format!("{a}.md")), "{trash}");
    assert!(std::path::Path::new(trash).is_file(), "{trash}");
    assert_eq!(ok(&f, &["--quiet", "task", "delete", &b, "--force"]), b);
}

// ---------------------------------------------------------------------------------------
// flag placement, help and no-args
// ---------------------------------------------------------------------------------------

#[test]
fn both_flag_positions_are_byte_identical() {
    let f = VaultFixture::new();
    let id = new_task(&f, &["T", "--body", "x"]);
    for args in [
        vec!["task", "get", id.as_str()],
        vec!["task", "list"],
        vec!["task", "list", "--available"],
    ] {
        let mut left = vec!["--json"];
        left.extend_from_slice(&args);
        let mut right = args.clone();
        right.push("--json");
        assert_eq!(run(&f, &left).0, run(&f, &right).0, "{args:?}");

        let mut left = vec!["--quiet"];
        left.extend_from_slice(&args);
        let mut right = args.clone();
        right.push("--quiet");
        assert_eq!(run(&f, &left).0, run(&f, &right).0, "{args:?}");
    }
    // The idempotent no-op branches too.
    ok(&f, &["task", "claim", &id]);
    assert_eq!(
        run(&f, &["--json", "task", "claim", &id]).0,
        run(&f, &["task", "claim", &id, "--json"]).0
    );
    ok(&f, &["task", "finish", &id]);
    assert_eq!(
        run(&f, &["--json", "task", "finish", &id]).0,
        run(&f, &["task", "finish", &id, "--json"]).0
    );
}

#[test]
fn task_with_no_subcommand_prints_long_help_to_stdout_and_exits_two() {
    let f = VaultFixture::new();
    let (stdout, stderr, code) = run(&f, &["task"]);
    assert_eq!(code, 2);
    assert_eq!(stderr, "");
    for verb in [
        "new", "update", "append", "claim", "release", "finish", "cancel", "get", "list", "delete",
        "block", "unblock", "next",
    ] {
        assert!(stdout.contains(verb), "missing {verb}");
    }
}

#[test]
fn the_task_help_lists_the_subcommands_in_registration_order() {
    let f = VaultFixture::new();
    f.cmd()
        .args(["task", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Create a task"))
        .stdout(predicate::str::contains("Pick the next ready task"));
}

#[test]
fn no_failure_path_ever_prints_a_backtrace() {
    let f = VaultFixture::new();
    for args in [
        vec!["task", "get", "t-NOPE"],
        vec!["task", "new", "T", "--priority", "critical"],
        vec!["task", "list", "--sort", "bogus"],
        vec!["task", "delete", "t-NOPE", "--force"],
    ] {
        let (_, stderr, code) = run(&f, &args);
        assert_ne!(code, 0, "{args:?}");
        assert!(!stderr.contains("panicked"), "{args:?} {stderr}");
        assert!(!stderr.contains("RUST_BACKTRACE"), "{args:?} {stderr}");
        assert_eq!(stderr.lines().count(), 1, "{args:?} {stderr}");
    }
}

#[test]
fn a_missing_config_is_the_three_line_message_at_exit_two() {
    let f = VaultFixture::new();
    let out = f.bare_cmd().args(["task", "list"]).output().expect("run");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.lines().count(), 3, "{stderr}");
    assert!(stderr.starts_with("shards: no config found at"));
}

#[test]
fn a_disabled_tasks_space_is_exit_two() {
    let f = VaultFixture::with(
        "[core]\nvault_path = \"{VAULT}\"\nagent = \"a\"\n\n[tasks]\ncollections = []\n\n\
         [spaces]\ntasks = false\n",
    );
    let (_, stderr, code) = run(&f, &["task", "new", "T"]);
    assert_eq!(code, 2);
    assert_eq!(stderr.trim_end(), "space 'tasks' is disabled in [spaces]");
}

// ---------------------------------------------------------------------------------------
// the Python corpus
// ---------------------------------------------------------------------------------------

#[test]
fn the_corpus_lists_every_python_written_task() {
    let f = VaultFixture::from_corpus();
    let out = ok(&f, &["--quiet", "task", "list", "--sort", "title"]);
    let mut ids: Vec<&str> = out.lines().collect();
    ids.sort();
    assert_eq!(
        ids,
        ["t-1FN1", "t-1Z4Y", "t-99J7", "t-D0YQ", "t-LEGP", "t-TCY1"]
    );
}

#[test]
fn a_python_written_task_reads_back_with_its_typed_values() {
    let f = VaultFixture::from_corpus();
    let out = ok(&f, &["task", "get", "t-TCY1"]);
    assert!(out.contains("title: Ship it"));
    assert!(out.contains("status: open"));
    assert!(out.contains("priority: high"));
    assert!(out.contains("project: n-19EP"));
    assert!(out.contains("owner: demo-agent"));
    assert!(out.contains("tags: x"));
    // The space-separated Python timestamp is normalised to `Z` on the surface.
    assert!(
        out.contains("created: 2026-09-05T08:45:38.869914Z"),
        "{out}"
    );
    assert!(out.ends_with("Original body."), "{out}");
}

#[test]
fn a_read_never_rewrites_a_python_written_file() {
    let f = VaultFixture::from_corpus();
    let before = f.read("tasks/open/t-TCY1.md");
    ok(&f, &["task", "get", "t-TCY1"]);
    ok(&f, &["task", "list"]);
    ok(&f, &["--json", "task", "get", "t-TCY1"]);
    assert_eq!(f.read("tasks/open/t-TCY1.md"), before);
}

#[test]
fn claiming_and_finishing_a_python_written_task_works() {
    let f = VaultFixture::from_corpus();
    ok(&f, &["--owner", "demo-agent", "task", "claim", "t-TCY1"]);
    assert!(f
        .read("tasks/open/t-TCY1.md")
        .contains("claimed_by: demo-agent"));
    ok(
        &f,
        &[
            "--owner",
            "demo-agent",
            "task",
            "finish",
            "t-TCY1",
            "--outcome",
            "done",
        ],
    );
    assert!(f.files().contains(&"tasks/done/t-TCY1.md".to_string()));
    let text = f.read("tasks/done/t-TCY1.md");
    assert!(text.contains("status: done"));
    assert!(text.contains("## Outcome"));
    // The rewrite normalises the Python-era alphabetical block to declaration order; the
    // unknown keys survive, last, in their original order (overrides.md O7).
    assert!(
        text.starts_with("---\nid: t-TCY1\ntype: task\ntitle: "),
        "{text}"
    );
}

#[test]
fn a_python_written_claim_conflicts_with_a_different_agent() {
    let f = VaultFixture::from_corpus();
    let (_, stderr, code) = run(&f, &["--owner", "other", "task", "claim", "t-D0YQ"]);
    assert_eq!(code, 4);
    assert_eq!(
        stderr.trim_end(),
        "task t-D0YQ already claimed by demo-agent"
    );
}

#[test]
fn a_python_written_terminal_task_is_an_idempotent_no_op() {
    let f = VaultFixture::from_corpus();
    let done = f.read("tasks/done/t-99J7.md");
    let cancelled = f.read("tasks/done/t-1Z4Y.md");
    ok(&f, &["task", "finish", "t-99J7"]);
    ok(&f, &["task", "cancel", "t-1Z4Y"]);
    ok(&f, &["task", "claim", "t-99J7"]);
    assert_eq!(f.read("tasks/done/t-99J7.md"), done);
    assert_eq!(f.read("tasks/done/t-1Z4Y.md"), cancelled);
}

#[test]
fn the_corpus_readiness_flips_when_the_blocker_finishes() {
    let f = VaultFixture::from_corpus();
    assert!(ok(&f, &["task", "get", "t-1FN1"]).contains("ready: false"));
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--blocked"]), "t-1FN1");
    assert!(!ok(&f, &["--quiet", "task", "list", "--ready"]).contains("t-1FN1"));

    let (_, stderr, _) = run(&f, &["task", "finish", "t-TCY1"]);
    assert_eq!(stderr.trim_end(), "unblocked: t-1FN1");
    assert!(ok(&f, &["task", "get", "t-1FN1"]).contains("ready: true"));
    assert!(ok(&f, &["--quiet", "task", "list", "--ready"]).contains("t-1FN1"));
    assert_eq!(ok(&f, &["--quiet", "task", "list", "--blocked"]), "");
}

#[test]
fn the_corpus_urgent_priority_now_sorts_first_and_is_never_dropped() {
    // t-LEGP's "urgent" was a free-form legacy value; task-model-v2 makes it the top rank.
    let f = VaultFixture::from_corpus();
    assert!(ok(&f, &["task", "get", "t-LEGP"]).contains("priority: urgent"));
    let out = ok(
        &f,
        &[
            "--quiet",
            "task",
            "list",
            "--available",
            "--sort",
            "priority",
        ],
    );
    let ids: Vec<&str> = out.lines().collect();
    assert!(ids.contains(&"t-LEGP"), "{ids:?}");
    assert_eq!(ids.first().copied(), Some("t-LEGP"), "{ids:?}");
    assert_eq!(ids.get(1).copied(), Some("t-TCY1"), "{ids:?}");
}

#[test]
fn a_corpus_update_normalises_key_order_and_keeps_unknown_keys() {
    let f = VaultFixture::from_corpus();
    ok(&f, &["task", "update", "t-LEGP", "--priority", "low"]);
    let text = f.read("tasks/open/t-LEGP.md");
    assert!(text.contains("priority: low"));
    // A rewrite restores declaration order, so disk order and `--json` order agree.
    assert!(
        text.starts_with("---\nid: t-LEGP\ntype: task\ntitle: "),
        "{text}"
    );
    let keys: Vec<&str> = text
        .lines()
        .skip(1)
        .take_while(|l| *l != "---")
        .filter(|l| !l.starts_with(' ') && !l.starts_with('-'))
        .filter_map(|l| l.split_once(':').map(|(k, _)| k))
        .collect();
    let owned = [
        "id",
        "type",
        "title",
        "tags",
        "owner",
        "created",
        "updated",
        "related",
        "status",
        "priority",
        "claimed_by",
        "project",
        "blocks",
        "blocked_by",
    ];
    let seen: Vec<&str> = keys.iter().copied().filter(|k| owned.contains(k)).collect();
    let want: Vec<&str> = owned.iter().copied().filter(|k| keys.contains(k)).collect();
    assert_eq!(seen, want, "{text}");
    // Unknown keys land after every owned key, and none were dropped.
    let first_unknown = keys.iter().position(|k| !owned.contains(k));
    if let Some(i) = first_unknown {
        assert!(keys[i..].iter().all(|k| !owned.contains(k)), "{text}");
    }
    assert!(text.contains("tags:\n  - legacy\n"));
}

#[test]
fn a_status_union_filters_before_the_limit_not_after() {
    let f = VaultFixture::new();
    for n in 0..4 {
        let id = new_task(&f, &[&format!("done-{n}")]);
        ok(&f, &["task", "finish", &id]);
    }
    let open = new_task(&f, &["still open"]);
    // `updated` descending puts the four done tasks first; a limit applied after the
    // status filter must still surface the single open one.
    let out = ok(
        &f,
        &[
            "--quiet", "task", "list", "--status", "open", "--limit", "2",
        ],
    );
    assert_eq!(out, open);
    let out = ok(
        &f,
        &[
            "--quiet", "task", "list", "--status", "done", "--limit", "2",
        ],
    );
    assert_eq!(out.lines().count(), 2);
    assert_eq!(
        ok(
            &f,
            &["--quiet", "task", "list", "--status", "done", "--all"]
        )
        .lines()
        .count(),
        4
    );
    assert_eq!(
        ok(
            &f,
            &[
                "--quiet",
                "task",
                "list",
                "--status",
                "done,open",
                "--limit=-1"
            ]
        )
        .lines()
        .count(),
        5
    );
}

#[test]
fn a_blank_owner_on_update_leaves_the_recorded_owner_alone() {
    // A blank owner is no identity, so it cannot be written: `task update --owner '   '` used
    // to record `owner: "   "`, which no roster, filter or `--mine` can match. It now lands
    // exactly where an absent flag lands — the owner keeps its value.
    let f = VaultFixture::new();
    let id = new_task(&f, &["T"]);
    ok(&f, &["task", "update", &id, "--owner", "   "]);
    let text = bytes(&f, &id);
    assert!(text.contains("owner: test-agent"), "{text}");
    assert!(!text.contains("owner: \"   \""), "{text}");
}

// ---------------------------------------------------------------------------------------
// session-owned claims (library level: the CLI/MCP session arguments arrive in later tasks)
// ---------------------------------------------------------------------------------------

mod session_claims {
    use super::{age_claim, bytes, new_task};
    use crate::common::VaultFixture;
    use shards::config::load_config;
    use shards::domain::claim_session::ClaimSession;
    use shards::domain::deps;
    use shards::domain::select::Filter;
    use shards::domain::tasks;
    use shards::ShardsError;

    const SESSION_A: &str = "aaaaaaaa-1111-2222-3333-444444444444";
    const SESSION_B: &str = "bbbbbbbb-1111-2222-3333-444444444444";

    fn cfg(f: &VaultFixture) -> shards::config::Config {
        load_config(Some(&f.config), None).expect("config")
    }

    fn sess(id: &str, label: Option<&str>) -> ClaimSession {
        ClaimSession::parse("claude-code", id, label).expect("session")
    }

    fn claim(
        f: &VaultFixture,
        id: &str,
        who: &str,
        takeover: bool,
        s: Option<&ClaimSession>,
    ) -> shards::Result<()> {
        tasks::claim_session_with(&cfg(f), id, who, false, takeover, s).map(|_| ())
    }

    #[test]
    fn same_actor_other_session_gets_claim_conflict() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        claim(&f, &id, "alice", false, Some(&sess(SESSION_A, None))).unwrap();
        let before = bytes(&f, &id);
        let err = claim(&f, &id, "alice", false, Some(&sess(SESSION_B, None))).unwrap_err();
        match err {
            ShardsError::ClaimConflict { existing_owner, .. } => {
                assert_eq!(existing_owner, "alice (claude-code session aaaaaaaa)");
            }
            other => panic!("expected ClaimConflict, got {other:?}"),
        }
        assert_eq!(bytes(&f, &id), before);
    }

    #[test]
    fn same_session_retry_is_noop_byte_for_byte() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        let s = sess(SESSION_A, Some("reviewer"));
        claim(&f, &id, "alice", false, Some(&s)).unwrap();
        let before = bytes(&f, &id);
        claim(&f, &id, "alice", false, Some(&s)).unwrap();
        assert_eq!(bytes(&f, &id), before);
    }

    #[test]
    fn same_actor_without_session_is_compatible_with_held_session() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        claim(&f, &id, "alice", false, Some(&sess(SESSION_A, None))).unwrap();
        let before = bytes(&f, &id);
        claim(&f, &id, "alice", false, None).unwrap();
        assert_eq!(bytes(&f, &id), before);
    }

    #[test]
    fn a_session_less_holder_is_adopted_once_then_other_sessions_conflict() {
        let f = VaultFixture::new();
        let plain = new_task(&f, &["P"]);
        claim(&f, &plain, "alice", false, None).unwrap();
        claim(&f, &plain, "alice", false, Some(&sess(SESSION_B, None))).unwrap();
        let adopted = bytes(&f, &plain);
        assert!(
            adopted.contains(&format!("claim_session: {SESSION_B}")),
            "{adopted}"
        );
        claim(&f, &plain, "alice", false, Some(&sess(SESSION_B, None))).unwrap();
        assert_eq!(bytes(&f, &plain), adopted);
        let err = claim(&f, &plain, "alice", false, Some(&sess(SESSION_A, None))).unwrap_err();
        assert!(matches!(err, ShardsError::ClaimConflict { .. }), "{err:?}");
        assert_eq!(bytes(&f, &plain), adopted);
    }

    #[test]
    fn a_v1_claim_without_a_session_changes_only_status_claimed_by_and_updated() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        let before = bytes(&f, &id);
        claim(&f, &id, "alice", false, None).unwrap();
        let after = bytes(&f, &id);
        let (b, a): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
        let key = |l: &&str| l.split(':').next().unwrap_or_default().to_string();
        let changed: Vec<String> = a
            .iter()
            .filter(|l| !b.contains(l))
            .map(key)
            .chain(b.iter().filter(|l| !a.contains(l)).map(key))
            .collect();
        for k in &changed {
            assert!(
                ["status", "claimed_by", "updated"].contains(&k.as_str()),
                "unexpected change {k}: {after}"
            );
        }
        assert!(changed.contains(&"claimed_by".to_string()), "{after}");
        assert!(!after.contains("claim_harness") && !after.contains("claim_session"));
    }

    #[test]
    fn a_wrong_shaped_claim_session_survives_an_unrelated_write() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        claim(&f, &id, "alice", false, Some(&sess(SESSION_A, None))).unwrap();
        let rel = super::task_path(&f, &id);
        let edited = bytes(&f, &id).replace(
            &format!("claim_session: {SESSION_A}"),
            "claim_session:\n  - x\n  - y",
        );
        assert!(edited.contains("claim_session:\n  - x"), "{edited}");
        f.write(&rel, &edited);
        super::ok(&f, &["task", "update", &id, "--title", "Renamed"]);
        let after = bytes(&f, &id);
        assert!(after.contains("claim_session:\n  - x\n  - y"), "{after}");
        let listed = super::ok(&f, &["--json", "task", "list"]);
        assert!(listed.contains(&id), "{listed}");
    }

    #[test]
    fn claim_writes_four_keys_in_one_write() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        claim(
            &f,
            &id,
            "alice",
            false,
            Some(&sess(SESSION_A, Some("reviewer"))),
        )
        .unwrap();
        let text = bytes(&f, &id);
        assert!(text.contains("claimed_by: alice"), "{text}");
        assert!(text.contains("claim_harness: claude-code"), "{text}");
        assert!(
            text.contains(&format!("claim_session: {SESSION_A}")),
            "{text}"
        );
        assert!(text.contains("claim_label: reviewer"), "{text}");
        // No label: the key is omitted, not written empty.
        let bare = new_task(&f, &["B"]);
        claim(&f, &bare, "alice", false, Some(&sess(SESSION_A, None))).unwrap();
        assert!(!bytes(&f, &bare).contains("claim_label"));
    }

    #[test]
    fn release_clears_session_keys() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        let s = sess(SESSION_A, Some("reviewer"));
        claim(&f, &id, "alice", false, Some(&s)).unwrap();
        tasks::release_with(&cfg(&f), &id, "alice", false, false, Some(&s)).unwrap();
        let text = bytes(&f, &id);
        assert!(text.contains("status: open"), "{text}");
        assert!(!text.contains("claim_harness"), "{text}");
        assert!(!text.contains("claim_session"), "{text}");
        assert!(!text.contains("claim_label"), "{text}");
    }

    #[test]
    fn release_by_other_session_of_same_actor_conflicts() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        claim(&f, &id, "alice", false, Some(&sess(SESSION_A, None))).unwrap();
        let before = bytes(&f, &id);
        let err = tasks::release_with(
            &cfg(&f),
            &id,
            "alice",
            false,
            false,
            Some(&sess(SESSION_B, None)),
        )
        .unwrap_err();
        assert!(matches!(err, ShardsError::ClaimConflict { .. }), "{err:?}");
        assert_eq!(bytes(&f, &id), before);
        // An absent session stays compatible.
        tasks::release_with(&cfg(&f), &id, "alice", false, false, None).unwrap();
        assert!(bytes(&f, &id).contains("status: open"));
    }

    #[test]
    fn task_next_claim_records_session() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        let s = sess(SESSION_A, None);
        let picked = deps::next(
            &cfg(&f),
            &Filter::unbounded(),
            true,
            false,
            Some("alice"),
            Some(&s),
        )
        .unwrap()
        .unwrap();
        assert_eq!(picked.item.id, id);
        let text = bytes(&f, &id);
        assert!(text.contains("claim_harness: claude-code"), "{text}");
        assert!(
            text.contains(&format!("claim_session: {SESSION_A}")),
            "{text}"
        );
    }

    #[test]
    fn takeover_replaces_session_and_records_previous_holder() {
        let f = VaultFixture::new();
        let id = new_task(&f, &["T"]);
        claim(&f, &id, "alice", false, Some(&sess(SESSION_A, Some("old")))).unwrap();
        age_claim(&f, &id, "2020-01-01T00:00:00Z");
        claim(&f, &id, "bob", true, Some(&sess(SESSION_B, None))).unwrap();
        let text = bytes(&f, &id);
        assert!(text.contains("claimed_by: bob"), "{text}");
        assert!(
            text.contains(&format!("claim_session: {SESSION_B}")),
            "{text}"
        );
        assert!(
            !text.contains(&format!("claim_session: {SESSION_A}")),
            "{text}"
        );
        assert!(!text.contains("claim_label"), "{text}");
        assert!(text.contains("took over alice's claim"), "{text}");
    }
}
