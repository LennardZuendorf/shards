//! Search: engine routing, the built-in ranker, and the `indexed` wrapper.
//!
//! One entry point per shape — `query` for a ranked search, `tag_pull` for a metadata pull,
//! `health` for the gate report. Routing is decided here and the reported `Mode` is always
//! the branch **actually taken**, never predicted from the gates: gates can all read healthy
//! while `indexed` exits non-zero for a runtime reason, and a gate-derived mode would
//! confidently mislabel a substring hit as ranked recall.

pub mod builtin;
pub mod corpus;
pub mod health;
pub mod indexed;
pub mod tagpull;
pub mod tokenize;

use std::collections::HashSet;
use std::path::PathBuf;

use chrono::{DateTime, Utc};

use crate::config::Config;
use crate::domain::lenses;
use crate::domain::select::parse_csv;
use crate::error::{Result, ShardsError};
use crate::fm::{read_body, Row};
use crate::spaces::Space;

/// The stderr line the built-in engine emits when it stands in for `indexed`.
pub const FALLBACK_NOTICE: &str = "search: using substring fallback (indexed unavailable)";

/// The fallback line when a collection is configured but no `indexed` binary resolves. It
/// starts with [`FALLBACK_NOTICE`] and names the escape hatch for a virtualenv install.
pub const MISSING_BINARY_NOTICE: &str = "search: using substring fallback (indexed unavailable); indexed binary not found: set SHARDS_INDEXED_BIN=/path/to/indexed (e.g. a virtualenv's bin/indexed)";

/// The fallback line when `indexed` answered with a payload the decoder does not recognise.
pub const MALFORMED_NOTICE: &str = "search: indexed returned an unrecognised payload (expected indexed.search/1, indexed >= v0.0.11); using the built-in engine";

/// The stderr line a ranked search emits when `[search].threshold` was written for the
/// legacy tiers and now also applies to the ranker's normalised score.
pub const THRESHOLD_ADVISORY: &str = "search: explicit [search].threshold applies to the ranker's normalised score (--engine substring for the legacy tiers)";

/// The branch a query actually took. Never predicted from the gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Indexed,
    Builtin,
}

impl Mode {
    /// The `mode` value in the `--health` payload.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Indexed => "indexed",
            Mode::Builtin => "fallback",
        }
    }
}

/// What `--engine` asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Engine {
    #[default]
    Auto,
    Indexed,
    Builtin,
    Substring,
}

impl Engine {
    /// Parse an `--engine` value.
    pub fn parse(value: &str) -> Result<Engine> {
        match value {
            "auto" => Ok(Engine::Auto),
            "indexed" => Ok(Engine::Indexed),
            "builtin" => Ok(Engine::Builtin),
            "substring" => Ok(Engine::Substring),
            other => Err(ShardsError::Validation(format!(
                "invalid engine: '{other}' (use auto, indexed, builtin, substring)"
            ))),
        }
    }

    /// Whether this engine bypasses the BM25 term and scores the compat tiers alone.
    pub fn is_substring(self) -> bool {
        self == Engine::Substring
    }

    /// Whether the caller pinned the built-in engine, so a fall back to it is not a degradation.
    pub fn is_explicit_builtin(self) -> bool {
        matches!(self, Engine::Builtin | Engine::Substring)
    }
}

/// The conjunctive filter a search applies, plus its routing switches.
#[derive(Clone, Debug)]
pub struct SearchFilter {
    pub spaces: Vec<Space>,
    pub type_filter: Option<String>,
    pub tags: Vec<String>,
    pub owner: Option<String>,
    pub status: Option<Vec<String>>,
    pub kind: Option<String>,
    /// `--project`: scope hits to one project's envelope. The seed resolves before any
    /// engine I/O; an unresolvable or foreign one is exit 3, never an empty page.
    pub project: Option<String>,
    pub limit: i64,
    pub threshold: Option<f64>,
    pub engine: Engine,
    pub quiet: bool,
}

impl Default for SearchFilter {
    fn default() -> Self {
        SearchFilter {
            spaces: vec![Space::Notes, Space::Tasks, Space::Memories, Space::Assets],
            type_filter: None,
            tags: Vec::new(),
            owner: None,
            status: None,
            kind: None,
            project: None,
            limit: 10,
            threshold: None,
            engine: Engine::Auto,
            quiet: false,
        }
    }
}

/// One search hit. `id`/`type`/`title` are null for foreign Markdown.
#[derive(Clone, Debug)]
pub struct Hit {
    pub id: Option<String>,
    pub r#type: Option<String>,
    pub title: Option<String>,
    pub score: f64,
    pub tags: Vec<String>,
    pub owner: Option<String>,
    pub updated: Option<DateTime<Utc>>,
    pub snippet: Option<String>,
    pub path: PathBuf,
    pub space: Space,
}

/// What an `indexed index create`/`update` attempt did. Never an error on any surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexOutcome {
    /// `[search].collection` is unset — nothing to update, nothing went wrong.
    NoCollection,
    /// `indexed` ran and exited zero.
    Ran,
    /// `indexed` was missing, exited non-zero, or timed out.
    Failed(indexed::Failure),
}

impl IndexOutcome {
    /// Whether the caller should print the `search index unavailable …` notice.
    pub fn degraded(self) -> bool {
        matches!(self, IndexOutcome::Failed(_))
    }
}

/// The longest query [`query`] and recall accept, in characters.
pub const MAX_QUERY_CHARS: usize = 1000;

/// A ranked search. Returns the hits and the branch that produced them.
pub fn query(cfg: &Config, q: &str, f: &SearchFilter) -> Result<(Vec<Hit>, Mode)> {
    query_with_bodies(cfg, q, f, false)
}

/// Remote full results retain the same authorized body snapshot used for ranking.
pub(crate) fn query_with_bodies(
    cfg: &Config,
    q: &str,
    f: &SearchFilter,
    full: bool,
) -> Result<(Vec<Hit>, Mode)> {
    // A blank `--type` / `--kind` is a usage error, never an empty page. Checked before
    // `--project` resolution, the vault walk and any `indexed` call, so every engine and both
    // surfaces answer it the same way and nothing is read for a filter that cannot match.
    corpus::reject_blank_filter(f)?;
    // Ranking costs query terms times documents, so an unbounded query would stall the
    // single-threaded hub.
    if q.chars().nth(MAX_QUERY_CHARS).is_some() {
        return Err(ShardsError::Validation(format!(
            "search query is over {MAX_QUERY_CHARS} characters"
        )));
    }
    // The `--project` scope resolves here, before any engine I/O: an unresolvable id or a
    // foreign seed is exit 3, never an empty page (product R3/R6).
    let members = project_members(cfg, f)?;
    let mut failure: Option<indexed::Failure> = None;
    if wants_indexed(cfg, f.engine) {
        if let Some(collection) = cfg.search.collection.clone() {
            // `resolve_effective_threshold` already folded an explicit `[search].threshold`
            // into `f.threshold`, so this fallback fires exactly when no threshold was
            // configured — where the nominal 0.65 must NOT apply, or every hit in the
            // 0.4–0.65 band is dropped at exit 0. Use the same floor the builtin branch
            // uses below.
            let threshold = f.threshold.unwrap_or(builtin::DEFAULT_THRESHOLD_FLOOR);
            match indexed::search(cfg, &collection, q, f, threshold) {
                Ok(mut hits) => {
                    // The scope is an active filter, so the fetch asked for the positive
                    // sentinel; the member filter runs before the display cap, never after it.
                    retain_members(&mut hits, members.as_ref());
                    apply_limit(&mut hits, f.limit);
                    return Ok((hits, Mode::Indexed));
                }
                Err(why) => failure = Some(why),
            }
        }
    }

    // The built-in engine. Both notices are emitted before any work, once per call; the
    // fallback line names why when the reason is actionable.
    if !f.engine.is_explicit_builtin() {
        notice(
            f.quiet,
            match failure {
                Some(indexed::Failure::Malformed) => MALFORMED_NOTICE,
                Some(indexed::Failure::Missing) => MISSING_BINARY_NOTICE,
                _ => FALLBACK_NOTICE,
            },
        );
    }
    if cfg.search.threshold_explicit && !f.engine.is_substring() {
        notice(f.quiet, THRESHOLD_ADVISORY);
    }

    let threshold = f.threshold.unwrap_or(builtin::DEFAULT_THRESHOLD_FLOOR);
    let docs = corpus::docs(cfg, &f.spaces);
    let mut hits = builtin::search(&docs, q, f, threshold, f.engine.is_substring());
    if full && (cfg.spaces.principal().is_some() || cfg.spaces.profile_restricted()) {
        for hit in &mut hits {
            hit.snippet = docs
                .iter()
                .find(|doc| doc.path == hit.path)
                .map(|doc| doc.body.clone());
        }
    }
    // Filter after scoring (so the ranking stays the corpus-wide one) and before the limit.
    retain_members(&mut hits, members.as_ref());
    apply_limit(&mut hits, f.limit);
    Ok((hits, Mode::Builtin))
}

/// A tag pull: metadata only, `score = 1.0`, no snippet.
pub fn tag_pull(cfg: &Config, f: &SearchFilter) -> Result<Vec<Hit>> {
    tag_pull_with_bodies(cfg, f, false)
}

pub(crate) fn tag_pull_with_bodies(cfg: &Config, f: &SearchFilter, full: bool) -> Result<Vec<Hit>> {
    // Same rule as [`query`]: a blank filter value is a usage error, decided before any read.
    corpus::reject_blank_filter(f)?;
    let Some(members) = project_members(cfg, f)? else {
        return tagpull::tag_pull_with_bodies(cfg, f, full);
    };
    // A scoped tag pull fetches unbounded and caps after the member filter, exactly like the
    // indexed branch: `select`'s own limit would truncate before the filter and under-return.
    let unbounded = SearchFilter {
        limit: -1,
        ..f.clone()
    };
    let mut hits = tagpull::tag_pull_with_bodies(cfg, &unbounded, full)?;
    retain_members(&mut hits, Some(&members));
    apply_limit(&mut hits, f.limit);
    Ok(hits)
}

/// The member-id set a `--project` scope keeps, resolved **before** any engine I/O.
///
/// The rules are [`lenses::envelope_in`]'s — one membership walk, shared with the lens, so a
/// scoped search and `shards project` cannot disagree. The set is built over the envelope's
/// spaces as this vault enables them (the lens's own default corpus): the scope is a property
/// of the project, not of `--space`. A seed that does not resolve, or that names a foreign
/// file, is `Err` here rather than a silent empty result.
fn project_members(cfg: &Config, f: &SearchFilter) -> Result<Option<HashSet<String>>> {
    let Some(project_id) = f.project.as_deref() else {
        return Ok(None);
    };
    let spaces: Vec<Space> = lenses::PROJECT_SPACES
        .iter()
        .copied()
        .filter(|space| cfg.root(*space).is_ok())
        .collect();
    if let Some(principal) = cfg.spaces.principal() {
        if let Some(id) = principal.project_id(project_id) {
            let allowed: Vec<_> = spaces
                .into_iter()
                .filter(|s| principal.allows(*s, false))
                .collect();
            return lenses::linked_members(cfg, project_id, id, &allowed).map(Some);
        }
    }
    Ok(Some(
        lenses::envelope_in(cfg, project_id, &spaces)?.member_ids(),
    ))
}

/// Keep only member hits. A hit with no id — foreign Markdown — is never a member: the
/// envelope is a set of shards ids.
fn retain_members(hits: &mut Vec<Hit>, members: Option<&HashSet<String>>) {
    let Some(members) = members else {
        return;
    };
    hits.retain(|hit| hit.id.as_deref().is_some_and(|id| members.contains(id)));
}

/// The `--health` payload.
pub fn health(cfg: &Config) -> serde_json::Value {
    health::payload(cfg)
}

/// The mode the gates *predict*. `query` reports the branch actually taken instead.
pub fn route(cfg: &Config, e: Engine) -> Mode {
    if wants_indexed(cfg, e) && cfg.search.collection.is_some() && indexed::available() {
        Mode::Indexed
    } else {
        Mode::Builtin
    }
}

/// `--threshold` wins; else `[search].threshold`, but only when it was physically present in
/// the TOML; else `None`, so the engine applies its own floor and every tier stays reachable.
pub fn resolve_effective_threshold(flag: Option<f64>, cfg: &Config) -> Option<f64> {
    match flag {
        Some(t) => Some(t),
        None if cfg.search.threshold_explicit => Some(cfg.search.threshold),
        None => None,
    }
}

/// Every corpus file as a frontmatter-only `Row`, in space order.
pub fn corpus_rows(cfg: &Config, spaces: &[Space]) -> Vec<Row> {
    corpus::rows(cfg, spaces)
}

/// Whether an `indexed` binary is reachable. A pure `PATH` / `$SHARDS_INDEXED_BIN` lookup that
/// never executes the binary.
pub fn indexed_available(cfg: &Config) -> bool {
    let _ = cfg;
    indexed::available()
}

/// Rebuild the vault's one collection. **Never fails the process**: an unreachable or failing
/// `indexed` is a degradation the caller reports, not an error.
///
/// There is no infallible `-> Result<()>` wrapper over this on purpose. One existed, and
/// both its callers tested it with `.is_err()` / `.is_ok()` — a constant — so `shards reindex`
/// never printed its unavailable notice and `watch --once --json` always reported
/// `"indexed": true`. The outcome has to reach the caller to be reported.
pub fn reindex_status(cfg: &Config) -> IndexOutcome {
    let Some(collection) = cfg.search.collection.as_deref() else {
        return IndexOutcome::NoCollection;
    };
    // Update-when-exists. `index update <C>` is the collection's incremental refresh, and the
    // only existence probe the shipped CLI offers (there is no "does it exist" query). Create
    // only when the update reports the collection absent: create PROMPTS to overwrite an
    // existing collection and shards never answers a prompt, so it must never be the first move
    // on a collection that exists. A collection has exactly one base path, so the create is
    // one call rooted at the vault (spaces are subfolders, `--space` filters at query time); a
    // per-space loop made every create after the first hit the overwrite prompt and fail.
    match indexed::run_ingest(&indexed::update_argv(collection)) {
        Ok(_) => IndexOutcome::Ran,
        Err(indexed::Failure::MissingCollection) => {
            match indexed::run_ingest(&indexed::create_argv(cfg.vault(), collection)) {
                Ok(_) => IndexOutcome::Ran,
                Err(failure) => IndexOutcome::Failed(failure),
            }
        }
        Err(failure) => IndexOutcome::Failed(failure),
    }
}

/// Refresh the collection in the index, with the outcome. Never fails the process.
///
/// The `indexed` CLI has no path-level refresh — an update is per collection — so a watched
/// path's event means "the collection behind it went stale", and the path itself only rides
/// the event, not the argv.
pub fn index_update_status(cfg: &Config) -> IndexOutcome {
    let Some(collection) = cfg.search.collection.as_deref() else {
        return IndexOutcome::NoCollection;
    };
    match indexed::run_ingest(&indexed::update_argv(collection)) {
        Ok(_) => IndexOutcome::Ran,
        Err(failure) => IndexOutcome::Failed(failure),
    }
}

/// The spaces a search reads: `--space` when given, else `[search].spaces`.
///
/// An unknown name in `--space` is exit 2; a disabled one is exit 2 with the standard
/// `space '{name}' is disabled in [spaces]`. Names coming from the config file are filtered
/// instead of fatal, so a disabled space never breaks every search in the vault.
pub fn resolve_spaces(cfg: &Config, csv: Option<&str>) -> Result<Vec<Space>> {
    match csv {
        Some(value) => {
            let mut out: Vec<Space> = Vec::new();
            for name in parse_csv(value) {
                let Some(space) = Space::from_name(&name) else {
                    return Err(ShardsError::Validation(format!(
                        "invalid space: '{name}' (use notes, tasks, memories, scratch, assets)"
                    )));
                };
                cfg.root(space)?;
                if !out.contains(&space) {
                    out.push(space);
                }
            }
            Ok(out)
        }
        None => Ok(configured_spaces(cfg)),
    }
}

/// `[search].spaces`, with unknown and disabled names dropped.
pub fn configured_spaces(cfg: &Config) -> Vec<Space> {
    let mut out: Vec<Space> = Vec::new();
    for name in &cfg.search.spaces {
        let Some(space) = Space::from_name(name) else {
            continue;
        };
        if cfg.root(space).is_ok() && !out.contains(&space) {
            out.push(space);
        }
    }
    out
}

/// Whether hits should carry the `space` key (corpus §"legacy key set").
pub fn emit_space_key(cfg: &Config, spaces: &[Space], explicit: bool) -> bool {
    corpus::emit_space_key(cfg, spaces, explicit)
}

/// Replace every snippet with the complete Markdown body, re-read from disk — what `--full`
/// means. An unreadable file yields an empty body, never an error.
pub fn fill_full_bodies(hits: &mut [Hit]) {
    for hit in hits.iter_mut() {
        hit.snippet = Some(read_body(&hit.path));
    }
}

/// `>= 0` slices, negative is unbounded — never `> 0`.
fn apply_limit(hits: &mut Vec<Hit>, limit: i64) {
    if limit >= 0 {
        hits.truncate(usize::try_from(limit).unwrap_or(0));
    }
}

/// Whether this engine setting asks for the `indexed` branch at all.
fn wants_indexed(cfg: &Config, engine: Engine) -> bool {
    if cfg.spaces.principal().is_some() || cfg.spaces.profile_restricted() {
        return false;
    }
    match engine {
        Engine::Builtin | Engine::Substring => false,
        Engine::Indexed => true,
        Engine::Auto => cfg.search.hybrid,
    }
}

/// One stderr line, suppressed by `--quiet`, never inside a payload.
fn notice(quiet: bool, text: &str) {
    if quiet {
        return;
    }
    // Through the one output surface, never straight to `stderr()`: a resident core runs this
    // verb inside `out::capture` and relays what it captured, so a direct write would reach the
    // core's own log instead of the caller that asked for the search.
    crate::cli::out::err_line(text);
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

    fn seeded() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(
            notes.join("n-1.md"),
            "---\nid: n-1\ntitle: Zebra\nupdated: 2026-06-01T00:00:00Z\n---\n\nzebra body\n",
        )
        .unwrap();
        std::fs::write(
            notes.join("n-2.md"),
            "---\nid: n-2\ntitle: Other\nupdated: 2026-05-01T00:00:00Z\n---\n\nmentions zebra\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn engine_parse_accepts_the_four_values_and_rejects_the_rest() {
        assert_eq!(Engine::parse("auto").unwrap(), Engine::Auto);
        assert_eq!(Engine::parse("indexed").unwrap(), Engine::Indexed);
        assert_eq!(Engine::parse("builtin").unwrap(), Engine::Builtin);
        assert_eq!(Engine::parse("substring").unwrap(), Engine::Substring);
        let err = Engine::parse("magic").unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid engine: 'magic' (use auto, indexed, builtin, substring)"
        );
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn mode_names_match_the_health_payload() {
        assert_eq!(Mode::Indexed.name(), "indexed");
        assert_eq!(Mode::Builtin.name(), "fallback");
    }

    #[test]
    fn threshold_resolution_is_three_way() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        assert_eq!(resolve_effective_threshold(Some(0.1), &cfg), Some(0.1));
        assert_eq!(resolve_effective_threshold(None, &cfg), None);
        cfg.search.threshold_explicit = true;
        cfg.search.threshold = 0.65;
        assert_eq!(resolve_effective_threshold(None, &cfg), Some(0.65));
        assert_eq!(resolve_effective_threshold(Some(0.2), &cfg), Some(0.2));
    }

    #[test]
    fn a_project_scope_keeps_members_only_and_resolves_before_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let notes = dir.path().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        let write = |id: &str, related: &str| {
            std::fs::write(
                notes.join(format!("{id}.md")),
                format!(
                    "---\nid: {id}\ntype: note\ntitle: {id}\ntags: []\nowner: test-agent\n\
                     created: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\n\
                     related: {related}\n---\n\nzebra body\n"
                ),
            )
            .unwrap();
        };
        write("n-p", "[]");
        write("n-linked", "[n-p]");
        write("n-other", "[]");
        let base = SearchFilter {
            spaces: vec![Space::Notes],
            engine: Engine::Substring,
            quiet: true,
            limit: -1,
            threshold: resolve_effective_threshold(None, &cfg),
            ..SearchFilter::default()
        };
        // The seed outscores the member and is still not a member of its own envelope.
        let (hits, _) = query(
            &cfg,
            "zebra",
            &SearchFilter {
                project: Some("n-p".into()),
                ..base.clone()
            },
        )
        .unwrap();
        let ids: Vec<&str> = hits.iter().filter_map(|h| h.id.as_deref()).collect();
        assert_eq!(ids, ["n-linked"]);
        // Every note still matches without the scope.
        let (all, _) = query(&cfg, "zebra", &base).unwrap();
        assert_eq!(all.len(), 3);

        // A seed that does not resolve is exit 3 before any engine work.
        let err = query(
            &cfg,
            "zebra",
            &SearchFilter {
                project: Some("n-nope".into()),
                ..base
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), 3);
        assert_eq!(err.to_string(), "project not found: n-nope");
    }

    #[test]
    fn an_unset_threshold_reaches_the_body_tier() {
        let dir = seeded();
        let cfg = config_for(dir.path());
        let f = SearchFilter {
            spaces: vec![Space::Notes],
            engine: Engine::Substring,
            quiet: true,
            limit: -1,
            threshold: resolve_effective_threshold(None, &cfg),
            ..SearchFilter::default()
        };
        let (hits, mode) = query(&cfg, "zebra", &f).unwrap();
        assert_eq!(mode, Mode::Builtin);
        let ids: Vec<&str> = hits.iter().filter_map(|h| h.id.as_deref()).collect();
        assert_eq!(ids, ["n-1", "n-2"]);
    }

    #[test]
    fn an_explicit_config_threshold_excludes_the_body_tier() {
        let dir = seeded();
        let mut cfg = config_for(dir.path());
        cfg.search.threshold = 0.65;
        cfg.search.threshold_explicit = true;
        let f = SearchFilter {
            spaces: vec![Space::Notes],
            engine: Engine::Substring,
            quiet: true,
            limit: -1,
            threshold: resolve_effective_threshold(None, &cfg),
            ..SearchFilter::default()
        };
        let (hits, _) = query(&cfg, "zebra", &f).unwrap();
        let ids: Vec<&str> = hits.iter().filter_map(|h| h.id.as_deref()).collect();
        assert_eq!(ids, ["n-1"]);
    }

    #[test]
    fn routing_stays_builtin_without_a_collection() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        assert_eq!(route(&cfg, Engine::Auto), Mode::Builtin);
        assert_eq!(route(&cfg, Engine::Indexed), Mode::Builtin);
        assert_eq!(route(&cfg, Engine::Builtin), Mode::Builtin);
        assert_eq!(route(&cfg, Engine::Substring), Mode::Builtin);
    }

    #[test]
    fn hybrid_off_never_asks_for_indexed_but_engine_indexed_does() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        cfg.search.hybrid = false;
        assert!(!wants_indexed(&cfg, Engine::Auto));
        assert!(wants_indexed(&cfg, Engine::Indexed));
        assert!(!wants_indexed(&cfg, Engine::Builtin));
    }

    #[test]
    fn limit_is_applied_after_ranking() {
        let dir = seeded();
        let cfg = config_for(dir.path());
        let f = SearchFilter {
            spaces: vec![Space::Notes],
            engine: Engine::Substring,
            quiet: true,
            limit: 1,
            ..SearchFilter::default()
        };
        let (hits, _) = query(&cfg, "zebra", &f).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.as_deref(), Some("n-1"));
    }

    #[test]
    fn limit_zero_and_negative_behave_like_every_other_listing() {
        let dir = seeded();
        let cfg = config_for(dir.path());
        let base = SearchFilter {
            spaces: vec![Space::Notes],
            engine: Engine::Substring,
            quiet: true,
            ..SearchFilter::default()
        };
        let (none, _) = query(
            &cfg,
            "zebra",
            &SearchFilter {
                limit: 0,
                ..base.clone()
            },
        )
        .unwrap();
        assert!(none.is_empty());
        let (all, _) = query(&cfg, "zebra", &SearchFilter { limit: -1, ..base }).unwrap();
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn configured_spaces_drops_unknown_and_disabled_names() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        cfg.search.spaces = vec!["notes".into(), "nope".into(), "memories".into()];
        assert_eq!(configured_spaces(&cfg), [Space::Notes, Space::Memories]);
        cfg.spaces = crate::spaces::Spaces::resolve(
            dir.path(),
            &[(Space::Memories, crate::spaces::SpaceSetting::Disabled)],
        )
        .unwrap();
        assert_eq!(configured_spaces(&cfg), [Space::Notes]);
    }

    #[test]
    fn resolve_spaces_rejects_an_unknown_name() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let err = resolve_spaces(&cfg, Some("notes,nope")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid space: 'nope' (use notes, tasks, memories, scratch, assets)"
        );
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn resolve_spaces_rejects_a_disabled_name() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        cfg.spaces = crate::spaces::Spaces::resolve(
            dir.path(),
            &[(Space::Scratch, crate::spaces::SpaceSetting::Disabled)],
        )
        .unwrap();
        let err = resolve_spaces(&cfg, Some("scratch")).unwrap_err();
        assert_eq!(err.to_string(), "space 'scratch' is disabled in [spaces]");
    }

    #[test]
    fn resolve_spaces_dedupes_and_preserves_order() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        assert_eq!(
            resolve_spaces(&cfg, Some("tasks, notes ,tasks")).unwrap(),
            [Space::Tasks, Space::Notes]
        );
    }

    #[test]
    fn an_unreachable_indexed_reports_a_degradation_not_a_success() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        // No collection: nothing to do, and nothing to complain about.
        assert_eq!(reindex_status(&cfg), IndexOutcome::NoCollection);
        assert_eq!(index_update_status(&cfg), IndexOutcome::NoCollection);
        // A collection with no reachable `indexed`: a degradation the caller must see.
        cfg.search.collection = Some("c".into());
        assert!(reindex_status(&cfg).degraded());
        assert!(index_update_status(&cfg).degraded());
    }

    #[test]
    fn the_missing_binary_notice_extends_the_fallback_notice() {
        assert!(MISSING_BINARY_NOTICE.starts_with(FALLBACK_NOTICE));
        assert!(MISSING_BINARY_NOTICE.contains("SHARDS_INDEXED_BIN="));
        assert!(MALFORMED_NOTICE.contains("indexed.search/1"));
    }

    #[test]
    fn index_outcome_reports_degradation() {
        assert!(!IndexOutcome::NoCollection.degraded());
        assert!(!IndexOutcome::Ran.degraded());
        assert!(IndexOutcome::Failed(indexed::Failure::Missing).degraded());
    }

    #[test]
    fn corpus_rows_matches_the_walked_corpus() {
        let dir = seeded();
        let cfg = config_for(dir.path());
        assert_eq!(corpus_rows(&cfg, &[Space::Notes]).len(), 2);
    }

    #[test]
    fn fill_full_bodies_replaces_every_snippet() {
        let dir = seeded();
        let cfg = config_for(dir.path());
        let f = SearchFilter {
            spaces: vec![Space::Notes],
            engine: Engine::Substring,
            quiet: true,
            limit: -1,
            ..SearchFilter::default()
        };
        let (mut hits, _) = query(&cfg, "zebra", &f).unwrap();
        fill_full_bodies(&mut hits);
        assert!(hits.iter().all(|h| h.snippet.is_some()));
        assert_eq!(hits[0].snippet.as_deref(), Some("zebra body"));
    }
}
