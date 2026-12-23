//! The hub side of task sync: the merge rules of the design's "Sync" table and "Claims", and
//! applying them to a vault. Device texts are edited copies of what the hub itself wrote.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use shards::config::{load_config, Config};
use shards::domain::tasks::{self, NewTask, Terminal};
use shards::fm::{dump_doc, Value};
use shards::sync::merge::{merge, normalize, Merged, Side};
use shards::sync::record::{self, parse};
use shards::sync::{hub, Change, Verdict};
use shards::timefmt::Zone;

const LATER: &str = "2026-03-01T00:00:00Z";
const EARLIER: &str = "2025-01-01T00:00:00Z";

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

/// A canonical task as the hub would store it, `updated` in February 2026.
fn task(extra: &[(&str, &str)], body: &str) -> String {
    let mut meta = vec![
        ("id", "t-ABCD1234"),
        ("type", "task"),
        ("title", "Ship it"),
        ("created", "2026-01-01T00:00:00Z"),
        ("updated", "2026-02-01T00:00:00Z"),
        ("status", "open"),
    ];
    for (key, value) in extra {
        match meta.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => meta.push((key, value)),
        }
    }
    let yaml: String = meta.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
    let text = format!("---\n{yaml}---\n\n{body}\n");
    dump_doc(&normalize(&text, at(EARLIER), Zone::System).unwrap())
}

/// A later edit of a stored text: what a laptop does to its copy.
fn edit(text: &str, changes: &[(&str, &str)], append: &str) -> String {
    let mut doc = parse(text).unwrap();
    for (key, value) in changes {
        let parsed = parse(&format!("---\n{key}: {value}\n---\n")).unwrap();
        doc.meta.insert((*key).into(), parsed.meta[*key].clone());
    }
    doc.body = format!("{}{append}", doc.body);
    dump_doc(&doc)
}

fn run(base: Option<&str>, hub: &str, incoming: &str, edited: &str) -> Merged {
    let merged = merge(base, hub, incoming, at(edited), Zone::System).unwrap();
    // Every case doubles as a retry: the same change again changes nothing and finds no new loser.
    let again = merge(
        base,
        &dump_doc(&merged.doc),
        incoming,
        at(edited),
        Zone::System,
    )
    .unwrap();
    assert_eq!(dump_doc(&again.doc), dump_doc(&merged.doc), "retry");
    assert!(
        again.keep.is_none() || (again.keep, merged.keep) == (Some(Side::Incoming), again.keep),
        "retry reported a new conflict: {:?} after {:?}",
        again.keep,
        merged.keep
    );
    merged
}

fn field(merged: &Merged, key: &str) -> String {
    match merged.doc.meta.get(key) {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(Value::as_scalar_text)
            .collect::<Vec<_>>()
            .join(","),
        other => other.and_then(Value::as_scalar_text).unwrap_or_default(),
    }
}

#[test]
fn different_fields_and_set_changes_are_all_kept() {
    let base = task(&[("tags", "[a, b]"), ("x_custom", "1")], "text");
    let hub = edit(&base, &[("priority", "high"), ("tags", "[a, b, hub]")], "");
    let inc = edit(
        &base,
        &[("owner", "alice"), ("tags", "[b, mine]"), ("x_custom", "2")],
        "",
    );
    let out = run(Some(&base), &hub, &inc, LATER);
    assert_eq!(field(&out, "priority"), "high");
    assert_eq!(field(&out, "owner"), "alice");
    assert_eq!(field(&out, "x_custom"), "2");
    assert_eq!(field(&out, "tags"), "b,hub,mine");
    assert!(out.combined && out.keep.is_none());
}

#[test]
fn the_later_edit_of_one_field_wins_and_the_other_version_is_kept() {
    let base = task(&[], "text");
    let hub = edit(&base, &[("title", "Hub title")], "");
    let inc = edit(&base, &[("title", "Laptop title")], "");
    let late = run(Some(&base), &hub, &inc, LATER);
    assert_eq!(
        (field(&late, "title"), late.keep),
        ("Laptop title".into(), Some(Side::Hub))
    );
    assert!(late.doc.body.starts_with("- [ ] Laptop title"));
    let early = run(Some(&base), &hub, &inc, EARLIER);
    assert_eq!(field(&early, "updated"), "2026-02-01T00:00:00Z");
    assert_eq!(
        (field(&early, "title"), early.keep),
        ("Hub title".into(), Some(Side::Incoming))
    );
}

#[test]
fn two_appends_both_survive_and_a_resent_one_is_not_doubled() {
    let base = task(&[], "text");
    let hub = edit(&base, &[], "\n\n## Progress\n\nfrom the hub");
    let inc = edit(&base, &[], "\n\n## Progress\n\nfrom the laptop");
    let out = run(Some(&base), &hub, &inc, LATER);
    let body = &out.doc.body;
    assert!(body.find("from the hub").unwrap() < body.find("from the laptop").unwrap());
    assert!(out.keep.is_none());
    // The hub gained more since, and the request arrives again.
    let moved = edit(&dump_doc(&out.doc), &[], "\n\neven later");
    let again = run(Some(&base), &moved, &inc, LATER);
    assert_eq!(again.doc.body.matches("from the laptop").count(), 1);
}

#[test]
fn different_lines_merge_and_the_same_line_takes_the_later_edit() {
    let base = task(&[], "one\n\ntwo\n\nthree");
    let change = |from: &str, to: &str| base.replace(from, to);
    let out = run(
        Some(&base),
        &change("\none", "\nONE"),
        &change("three", "THREE"),
        LATER,
    );
    assert!(out.doc.body.contains("ONE\n\ntwo\n\nTHREE"));
    assert!(out.keep.is_none());

    let clash = run(
        Some(&base),
        &change("two", "hub"),
        &change("two", "laptop"),
        LATER,
    );
    assert!(clash.doc.body.contains("laptop") && !clash.doc.body.contains("hub"));
    assert_eq!(clash.keep, Some(Side::Hub));
}

#[test]
fn without_a_base_sets_unite_and_the_later_text_wins() {
    let hub = task(&[("tags", "[h]"), ("priority", "low")], "hub body");
    let inc = task(&[("tags", "[i]"), ("owner", "bo")], "laptop body");
    let out = run(None, &hub, &inc, LATER);
    assert_eq!(field(&out, "tags"), "h,i");
    assert_eq!(field(&out, "priority"), "low");
    assert_eq!(field(&out, "owner"), "bo");
    assert!(out.doc.body.contains("laptop body"));
    assert_eq!(out.keep, Some(Side::Hub));
}

#[test]
fn updated_takes_the_later_value_and_never_passes_the_edit_time() {
    let base = task(&[], "text");
    let hub = edit(&base, &[("priority", "high")], "");
    let fast_clock = edit(&base, &[("updated", "2099-01-01T00:00:00Z")], "\n\nnote");
    let out = run(Some(&base), &hub, &fast_clock, LATER);
    assert_eq!(field(&out, "updated"), LATER);
}

#[test]
fn a_ticked_line_an_editor_left_is_not_lost() {
    let base = task(&[], "text");
    let inc = base.replace("- [ ]", "- [x]");
    assert_ne!(inc, base);
    let hub = edit(&base, &[("priority", "high")], "");
    let out = run(Some(&base), &hub, &inc, LATER);
    assert_eq!(field(&out, "status"), "done");
    assert_eq!(field(&out, "priority"), "high");
    assert!(out.doc.body.starts_with("- [x] Ship it ✅ 2026-03-01"));
    // The digest is recomputed, so a later read does not mistake the merge for an editor's edit.
    let line = out.doc.body.lines().next().unwrap();
    assert_eq!(
        field(&out, "line_digest"),
        shards::domain::taskline::digest(line)
    );
}

#[test]
fn a_series_finished_on_both_sides_advances_once() {
    let base = task(&[("recur", "FREQ=DAILY"), ("due", "2026-02-01")], "text");
    let advanced = |done: &str| {
        let text = edit(
            &base,
            &[
                ("due", "2026-02-02"),
                ("completed", done),
                ("updated", done),
            ],
            "",
        );
        dump_doc(&normalize(&text, at(LATER), Zone::System).unwrap())
    };
    let out = run(
        Some(&base),
        &advanced("2026-02-01T08:00:00Z"),
        &advanced("2026-02-01T09:00:00Z"),
        LATER,
    );
    assert_eq!(field(&out, "due"), "2026-02-02");
    assert_eq!(field(&out, "completed"), "2026-02-01T09:00:00Z");
    assert_eq!(out.keep, None);
    // The same through an editor's tick on the laptop, after the hub already finished it.
    let ticked = base.replace("- [ ]", "- [x]");
    let out = run(
        Some(&base),
        &advanced("2026-02-01T08:00:00Z"),
        &ticked,
        "2026-02-01T09:00:00Z",
    );
    assert_eq!(field(&out, "due"), "2026-02-02");
}

#[test]
fn the_hubs_holder_wins_a_claim_race_and_the_loser_is_named() {
    let base = task(&[], "text");
    let hub = edit(&base, &[("status", "claimed"), ("claimed_by", "codex")], "");
    let inc = edit(
        &base,
        &[("status", "claimed"), ("claimed_by", "claude")],
        "",
    );
    let out = run(Some(&base), &hub, &inc, LATER);
    assert_eq!(field(&out, "claimed_by"), "codex");
    assert_eq!(out.claim_lost.as_deref(), Some("codex"));
    assert_eq!(out.keep, None);
}

#[test]
fn a_takeover_loses_when_the_holder_wrote_since() {
    let base = task(&[("status", "claimed"), ("claimed_by", "codex")], "text");
    let takeover = edit(&base, &[("claimed_by", "claude")], "");
    let worked = edit(&base, &[], "\n\nstill on it");
    let out = run(Some(&base), &worked, &takeover, LATER);
    assert_eq!(field(&out, "claimed_by"), "codex");
    assert_eq!(out.claim_lost.as_deref(), Some("codex"));
    let quiet = run(Some(&base), &base, &takeover, LATER);
    assert_eq!(
        (field(&quiet, "claimed_by"), quiet.claim_lost),
        ("claude".into(), None)
    );
}

#[test]
fn a_finished_or_cancelled_task_beats_a_claim_from_either_side() {
    let base = task(&[], "text");
    let claimed = edit(&base, &[("status", "claimed"), ("claimed_by", "codex")], "");
    let done = edit(&base, &[("status", "done"), ("completed", LATER)], "");
    let cancelled = edit(&base, &[("status", "cancelled")], "");
    for ended in [&done, &cancelled] {
        for (hub, inc) in [(ended, &claimed), (&claimed, ended)] {
            let out = run(Some(&base), hub, inc, LATER);
            assert_eq!(
                field(&out, "status"),
                field(&run(None, ended, ended, LATER), "status")
            );
        }
    }
    // Two different endings are a real conflict.
    let out = run(Some(&base), &done, &cancelled, LATER);
    assert_eq!(
        (field(&out, "status"), out.keep),
        ("cancelled".into(), Some(Side::Hub))
    );
}

#[test]
fn a_merge_that_is_no_longer_a_task_keeps_the_hubs_version() {
    let base = task(&[], "text");
    let hub = edit(&base, &[("priority", "high")], "");
    let bad = edit(&base, &[("tags", "7")], "");
    let out = merge(Some(&base), &hub, &bad, at(LATER), Zone::System).unwrap();
    assert!(record::same(
        &dump_doc(&out.doc),
        &dump_doc(&normalize(&hub, at(LATER), Zone::System).unwrap())
    ));
    assert_eq!(out.keep, Some(Side::Incoming));
}

/// A small seeded generator: enough to explore merge shapes, no dependency.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % n
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len() as u64) as usize]
    }

    /// Lines repeat on purpose: that is where line alignment is ambiguous.
    fn line(&mut self) -> String {
        self.pick(&["a", "b", "c", "", "## P", "- x"]).to_string()
    }

    fn mutate(&mut self, text: &str) -> String {
        let mut doc = parse(text).unwrap();
        for _ in 0..self.below(4) {
            let (key, value) = match self.below(8) {
                0 => ("title", self.pick(&["One", "Two"]).to_string()),
                1 => ("priority", self.pick(&["low", "high", "null"]).to_string()),
                2 => (
                    "tags",
                    self.pick(&["[]", "[a]", "[b, a]", "[c]"]).to_string(),
                ),
                3 => (
                    "status",
                    self.pick(&["open", "claimed", "done", "cancelled"])
                        .to_string(),
                ),
                4 => (
                    "claimed_by",
                    self.pick(&["null", "codex", "claude"]).to_string(),
                ),
                5 => (
                    "completed",
                    self.pick(&["2026-02-03T00:00:00Z", LATER]).to_string(),
                ),
                6 => ("claim_session", self.pick(&["s1", "s2"]).to_string()),
                _ => ("x_extra", self.pick(&["1", "2"]).to_string()),
            };
            let parsed = parse(&format!("---\n{key}: {value}\n---\n")).unwrap();
            doc.meta.insert(key.into(), parsed.meta[key].clone());
        }
        let mut lines: Vec<String> = doc.body.lines().map(str::to_string).collect();
        for _ in 0..self.below(4) {
            let index = 1 + self.below(lines.len() as u64) as usize;
            match self.below(4) {
                0 if index < lines.len() => lines[index] = self.line(),
                1 if index < lines.len() => {
                    lines.remove(index);
                }
                2 if index < lines.len() => lines.insert(index, self.line()),
                _ => {
                    lines.push(String::new());
                    lines.push(self.line());
                }
            }
        }
        if self.below(6) == 0 {
            lines[0] = lines[0].replace("- [ ]", "- [x]");
        }
        doc.body = lines.join("\n");
        dump_doc(&doc)
    }
}

#[test]
fn merging_a_change_twice_is_the_same_as_once() {
    let mut rng = Rng(7);
    for case in 0..5_000 {
        let body: Vec<String> = (0..rng.below(8)).map(|_| rng.line()).collect();
        let extra: &[(&str, &str)] = if rng.below(3) == 0 {
            &[("recur", "FREQ=DAILY"), ("due", "2026-02-01")]
        } else {
            &[]
        };
        let base = task(extra, &body.join("\n"));
        let hub_edit = rng.mutate(&base);
        let hub = dump_doc(&normalize(&hub_edit, at(LATER), Zone::System).unwrap());
        let inc = rng.mutate(&base);
        let edited = if rng.below(2) == 0 { LATER } else { EARLIER };
        let base = (rng.below(5) != 0).then_some(base.as_str());
        let outcome = std::panic::catch_unwind(|| run(base, &hub, &inc, edited));
        assert!(
            outcome.is_ok(),
            "case {case}\nbase:\n{base:?}\nhub:\n{hub}\nincoming:\n{inc}"
        );
    }
}

// Applying to a vault -------------------------------------------------------------------------

struct Vault {
    dir: tempfile::TempDir,
    cfg: Config,
}

impl Vault {
    fn new() -> Vault {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let vault = dir.path().join("vault");
        std::fs::write(
            &config,
            format!("[core]\nvault_path = {vault:?}\n[tasks]\ncollections = []\n"),
        )
        .unwrap();
        let cfg = load_config(Some(&config), None).unwrap();
        Vault { dir, cfg }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("vault/tasks").join(rel)
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }

    fn files(&self, sub: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.path(sub))
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A task made by the real verb: its id and stored text.
    fn create(&self, title: &str) -> (String, String) {
        let task = tasks::create(&self.cfg, title, NewTask::default()).unwrap();
        let text = self.read(&format!("open/{}.md", task.id));
        (task.id, text)
    }

    fn apply(&self, changes: &[Change]) -> Vec<Verdict> {
        hub::apply(&self.cfg, changes)
            .unwrap()
            .into_iter()
            .map(|o| o.verdict)
            .collect()
    }

    fn one(&self, change: &Change) -> Verdict {
        self.apply(std::slice::from_ref(change)).remove(0)
    }
}

fn change(key: &str, base: Option<&str>, text: Option<&str>) -> Change {
    Change {
        key: key.into(),
        base: base.map(Into::into),
        text: text.map(Into::into),
        edited: "2099-01-01T00:00:00Z".into(),
        deleted: None,
    }
}

#[test]
fn a_new_task_is_stored_and_sending_it_again_writes_nothing() {
    let v = Vault::new();
    let text = task(&[("updated_by", "laptop-me")], "text");
    let send = change("t-ABCD1234", None, Some(&text));
    assert_eq!(v.one(&send), Verdict::Accepted);
    assert_eq!(v.read("open/t-ABCD1234.md"), text, "stored as sent");

    // A differently formatted copy of the same record is not a change either.
    let reformatted = text.replace("updated_by: laptop-me", "updated_by: \"laptop-me\"");
    let stamp = std::fs::metadata(v.path("open/t-ABCD1234.md"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(
        v.one(&change("t-ABCD1234", None, Some(&reformatted))),
        Verdict::Accepted
    );
    let after = std::fs::metadata(v.path("open/t-ABCD1234.md"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!((v.read("open/t-ABCD1234.md"), after), (text, stamp));
}

#[test]
fn a_finish_moves_the_file_and_never_leaves_two() {
    let v = Vault::new();
    let (id, base) = v.create("Ship it");
    let done = edit(
        &base,
        &[("status", "done"), ("completed", "2026-03-01T00:00:00Z")],
        "",
    );
    v.one(&change(&id, Some(&base), Some(&done)));
    assert_eq!(v.files("open"), Vec::<String>::new());
    assert_eq!(v.files("done"), [format!("{id}.md")]);

    let stored = v.read(&format!("done/{id}.md"));
    let reopened = edit(&stored, &[("status", "open"), ("completed", "null")], "");
    v.one(&change(&id, Some(&stored), Some(&reopened)));
    assert_eq!(v.files("open"), [format!("{id}.md")]);
    assert_eq!(v.files("done"), Vec::<String>::new());
}

#[test]
fn a_conflict_keeps_one_copy_however_often_it_is_sent() {
    let v = Vault::new();
    let (id, base) = v.create("Original");
    tasks::update(
        &v.cfg,
        &id,
        tasks::UpdateTask {
            title: Some("Hub".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mine = edit(&base, &[("title", "Laptop")], "");
    let send = change(&id, Some(&base), Some(&mine));
    assert_eq!(v.one(&send), Verdict::Conflict);
    let stored = v.read(&format!("open/{id}.md"));
    assert!(stored.contains("title: Laptop"));
    let kept = v.files(".conflicts");
    assert_eq!(kept.len(), 1);
    assert!(v
        .read(&format!(".conflicts/{}", kept[0]))
        .contains("title: Hub"));
    assert_ne!(v.one(&send), Verdict::Conflict);
    assert_eq!(v.read(&format!("open/{id}.md")), stored);
    assert_eq!(v.files(".conflicts"), kept);

    // The device drops the kept version; it may do nothing else with one.
    let key = format!("conflict/{}", kept[0]);
    assert!(matches!(
        v.one(&change(&key, None, Some(&base))),
        Verdict::Invalid { .. }
    ));
    assert_eq!(v.one(&change(&key, None, None)), Verdict::Accepted);
    assert_eq!(v.one(&change(&key, None, None)), Verdict::Accepted);
    assert_eq!(v.files(".conflicts"), Vec::<String>::new());
}

#[test]
fn a_lost_claim_names_the_holder() {
    let v = Vault::new();
    let (id, base) = v.create("Ship it");
    tasks::claim(&v.cfg, &id, "codex", false).unwrap();
    let mine = edit(
        &base,
        &[("status", "claimed"), ("claimed_by", "claude")],
        "",
    );
    let send = change(&id, Some(&base), Some(&mine));
    for _ in 0..2 {
        assert_eq!(
            v.one(&send),
            Verdict::ClaimLost {
                holder: "codex".into()
            }
        );
    }
    assert!(v
        .read(&format!("open/{id}.md"))
        .contains("claimed_by: codex"));
}

#[test]
fn a_delete_applies_only_to_the_text_it_saw() {
    let v = Vault::new();
    let (id, base) = v.create("Ship it");
    tasks::append(&v.cfg, &id, "newer work", Default::default()).unwrap();
    assert_eq!(v.one(&change(&id, Some(&base), None)), Verdict::Merged);
    assert_eq!(v.one(&change(&id, None, None)), Verdict::Merged);
    let current = v.read(&format!("open/{id}.md"));
    let delete = change(&id, Some(&current), None);
    assert_eq!(v.one(&delete), Verdict::Accepted);
    assert_eq!(v.one(&delete), Verdict::Accepted);
    assert!(v.files("open").is_empty());
    assert!(!v.dir.path().join("vault/.shards/trash").exists());
}

#[test]
fn a_task_the_hub_deleted_returns_only_when_it_was_edited() {
    let v = Vault::new();
    let (id, base) = v.create("Ship it");
    let (_, finished) = {
        tasks::terminate(&v.cfg, &id, Terminal::Cancel, None, None).unwrap();
        ((), v.read(&format!("done/{id}.md")))
    };
    tasks::delete(&v.cfg, &id).unwrap();
    let after = |base: &str, text: &str| Change {
        deleted: Some(finished.clone()),
        ..change(&id, Some(base), Some(text))
    };
    assert_eq!(v.one(&after(&base, &base)), Verdict::Merged);
    assert_eq!(v.one(&after(&base, &finished)), Verdict::Merged);
    assert!(v.files("open").is_empty() && v.files("done").is_empty());
    let edited = edit(&base, &[("title", "Still wanted")], "");
    v.one(&after(&base, &edited));
    assert!(v.read(&format!("open/{id}.md")).contains("Still wanted"));
}

#[test]
fn a_second_task_with_the_same_id_gets_a_stable_new_one() {
    let v = Vault::new();
    let (id, _) = v.create("Hub task");
    let other = task(&[("id", &id), ("title", "Laptop task")], "its own work");
    let send = change(&id, None, Some(&other));
    let Verdict::Renamed { id: new } = v.one(&send) else {
        panic!("expected a rename");
    };
    assert_ne!(new, id);
    let stored = v.read(&format!("open/{new}.md"));
    assert!(stored.contains(&format!("id: {new}")) && stored.contains(&format!("🆔 {new}")));
    assert!(v.read(&format!("open/{id}.md")).contains("Hub task"));
    assert_eq!(v.one(&send), Verdict::Renamed { id: new.clone() });
    assert_eq!(v.files("open").len(), 2);
    assert_eq!(v.read(&format!("open/{new}.md")), stored);
    assert!(v.files(".conflicts").is_empty());
}

#[test]
fn hostile_and_broken_records_stay_inside_the_tasks_folder_and_fail_alone() {
    let v = Vault::new();
    let good = task(&[], "text");
    let elsewhere = task(&[("id", "t-OTHER123")], "text");
    let escaping = task(&[("id", "../../escape")], "text");
    let mut changes: Vec<Change> = [
        "../escape",
        "t-../escape",
        "t-/etc/passwd",
        "conflict/../../escape.md",
        "todoist/status",
        "n-ABCD",
        "",
    ]
    .iter()
    .flat_map(|key| [change(key, None, Some(&escaping)), change(key, None, None)])
    .collect();
    changes.push(change("t-ABCD1234", None, Some(&elsewhere)));
    changes.push(change("t-ABCD1234", None, Some("not a task")));
    changes.push(change(
        "t-ABCD1234",
        None,
        Some(&edit(&good, &[("status", "wat")], "")),
    ));
    changes.push(Change {
        edited: "yesterday".into(),
        ..change("t-ABCD1234", None, Some(&good))
    });
    let bad = changes.len();
    changes.push(change("t-ABCD1234", None, Some(&good)));
    std::fs::write(v.dir.path().join("escape.md"), "mine").unwrap();
    let verdicts = v.apply(&changes);
    for (i, verdict) in verdicts.iter().take(bad).enumerate() {
        assert!(
            matches!(verdict, Verdict::Invalid { .. }),
            "{i}: {verdict:?}"
        );
    }
    assert_eq!(verdicts[bad], Verdict::Accepted);
    assert_eq!(v.files("open"), ["t-ABCD1234.md"]);
    assert!(!v.path("escape.md").exists() && !v.dir.path().join("vault/escape.md").exists());
    assert_eq!(
        std::fs::read_to_string(v.dir.path().join("escape.md")).unwrap(),
        "mine"
    );
}

#[test]
fn a_full_batch_against_a_large_vault() {
    let v = Vault::new();
    std::fs::create_dir_all(v.path("open")).unwrap();
    let id = |n: u32| format!("t-{n:08}");
    for n in 0..5_000 {
        let text = task(&[("id", &id(n))], "text");
        std::fs::write(v.path(&format!("open/{}.md", id(n))), text).unwrap();
    }
    let changes: Vec<Change> = (0..200)
        .map(|n| {
            let base = v.read(&format!("open/{}.md", id(n)));
            let text = edit(&base, &[("priority", "high")], "\n\nmore");
            change(&id(n), Some(&base), Some(&text))
        })
        .collect();
    let started = std::time::Instant::now();
    let verdicts = v.apply(&changes);
    println!("200 changes against 5000 tasks: {:?}", started.elapsed());
    assert!(verdicts.iter().all(|v| *v == Verdict::Accepted));
    assert!(v
        .read(&format!("open/{}.md", id(0)))
        .contains("priority: high"));
}
