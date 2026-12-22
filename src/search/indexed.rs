//! The `indexed` subprocess wrapper: three argv forms, one JSON envelope in, hits out.
//!
//! Agent content is data, never shell input — every invocation is a direct `execve` with an
//! argument vector, never a shell string. Machine output is requested through the
//! `INDEXED_SIMPLE_OUTPUT` environment variable on the child (the CLI's `--simple-output`
//! flag is global-only), so the argv never carries an output flag. A missing binary, a
//! non-zero exit, a hung child or a payload this decoder does not recognise degrades to the
//! built-in engine with a notice; none of them is an error, and none of them may answer as
//! an empty indexed page.
//!
//! The decoder is coupled to the `indexed.search/1` document (`indexed >= v0.0.11`).
//! `tests/fixtures/indexed/search-1.json` is a recorded real payload and
//! `tests/indexed_conformance.rs` pins the decode against it.

use std::cmp::Ordering;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use crate::config::Config;
#[cfg(not(target_family = "wasm"))]
use crate::config::ENV_INDEXED_BIN;
use crate::domain::select::matches_filters;
use crate::fm::read_doc;
use crate::model::common::{meta_str, meta_strings, meta_time};
use crate::search::corpus::{base_filter, space_of};
use crate::search::{Hit, SearchFilter};
use crate::spaces::Space;
use crate::storage::safe_resolve;

/// The binary looked up on `PATH` when `$SHARDS_INDEXED_BIN` is unset.
pub const INDEXED_BIN: &str = "indexed";

/// The wall clock allowed per **search** invocation (deviation 12). Overridable for tests
/// through `$SHARDS_INDEXED_TIMEOUT_MS`; a value of `0` or an unparsable one falls back to this.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

/// The wall clock allowed per **ingest** invocation — `index create`/`index update`, which
/// embed and index a whole vault and are far slower than a query. `$SHARDS_INDEXED_TIMEOUT_MS`
/// still overrides it.
pub const INGEST_TIMEOUT_MS: u64 = 600_000;

/// The environment variable that overrides both wall clocks, in milliseconds.
pub const ENV_TIMEOUT_MS: &str = "SHARDS_INDEXED_TIMEOUT_MS";

/// The environment variable that puts the `indexed` CLI in machine-readable mode — its
/// `--simple-output` flag is global-only, so the child is configured through the environment
/// and the argv stays free of output flags.
pub const ENV_SIMPLE_OUTPUT: &str = "INDEXED_SIMPLE_OUTPUT";

/// How often the parent checks on a running child.
const POLL: Duration = Duration::from_millis(2);

/// The largest document count this wrapper will ask `indexed` for when it wants an
/// *unbounded* fetch.
///
/// `indexed` has no unbounded `--limit`: the value becomes `max_docs` and three times it
/// becomes `max_chunks`, so a negative value makes both caps satisfied on the first check and
/// the CLI prints a **valid empty envelope**. The wrapper therefore never puts a negative
/// limit on the wire; it sends this positive sentinel and keeps its real unbounded filter and
/// limit semantics in Rust. 1,000 documents is 100× the default page and keeps
/// `max_chunks` (3,000) under `indexed`'s own 10,000-chunk over-fetch ceiling, so the extra
/// fetch stays bounded; a vault with more than 1,000 matching candidates can still
/// under-return, which is the price of the CLI having no unbounded form.
pub const MAX_FETCH_DOCS: i64 = 1_000;

/// The `--limit` value the wrapper is allowed to put on the wire. Never negative.
///
/// A filtered query must not be pre-truncated: the rows that would fill the page are dropped
/// before the Rust filter sees them. The same applies to an explicit `--limit=-1` and to
/// `memory recall`, which always asks for every candidate.
///
/// An explicit `--space` narrower than the configured corpus is a post-fetch filter too: the
/// collection is vault-wide, so a page of `--limit N` can be eaten by hits from the other
/// spaces. The default corpus is *not* narrow, so a default search still asks for `--limit N`
/// and can under-return when a file outside `[search].spaces` (a scratch note, say) ranks
/// above the requested spaces — the same accepted tradeoff as the tag/type/owner filters.
fn indexed_fetch_limit(cfg: &Config, f: &SearchFilter) -> i64 {
    if filters_any(f) || narrower_than_corpus(cfg, f) || f.limit < 0 {
        MAX_FETCH_DOCS
    } else {
        f.limit
    }
}

/// Scores within this band are ties, and the more recently updated file wins.
pub const TIEBREAK_EPSILON: f64 = 0.02;

/// Why an `indexed` invocation did not produce output. Every variant degrades, never errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No binary on `PATH` and no `$SHARDS_INDEXED_BIN`.
    Missing,
    /// Spawned but exited non-zero, or could not be spawned.
    Failed,
    /// Still running when the wall clock ran out; the child was killed.
    Timeout,
    /// `index update <C>` reported the collection absent. The only existence probe the
    /// shipped CLI offers, so it is what routes `shards reindex` to `index create`.
    MissingCollection,
    /// Exited zero, but stdout is not a payload shape this decoder recognises — most likely
    /// an `indexed` that moved off `indexed.search/1`. Degrades loudly, never to `[]`.
    Malformed,
}

/// `parse_envelope` did not recognise the payload: not JSON, or JSON with neither a
/// `documents` nor a `results` array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseFailure;

/// One decoded document: its path, best relevance and that chunk's text.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexedHit {
    pub path: String,
    pub score: f64,
    pub snippet: Option<String>,
}

/// The `indexed` binary to run: `$SHARDS_INDEXED_BIN` (`~`-expanded) when it names an
/// executable that exists, else a `PATH` lookup.
///
/// A virtualenv install (`…/.venv/bin/indexed`) is not on `PATH`, so the variable is the
/// escape hatch; a literal `~/…` value used to reach `execve` unexpanded and always fail.
/// This never executes the binary — it is the only "is indexed installed" detection there is.
#[cfg(not(target_family = "wasm"))]
pub fn binary() -> Option<PathBuf> {
    if let Some(value) = crate::config::env_var(ENV_INDEXED_BIN) {
        let candidate = crate::spaces::expand_user(value.trim());
        if let Ok(found) = which::which(&candidate) {
            return Some(found);
        }
    }
    which::which(INDEXED_BIN).ok()
}

/// The hub cannot start a process, so ranked retrieval is always the builtin engine there.
#[cfg(target_family = "wasm")]
pub fn binary() -> Option<PathBuf> {
    None
}

/// Whether an `indexed` binary is reachable. A pure lookup.
pub fn available() -> bool {
    binary().is_some()
}

/// The wall clock for a search invocation, `$SHARDS_INDEXED_TIMEOUT_MS` or 30 s.
pub fn timeout() -> Duration {
    resolve_timeout(DEFAULT_TIMEOUT_MS)
}

/// The wall clock for an ingest invocation (`index create`/`index update`), the same
/// environment override or 600 s.
pub fn ingest_timeout() -> Duration {
    resolve_timeout(INGEST_TIMEOUT_MS)
}

/// `$SHARDS_INDEXED_TIMEOUT_MS` when set to a positive integer, else `default_ms`.
fn resolve_timeout(default_ms: u64) -> Duration {
    let ms = crate::config::env_var(ENV_TIMEOUT_MS)
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default_ms);
    Duration::from_millis(ms)
}

/// `indexed index search <query> --collection <C> --limit <N> --min-relevance <F>`.
///
/// `indexed` defaults `--min-relevance` to 0.45, above recall's own 0.15 floor, so the floor
/// is always sent. The value is clamped to `0..=1` and printed `{:.4}`; the Rust-side
/// threshold filter stays the authority, this only avoids fetching what it would drop.
pub fn search_argv(query: &str, collection: &str, limit: i64, min_relevance: f64) -> Vec<String> {
    let floor = if min_relevance.is_nan() {
        0.0
    } else {
        min_relevance.clamp(0.0, 1.0)
    };
    vec![
        "index".to_string(),
        "search".to_string(),
        query.to_string(),
        "--collection".to_string(),
        collection.to_string(),
        "--limit".to_string(),
        limit.to_string(),
        "--min-relevance".to_string(),
        format!("{floor:.4}"),
    ]
}

/// `indexed index update <C>` — a refresh is per collection; the CLI has no path-level update.
pub fn update_argv(collection: &str) -> Vec<String> {
    vec![
        "index".to_string(),
        "update".to_string(),
        collection.to_string(),
    ]
}

/// `indexed index create files --path <root> --collection <C>`.
pub fn create_argv(root: &Path, collection: &str) -> Vec<String> {
    vec![
        "index".to_string(),
        "create".to_string(),
        "files".to_string(),
        "--path".to_string(),
        root.display().to_string(),
        "--collection".to_string(),
        collection.to_string(),
    ]
}

/// Run `indexed` with `argv` on the **search** wall clock and return its stdout.
///
/// stdout is drained by a helper thread so a child that outruns the pipe buffer cannot
/// deadlock the parent; stderr is discarded, as the Python client discarded it.
pub fn run(argv: &[String]) -> Result<String, Failure> {
    run_with_timeout(argv, timeout())
}

/// Run an **ingest** invocation (`index create`/`index update`) on the ingest wall clock.
pub fn run_ingest(argv: &[String]) -> Result<String, Failure> {
    run_with_timeout(argv, ingest_timeout())
}

/// Whether a failed child's output is the shipped CLI's missing-collection error.
///
/// `index update <C>` on an absent collection is the only existence probe the CLI offers
/// (there is no "does this collection exist" query); it exits non-zero with the machine-output
/// envelope `{"status":"error","error":"Collection 'X' not found"}` on stdout.
fn is_missing_collection(text: &str) -> bool {
    matches!(
        serde_json::from_str::<Json>(text),
        Ok(Json::Object(obj))
            if matches!(obj.get("status"), Some(Json::String(s)) if s == "error")
                && matches!(obj.get("error"), Some(Json::String(e)) if e.contains("not found"))
    )
}

/// Run `indexed` with `argv` under `budget` and return its stdout.
fn run_with_timeout(argv: &[String], budget: Duration) -> Result<String, Failure> {
    let Some(bin) = binary() else {
        return Err(Failure::Missing);
    };
    let mut child = Command::new(&bin)
        .args(argv)
        .env(ENV_SIMPLE_OUTPUT, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Failure::Missing
            } else {
                Failure::Failed
            }
        })?;
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut handle) = stdout {
            let _ = handle.read_to_string(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = reader.join().unwrap_or_default();
                return if status.success() {
                    Ok(text)
                } else if is_missing_collection(&text) {
                    Err(Failure::MissingCollection)
                } else {
                    Err(Failure::Failed)
                };
            }
            Ok(None) => {}
            Err(_) => return Err(Failure::Failed),
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::Timeout);
        }
        std::thread::sleep(POLL);
    }
}

/// Decode the machine-output payload.
///
/// The primary shape is `indexed.search/1` (`indexed >= v0.0.11`): `documents[]`, each with
/// an absolute `path` (else the collection-relative `id`) and chunk-level `hits[]`. A
/// document's score is its best `hits[].relevance` (higher is better, 0..1) and its snippet is
/// that hit's `text`. `hits[].score` is squared L2 — lower is better — and is never read.
///
/// `Ok(vec![])` is a recognised empty page (including `abstained: true`); `Err` means the text
/// is not JSON, or has neither a `documents` nor a `results` array, so the caller must not
/// report it as an indexed answer. Inside a recognised shape decoding is tolerant: an entry
/// without a string path or a numeric score is skipped, a **boolean score is rejected**, an
/// integer score coerces, unknown keys are ignored, an absent or null `text` is `None` and a
/// wrong-typed one skips that hit. A leading `file://` is stripped. One document is one hit.
pub fn parse_envelope(text: &str) -> Result<Vec<IndexedHit>, ParseFailure> {
    let Ok(Json::Object(obj)) = serde_json::from_str::<Json>(text) else {
        return Err(ParseFailure);
    };
    match (obj.get("documents"), obj.get("results")) {
        (Some(Json::Array(documents)), _) => {
            if matches!(obj.get("abstained"), Some(Json::Bool(true))) {
                return Ok(Vec::new());
            }
            Ok(decode_documents(documents))
        }
        (Some(_), _) => Err(ParseFailure),
        (None, Some(Json::Array(entries))) => Ok(decode_legacy_results(entries)),
        (None, _) => Err(ParseFailure),
    }
}

/// `indexed.search/1` `documents[]`.
fn decode_documents(documents: &[Json]) -> Vec<IndexedHit> {
    let mut out: Vec<IndexedHit> = Vec::new();
    for document in documents {
        let Json::Object(document) = document else {
            continue;
        };
        let Some(raw) = document
            .get("path")
            .and_then(Json::as_str)
            .or_else(|| document.get("id").and_then(Json::as_str))
        else {
            continue;
        };
        let Some(Json::Array(hits)) = document.get("hits") else {
            continue;
        };
        let mut best: Option<(f64, Option<String>)> = None;
        for hit in hits {
            let Json::Object(hit) = hit else {
                continue;
            };
            let Some(relevance) = hit.get("relevance").and_then(Json::as_f64) else {
                continue;
            };
            let snippet = match hit.get("text") {
                None | Some(Json::Null) => None,
                Some(Json::String(s)) => Some(s.clone()),
                Some(_) => continue,
            };
            if best.as_ref().is_none_or(|(score, _)| relevance > *score) {
                best = Some((relevance, snippet));
            }
        }
        if let Some((score, snippet)) = best {
            keep_best(
                &mut out,
                IndexedHit {
                    path: strip_file_url(raw),
                    score,
                    snippet,
                },
            );
        }
    }
    out
}

/// The pre-`indexed.search/1` shape, `{"results":[{document_url, relevance|relevance_score}]}`.
///
/// Kept for one release so an `indexed` older than v0.0.11 keeps working; remove this arm
/// (and `legacy_envelope_for` with its one test) in the release after shards 0.3.
/// A v1 entry carries only `relevance_score` (squared L2, lower is better), mapped through
/// `1/(1+s)` onto the higher-is-better scale.
fn decode_legacy_results(entries: &[Json]) -> Vec<IndexedHit> {
    let mut out: Vec<IndexedHit> = Vec::new();
    for entry in entries {
        let Json::Object(entry) = entry else {
            continue;
        };
        let Some(Json::String(url)) = entry.get("document_url") else {
            continue;
        };
        let score = match entry.get("relevance").and_then(Json::as_f64) {
            Some(relevance) => relevance,
            None => {
                let Some(Json::Number(raw)) = entry.get("relevance_score") else {
                    continue;
                };
                let Some(raw) = raw.as_f64() else {
                    continue;
                };
                1.0 / (1.0 + raw.max(0.0))
            }
        };
        let snippet = match entry.get("text") {
            None | Some(Json::Null) => None,
            Some(Json::String(s)) => Some(s.clone()),
            Some(_) => continue,
        };
        keep_best(
            &mut out,
            IndexedHit {
                path: strip_file_url(url),
                score,
                snippet,
            },
        );
    }
    out
}

fn strip_file_url(raw: &str) -> String {
    raw.strip_prefix("file://").unwrap_or(raw).to_string()
}

/// A document may arrive through several chunks or entries: keep the best one, so one
/// document is one hit with its strongest score and that chunk's text.
fn keep_best(out: &mut Vec<IndexedHit>, hit: IndexedHit) {
    match out.iter_mut().find(|existing| existing.path == hit.path) {
        Some(existing) => {
            if hit.score > existing.score {
                *existing = hit;
            }
        }
        None => out.push(hit),
    }
}
/// The epsilon comparator, reproduced literally.
///
/// It is **not** a total order (it is not transitive across chained epsilon bands). That is
/// the Python behaviour and we do not "fix" it into a derived `Ord`; a stable sort makes the
/// result deterministic for any given input order.
pub fn compare(a: &Hit, b: &Hit) -> Ordering {
    if (a.score - b.score).abs() <= TIEBREAK_EPSILON {
        if a.updated != b.updated {
            return if a.updated > b.updated {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        if a.score != b.score {
            return if a.score > b.score {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        // `tech.md`: ordering is score desc, updated desc, **path asc**. The path arm was
        // missing, so two hits with the same score and the same `updated` kept whatever
        // order `indexed` emitted them in. It only refines ties; no other result moves.
        return a.path.cmp(&b.path);
    }
    if a.score > b.score {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// Whether any post-fetch filter is active, so the fetch must not be pre-truncated.
fn filters_any(f: &SearchFilter) -> bool {
    !f.tags.is_empty()
        || f.type_filter.is_some()
        || f.status.is_some()
        || f.kind.is_some()
        || f.owner.is_some()
        // `--project` filters by membership after the fetch (`search::query`), so it
        // under-returns exactly like the others unless the fetch asks for the sentinel too.
        || f.project.is_some()
}

/// Whether the requested spaces leave out a space of the configured corpus (`[search].spaces`),
/// i.e. an explicit `--space` that the vault-wide collection cannot honour by itself.
fn narrower_than_corpus(cfg: &Config, f: &SearchFilter) -> bool {
    crate::search::configured_spaces(cfg)
        .iter()
        .any(|space| !f.spaces.contains(space))
}

/// Query `indexed`, then sandbox-check, re-read and filter every hit it returned.
///
/// The emitted `path` is the sandbox-resolved realpath, the `score` is `indexed`'s own rank
/// and the `snippet` is `indexed`'s snippet (which may be absent).
pub fn search(
    cfg: &Config,
    collection: &str,
    query: &str,
    f: &SearchFilter,
    threshold: f64,
) -> Result<Vec<Hit>, Failure> {
    // Every hit `indexed` returns is re-read and re-filtered below, so asking it for exactly
    // `--limit N` under an active filter under-returns: the rows that would have filled the
    // page were never fetched. An active filter, an explicit negative limit and `memory
    // recall` all ask for the positive sentinel — `indexed` treats a negative limit as "zero
    // results", not "unbounded" — and the real limit is applied afterwards as a display cap.
    let raw = run(&search_argv(
        query,
        collection,
        indexed_fetch_limit(cfg, f),
        threshold,
    ))?;
    let decoded = parse_envelope(&raw).map_err(|ParseFailure| Failure::Malformed)?;
    let filter = base_filter(f);
    let fallback = f.spaces.first().copied().unwrap_or(Space::Notes);
    let mut hits: Vec<Hit> = Vec::new();
    for hit in decoded {
        if hit.score < threshold {
            continue;
        }
        // A collection-relative `id` is relative to the collection root, which is the vault
        // root (`reindex` creates it there) — not the first sandbox root `safe_resolve` uses.
        let candidate = Path::new(&hit.path);
        let candidate = if candidate.is_relative() {
            cfg.vault().join(candidate)
        } else {
            candidate.to_path_buf()
        };
        let Ok(path) = safe_resolve(&cfg.spaces, &candidate) else {
            continue;
        };
        let Some(doc) = read_doc(&path) else {
            continue;
        };
        if !matches_filters(&doc.meta, &filter) {
            continue;
        }
        let space = space_of(cfg, &path).unwrap_or(fallback);
        if !f.spaces.contains(&space) {
            continue;
        }
        hits.push(Hit {
            id: meta_str(&doc.meta, "id").map(str::to_string),
            r#type: meta_str(&doc.meta, "type").map(str::to_string),
            title: meta_str(&doc.meta, "title").map(str::to_string),
            score: hit.score,
            tags: meta_strings(&doc.meta, "tags"),
            owner: meta_str(&doc.meta, "owner").map(str::to_string),
            updated: meta_time(&doc.meta, "updated"),
            snippet: hit.snippet,
            path,
            space,
        });
    }
    hits.sort_by(compare);
    Ok(hits)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use crate::config::test_support::config_for;
    use chrono::{DateTime, Utc};
    use std::path::PathBuf;

    fn hit(score: f64, updated: Option<&str>) -> Hit {
        Hit {
            id: None,
            r#type: None,
            title: None,
            score,
            tags: Vec::new(),
            owner: None,
            updated: updated.map(|t| t.parse::<DateTime<Utc>>().unwrap()),
            snippet: None,
            path: PathBuf::from("/v/x.md"),
            space: Space::Notes,
        }
    }

    #[test]
    fn a_project_scope_forces_the_fetch_sentinel() {
        // `--project` is applied by `search::query` after this fetch, so it under-returns
        // unless the fetch asks for the sentinel like every other active filter.
        assert!(filters_any(&SearchFilter {
            project: Some("n-p".into()),
            ..SearchFilter::default()
        }));
        assert!(!filters_any(&SearchFilter::default()));
    }

    #[test]
    fn the_indexed_fetch_limit_is_never_negative() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        assert_eq!(indexed_fetch_limit(&cfg, &SearchFilter::default()), 10);
        assert_eq!(
            indexed_fetch_limit(
                &cfg,
                &SearchFilter {
                    limit: 0,
                    ..SearchFilter::default()
                }
            ),
            0
        );
        // `memory recall` asks for every candidate and an explicit `--limit=-1` means the
        // same thing; neither may reach `indexed`, which reads a negative as "no results".
        assert_eq!(
            indexed_fetch_limit(
                &cfg,
                &SearchFilter {
                    limit: -1,
                    ..SearchFilter::default()
                }
            ),
            MAX_FETCH_DOCS
        );
        assert_eq!(
            indexed_fetch_limit(
                &cfg,
                &SearchFilter {
                    tags: vec!["a".into()],
                    ..SearchFilter::default()
                }
            ),
            MAX_FETCH_DOCS
        );
    }

    #[test]
    fn an_explicit_narrow_space_fetches_the_sentinel_and_the_default_corpus_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        // The collection is vault-wide, so a `--space notes` page would be eaten by the other
        // spaces' hits if the fetch were pre-truncated.
        assert_eq!(
            indexed_fetch_limit(
                &cfg,
                &SearchFilter {
                    spaces: vec![Space::Notes],
                    ..SearchFilter::default()
                }
            ),
            MAX_FETCH_DOCS
        );
        // The configured corpus in another order is not narrower.
        assert_eq!(
            indexed_fetch_limit(
                &cfg,
                &SearchFilter {
                    spaces: vec![Space::Assets, Space::Memories, Space::Tasks, Space::Notes],
                    ..SearchFilter::default()
                }
            ),
            10
        );
    }

    #[test]
    fn search_argv_is_byte_exact() {
        assert_eq!(
            search_argv("hello world", "test-vault", 5, 0.15),
            [
                "index",
                "search",
                "hello world",
                "--collection",
                "test-vault",
                "--limit",
                "5",
                "--min-relevance",
                "0.1500"
            ]
        );
    }

    #[test]
    fn the_min_relevance_floor_is_clamped_to_the_unit_interval() {
        let floor = |value: f64| search_argv("q", "c", 1, value)[8].clone();
        assert_eq!(floor(0.65), "0.6500");
        assert_eq!(floor(2.0), "1.0000");
        assert_eq!(floor(-0.5), "0.0000");
        assert_eq!(floor(f64::NAN), "0.0000");
    }

    #[test]
    fn update_and_create_argv_are_byte_exact() {
        assert_eq!(update_argv("c"), ["index", "update", "c"]);
        assert_eq!(
            create_argv(Path::new("/v"), "c"),
            [
                "index",
                "create",
                "files",
                "--path",
                "/v",
                "--collection",
                "c"
            ]
        );
    }

    /// An `indexed.search/1` payload carrying `documents`.
    fn search1(documents: &str) -> String {
        format!(
            "{{\"schema\":\"indexed.search/1\",\"query\":\"q\",\"collections\":[\"c\"],\
              \"collection_errors\":[],\"documents\":[{documents}],\"abstained\":false}}"
        )
    }

    fn decode(text: &str) -> Vec<IndexedHit> {
        parse_envelope(text).expect("a recognised payload")
    }

    #[test]
    fn search1_decodes_the_best_hit_per_document() {
        let hits = decode(&search1(
            "{\"id\":\"notes/a.md\",\"path\":\"/v/notes/a.md\",\"score_kind\":\"l2_squared\",\
              \"hits\":[{\"relevance\":0.4,\"score\":1.2,\"text\":\"worse\"},\
                        {\"relevance\":0.7,\"score\":0.6,\"text\":\"best\"}]}",
        ));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "/v/notes/a.md", "path wins over id");
        assert_eq!(hits[0].score, 0.7, "the max relevance, never the l2 score");
        assert_eq!(hits[0].snippet.as_deref(), Some("best"));
    }

    #[test]
    fn search1_falls_back_to_the_id_and_strips_file_urls() {
        let hits = decode(&search1(
            "{\"id\":\"memories/m.md\",\"hits\":[{\"relevance\":0.5}]},\
             {\"path\":\"file:///v/b.md\",\"hits\":[{\"relevance\":0.5}]},\
             {\"path\":7,\"id\":\"c.md\",\"hits\":[{\"relevance\":0.5}]},\
             {\"hits\":[{\"relevance\":0.9}]}",
        ));
        let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, ["memories/m.md", "/v/b.md", "c.md"]);
        assert_eq!(hits[0].snippet, None, "an absent text is None");
    }

    #[test]
    fn search1_dedupes_a_document_listed_twice() {
        let hits = decode(&search1(
            "{\"path\":\"/v/a.md\",\"hits\":[{\"relevance\":0.3,\"text\":\"low\"}]},\
             {\"path\":\"/v/a.md\",\"hits\":[{\"relevance\":0.8,\"text\":\"high\"}]}",
        ));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].score, 0.8);
        assert_eq!(hits[0].snippet.as_deref(), Some("high"));
    }

    #[test]
    fn search1_skips_a_bad_hit_not_the_document() {
        let hits = decode(&search1(
            "{\"path\":\"/v/a.md\",\"hits\":[{\"relevance\":0.9,\"text\":7},\
                                            {\"relevance\":true},\
                                            {\"relevance\":\"x\"},\
                                            {\"relevance\":0.2,\"text\":null}]},\
             {\"path\":\"/v/b.md\",\"hits\":[]},\
             {\"path\":\"/v/c.md\",\"hits\":7},\
             {\"path\":\"/v/d.md\",\"hits\":[{\"relevance\":1}]}",
        ));
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].path, "/v/a.md");
        assert_eq!(
            hits[0].score, 0.2,
            "the wrong-typed text and the boolean were skipped"
        );
        assert_eq!(hits[0].snippet, None);
        assert_eq!(hits[1].score, 1.0, "an integer relevance coerces");
    }

    #[test]
    fn search1_empty_and_abstained_pages_are_recognised() {
        assert_eq!(parse_envelope(&search1("")), Ok(Vec::new()));
        let abstained = "{\"schema\":\"indexed.search/1\",\"documents\":\
                         [{\"path\":\"/v/a.md\",\"hits\":[{\"relevance\":0.9}]}],\
                         \"abstained\":true}";
        assert_eq!(parse_envelope(abstained), Ok(Vec::new()));
    }

    /// One chunk entry in the legacy `results`, as `--simple-output` printed it before v0.0.11.
    fn envelope(entries: &str) -> String {
        format!(
            "{{\"query\":\"q\",\"total_collections_searched\":1,\
              \"total_documents_found\":1,\"total_chunks_found\":1,\
              \"results\":[{entries}],\"collection_errors\":[]}}"
        )
    }

    #[test]
    fn the_legacy_envelope_decodes_chunk_entries_to_document_hits() {
        let hits = decode(&envelope(
            "{\"rank\":1,\"relevance\":0.9,\"relevance_score\":0.9,\"collection\":\"c\",\
              \"document_id\":\"x\",\"document_url\":\"file:///v/a.md\",\
              \"chunk_number\":1,\"text\":\"s\"}",
        ));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "/v/a.md", "file:// is stripped");
        assert_eq!(hits[0].score, 0.9, "v2 relevance is used as-is");
        assert_eq!(hits[0].snippet.as_deref(), Some("s"));
    }

    #[test]
    fn the_legacy_envelope_normalises_v1_scores_to_higher_is_better() {
        // v1 carries no `relevance`; `relevance_score` is squared L2 (lower is better), so it
        // is normalised into the same higher-is-better scale the comparator expects.
        let hits = decode(&envelope(
            "{\"rank\":1,\"relevance_score\":0.25,\"document_url\":\"/v/a.md\",\"text\":\"t\"}",
        ));
        assert_eq!(hits.len(), 1);
        assert!((hits[0].score - 1.0 / 1.25).abs() < 1e-12);
    }

    #[test]
    fn the_legacy_envelope_dedupes_documents_keeping_the_best_chunk() {
        let hits = decode(&envelope(
            "{\"rank\":1,\"relevance\":0.9,\"document_url\":\"/v/a.md\",\"text\":\"best\"},\
             {\"rank\":2,\"relevance\":0.5,\"document_url\":\"/v/a.md\",\"text\":\"worse\"}",
        ));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].score, 0.9);
        assert_eq!(hits[0].snippet.as_deref(), Some("best"));
    }

    #[test]
    fn the_legacy_envelope_skips_entries_with_a_missing_or_wrong_typed_url_or_score() {
        for entries in [
            "{\"relevance\":0.9}",                                // no url
            "{\"document_url\":7,\"relevance\":0.9}",             // url not a string
            "{\"document_url\":\"/v/a.md\"}",                     // no score at all
            "{\"document_url\":\"/v/a.md\",\"relevance\":\"x\"}", // score not a number
            "{\"document_url\":\"/v/a.md\",\"relevance\":true}",  // boolean is rejected
        ] {
            assert!(decode(&envelope(entries)).is_empty(), "{entries}");
        }
    }

    #[test]
    fn the_legacy_envelope_skips_a_wrong_typed_text_and_tolerates_its_absence() {
        assert!(decode(&envelope(
            "{\"relevance\":0.9,\"document_url\":\"/v/a.md\",\"text\":7}"
        ))
        .is_empty());
        let hits = decode(&envelope(
            "{\"relevance\":0.9,\"document_url\":\"/v/a.md\"}",
        ));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet, None);
    }

    #[test]
    fn the_legacy_envelope_coerces_an_integer_score_and_ignores_unknown_keys() {
        let hits = decode(&envelope(
            "{\"rank\":1,\"relevance\":1,\"document_url\":\"/v/a.md\",\"future\":{\"k\":1}}",
        ));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].score, 1.0);
    }

    #[test]
    fn an_unrecognised_payload_is_a_parse_failure_never_an_empty_page() {
        for text in [
            "",
            "not json",
            "[1,2]",
            "{}",
            "{\"results\":7}",
            "{\"documents\":{}}",
            "{\"documents\":7,\"results\":[]}",
            "{\"schema\":\"indexed.search/2\",\"matches\":[]}",
        ] {
            assert_eq!(parse_envelope(text), Err(ParseFailure), "{text:?}");
        }
    }

    #[test]
    fn collection_errors_never_become_hits() {
        let hits = decode(
            "{\"query\":\"q\",\"results\":[],\"collection_errors\":[{\"collection\":\"c\",\"error\":\"boom\"}]}",
        );
        assert!(hits.is_empty());
        let hits = decode(
            "{\"schema\":\"indexed.search/1\",\"documents\":[],\"collection_errors\":[{\"collection\":\"c\",\"error\":\"boom\"}]}",
        );
        assert!(hits.is_empty());
    }

    #[test]
    fn comparator_prefers_recency_inside_the_epsilon_band() {
        let recent = hit(0.90, Some("2026-06-01T00:00:00Z"));
        let older = hit(0.91, Some("2026-01-01T00:00:00Z"));
        assert_eq!(compare(&recent, &older), Ordering::Less);
        assert_eq!(compare(&older, &recent), Ordering::Greater);
    }

    #[test]
    fn comparator_prefers_score_outside_the_band() {
        let high = hit(0.95, Some("2026-01-01T00:00:00Z"));
        let low = hit(0.70, Some("2026-06-01T00:00:00Z"));
        assert_eq!(compare(&high, &low), Ordering::Less);
        assert_eq!(compare(&low, &high), Ordering::Greater);
    }

    #[test]
    fn comparator_treats_an_undated_hit_as_oldest() {
        let dated = hit(0.90, Some("2026-01-01T00:00:00Z"));
        let undated = hit(0.90, None);
        assert_eq!(compare(&dated, &undated), Ordering::Less);
    }

    #[test]
    fn comparator_is_equal_on_identical_score_and_date() {
        let a = hit(0.5, Some("2026-01-01T00:00:00Z"));
        let b = hit(0.5, Some("2026-01-01T00:00:00Z"));
        assert_eq!(compare(&a, &b), Ordering::Equal);
    }

    #[test]
    fn comparator_breaks_an_in_band_date_tie_by_score() {
        let a = hit(0.51, Some("2026-01-01T00:00:00Z"));
        let b = hit(0.50, Some("2026-01-01T00:00:00Z"));
        assert_eq!(compare(&a, &b), Ordering::Less);
    }

    #[test]
    fn the_band_edge_is_inclusive() {
        // Exactly 0.02 apart: still a tie, so the more recently updated hit wins even though
        // its score is lower.
        let a = hit(0.02, None);
        let b = hit(0.00, Some("2026-01-01T00:00:00Z"));
        assert_eq!((a.score - b.score).abs(), TIEBREAK_EPSILON);
        assert_eq!(compare(&a, &b), Ordering::Greater);
    }

    #[test]
    fn just_outside_the_band_the_higher_score_wins() {
        let a = hit(0.5, None);
        let b = hit(0.4, Some("2026-01-01T00:00:00Z"));
        assert_eq!(compare(&a, &b), Ordering::Less);
    }

    #[test]
    fn timeout_reads_the_environment_override() {
        assert!(timeout().as_millis() > 0);
    }

    #[test]
    fn the_search_and_ingest_clocks_have_distinct_defaults() {
        assert_eq!(DEFAULT_TIMEOUT_MS, 30_000, "search keeps its 30 s clock");
        assert_eq!(INGEST_TIMEOUT_MS, 600_000, "the ingest path gets 600 s");
    }

    #[test]
    fn only_the_shipped_not_found_envelope_reads_as_a_missing_collection() {
        // The shipped CLI's `index update <absent>` machine output.
        assert!(is_missing_collection(
            "{\n  \"status\": \"error\",\n  \"error\": \"Collection 'c' not found\"\n}\n"
        ));
        // Anything else is an ordinary failure, and the create fallback is not taken.
        assert!(!is_missing_collection(""));
        assert!(!is_missing_collection("not json"));
        assert!(!is_missing_collection(
            "{\"status\":\"error\",\"error\":\"disk full\"}"
        ));
        assert!(!is_missing_collection("{\"results\":[]}"));
        // The error string alone is not enough: a success payload that merely mentions the
        // phrase, or a failure that is not the envelope, must not trigger the create fallback.
        assert!(!is_missing_collection(
            "{\"status\":\"ok\",\"error\":\"Collection 'c' not found\"}"
        ));
        assert!(!is_missing_collection(
            "{\"error\":\"Collection 'c' not found\"}"
        ));
    }
}
