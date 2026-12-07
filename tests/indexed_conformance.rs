//! The `indexed` adapter against the payload the real binary prints.
//!
//! Every other indexed-path test drives a fake child, and #109 shipped because the fake kept
//! printing a shape the real `indexed` had stopped printing. This file pins the decoder to a
//! **recorded** `indexed.search/1` payload (`tests/fixtures/indexed/search-1.json`, regenerated
//! by `scripts/record-indexed-envelope.sh`), and — when an `indexed` binary is reachable — runs
//! the whole path against the real thing. CI has no `indexed`, so the live test prints a skip
//! reason there; `.github/workflows/indexed-conformance.yml` runs it on demand.

mod common;

use std::path::{Path, PathBuf};
use std::process::Output;

use common::VaultFixture;
use serde_json::Value as Json;

/// The query the fixture was recorded with.
const QUERY: &str = "how do we avoid risky deploys late in the week";

/// No word in common with any memory, so only a semantic ranker can answer it.
const PARAPHRASE: &str = "shipping code right before the weekend";

/// The probe bodies, identical to `scripts/record-indexed-envelope.sh`.
const PROBE: [(&str, &str, &str); 3] = [
    (
        "m-a",
        "Friday deploys",
        "Never deploy from main on a Friday afternoon; risky deploys late in the week leave \
         nobody around to roll them back.",
    ),
    (
        "m-b",
        "Small pull requests",
        "Small pull requests get reviewed faster and revert cleanly.",
    ),
    (
        "m-c",
        "Durable markdown",
        "Markdown files in the vault are durable; indexes are derived and rebuildable.",
    ),
];

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/indexed/search-1.json")
}

fn fixture_text() -> String {
    std::fs::read_to_string(fixture_path()).expect("read tests/fixtures/indexed/search-1.json")
}

fn config(collection: &str) -> String {
    format!(
        "{}\n[search]\ncollection = \"{collection}\"\nhybrid = true\n",
        common::DEFAULT_CONFIG
    )
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn rows(out: &Output) -> Vec<Json> {
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(out));
    match serde_json::from_str::<Json>(stdout_of(out).trim_end()).expect("one JSON line") {
        Json::Array(items) => items,
        other => panic!("expected an array, got {other}"),
    }
}

fn ids(rows: &[Json]) -> Vec<String> {
    rows.iter()
        .map(|row| row["id"].as_str().unwrap_or("<foreign>").to_string())
        .collect()
}

/// `shards_search` over stdio MCP: the hits, each carrying the `mode` that answered.
fn mcp_search(cmd: &mut assert_cmd::Command, arguments: Json) -> Vec<Json> {
    let line = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": "shards_search", "arguments": arguments},
    })
    .to_string();
    let out = cmd
        .arg("mcp")
        .write_stdin(format!("{line}\n"))
        .output()
        .expect("run shards mcp");
    let text = stdout_of(&out);
    let frame: Json =
        serde_json::from_str(text.lines().next().expect("one frame")).expect("a JSON frame");
    frame["result"]["structuredContent"]["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

// ---------------------------------------------------------------- the recording

#[test]
fn the_recorded_fixture_is_an_indexed_search_1_document() {
    let stale = "tests/fixtures/indexed/search-1.json is stale: it is not an indexed.search/1 \
                 recording. Re-record it with `SHARDS_INDEXED_BIN=/path/to/indexed \
                 scripts/record-indexed-envelope.sh` (indexed >= v0.0.11)";
    let payload: Json = serde_json::from_str(&fixture_text()).expect(stale);
    assert_eq!(
        payload["schema"],
        Json::String("indexed.search/1".into()),
        "{stale}"
    );
    assert!(payload["documents"].is_array(), "{stale}");
    assert!(payload.get("results").is_none(), "{stale}");
    assert!(
        fixture_text().contains("{{ROOT}}"),
        "the probe root must be the {{{{ROOT}}}} placeholder: {stale}"
    );
}

#[test]
fn the_recorded_envelope_decodes_to_three_ranked_hits() {
    let f = VaultFixture::with(&config("probe-env"));
    for (id, _, body) in PROBE {
        f.write(&format!("memories/{id}.md"), &format!("{body}\n"));
    }
    let root = std::fs::canonicalize(&f.vault).expect("vault realpath");
    f.fake_indexed(&fixture_text().replace("{{ROOT}}", &root.display().to_string()));

    // `--threshold 0`: this pins the decode, not the floor.
    let got = rows(
        &f.cmd()
            .args(["search", QUERY, "--threshold", "0"])
            .output()
            .expect("run shards"),
    );
    let paths: Vec<&str> = got.iter().filter_map(|h| h["path"].as_str()).collect();
    assert_eq!(paths.len(), 3, "{got:?}");
    for (path, (id, _, _)) in paths.iter().zip(PROBE) {
        assert!(path.ends_with(&format!("memories/{id}.md")), "{path}");
    }
    let scores: Vec<f64> = got.iter().filter_map(|h| h["score"].as_f64()).collect();
    assert_eq!(scores.len(), 3);
    for (score, want) in scores.iter().zip([0.6813, 0.3028, 0.1891]) {
        assert!((score - want).abs() < 1e-9, "score {score} != {want}");
    }
    let recorded: Json = serde_json::from_str(&fixture_text()).expect("fixture json");
    for (hit, document) in got
        .iter()
        .zip(recorded["documents"].as_array().expect("documents"))
    {
        assert_eq!(hit["snippet"], document["hits"][0]["text"], "{hit}");
    }

    let mut cmd = f.cmd();
    let modes: Vec<Json> = mcp_search(
        &mut cmd,
        serde_json::json!({"query": QUERY, "threshold": 0}),
    )
    .iter()
    .map(|hit| hit["mode"].clone())
    .collect();
    assert_eq!(modes, vec![Json::String("indexed".into()); 3]);
}

// ---------------------------------------------------------------- the real binary

/// `id score mode` per hit, for the live test's `--nocapture` record.
fn summary(hits: &[Json]) -> String {
    let parts: Vec<String> = hits
        .iter()
        .map(|hit| {
            format!(
                "{} {:.4} {}",
                hit["id"].as_str().unwrap_or("<foreign>"),
                hit["score"].as_f64().unwrap_or(f64::NAN),
                hit["mode"].as_str().unwrap_or("-")
            )
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

/// Removes the throwaway collection however the live test ends.
struct Collection {
    bin: PathBuf,
    name: String,
}

impl Drop for Collection {
    fn drop(&mut self) {
        let _ = std::process::Command::new(&self.bin)
            .args(["index", "remove", &self.name, "--force"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[test]
fn the_real_indexed_binary_answers_through_the_adapter() {
    let Some(bin) = shards::search::indexed::binary() else {
        eprintln!("skipped: indexed binary not found (set SHARDS_INDEXED_BIN)");
        return;
    };
    let name = format!("shards-conformance-{}", std::process::id());
    let _collection = Collection {
        bin: bin.clone(),
        name: name.clone(),
    };
    let f = VaultFixture::with(&config(&name));
    for (id, title, body) in PROBE {
        f.write(
            &format!("memories/{id}.md"),
            &format!(
                "---\nid: {id}\ntype: memory\ntitle: {title}\ntags: []\nowner: test-agent\n\
                 created: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\nrelated: []\n\
                 kind: fact\nscope: shared\nimportance: 3\nsource: null\nexpires: null\n\
                 superseded_by: null\n---\n\n{body}\n"
            ),
        );
    }
    f.write(
        "notes/n-r.md",
        "---\nid: n-r\ntype: note\ntitle: Release checklist\ntags: []\n\
         created: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\n---\n\n\
         Release checklist: tag the commit, build the artifacts, publish the notes.\n",
    );
    // The real binary keeps its collections and model cache under the operator's own HOME.
    let home = std::env::var_os("HOME").unwrap_or_default();
    let cmd = || {
        let mut cmd = f.cmd();
        cmd.env("SHARDS_INDEXED_BIN", &bin)
            .env("SHARDS_INDEXED_TIMEOUT_MS", "600000")
            .env("HOME", &home);
        cmd
    };

    // `reindex` probes with `index update`, reads the real not-found envelope, and creates
    // one collection at the vault root.
    let out = cmd().arg("reindex").output().expect("run reindex");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr_of(&out), "", "the real create succeeded");

    // Ranked search answers on the indexed branch, best memory first.
    let found = mcp_search(&mut cmd(), serde_json::json!({"query": QUERY}));
    eprintln!("live: mcp search {QUERY:?} -> {}", summary(&found));
    assert!(!found.is_empty(), "indexed answered [] for {QUERY:?}");
    assert!(
        found[0]["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("memories/m-a.md")),
        "{found:?}"
    );
    assert!(
        found.iter().all(|hit| hit["mode"] == "indexed"),
        "{found:?}"
    );

    // `--space` holds on the vault-wide collection.
    let notes = rows(
        &cmd()
            .args(["search", "release steps", "--space", "notes"])
            .output()
            .expect("run search"),
    );
    eprintln!(
        "live: search \"release steps\" --space notes -> {}",
        summary(&notes)
    );
    assert_eq!(ids(&notes), ["n-r"]);

    // Recall through indexed finds the same memory the built-in ranker does where that ranker
    // can answer, and still finds it where it cannot.
    let builtin = |query: &str| {
        ids(&rows(
            &cmd()
                .args([
                    "search", query, "--space", "memories", "--engine", "builtin",
                ])
                .output()
                .expect("run builtin search"),
        ))
    };
    let recall = |query: &str| {
        ids(&rows(
            &cmd()
                .args(["memory", "recall", query])
                .output()
                .expect("run recall"),
        ))
    };
    for query in [QUERY, "avoid deploying on friday", PARAPHRASE] {
        eprintln!(
            "live: {query:?}: builtin -> {:?}, recall -> {}",
            builtin(query),
            summary(&rows(
                &cmd()
                    .args(["memory", "recall", query])
                    .output()
                    .expect("run recall"),
            ))
        );
    }
    // The built-in ranker answers [] for this phrasing, so the semantic ranker is what finds
    // the memory here.
    assert_eq!(recall(QUERY).first().map(String::as_str), Some("m-a"));
    // Both engines can answer this one, and recall surfaces the same memory first.
    let keyword = "avoid deploying on friday";
    assert_eq!(builtin(keyword).first().map(String::as_str), Some("m-a"));
    assert_eq!(recall(keyword).first(), builtin(keyword).first());
    // Only a semantic ranker reaches this one, and only with recall's own 0.15 floor on the
    // wire: `indexed`'s 0.45 default drops it.
    assert!(builtin(PARAPHRASE).is_empty());
    assert_eq!(recall(PARAPHRASE).first().map(String::as_str), Some("m-a"));
}
