//! `shards watch` — two forms.
//!
//! `--once` is the one-shot maintenance pass: singleton lock, reconcile sweep, index update.
//! Without `--once` the command is the vault's resident core: it replaces itself with
//! `shards-host --service --no-idle`, the one long-running watcher per vault, which serves the
//! CLI and heals mis-foldered files as they change (tech-resident-core-consumers.md). The
//! core's host then runs the background Todoist tick through its own scheduler.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json};

use crate::cli::out;
use crate::cli::WatchArgs;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::domain::taskline;
use crate::error::{Result, ShardsError};
use crate::model::common::meta_str;
use crate::model::note::NOTE_TYPES;
use crate::spaces::Space;

/// The notice printed once when `indexed` cannot be reached.
pub const INDEXED_NOTICE: &str = "watch: indexed unavailable — watching for reconcile only";
/// The clap default for `--debounce`; any other value asks for the retired in-process loop's
/// pacing, which only `--once` still has a use for (and ignores).
const DEFAULT_DEBOUNCE_MS: u64 = 250;

/// The roots `shards watch` walks: `--space` when given, every enabled space otherwise.
fn watched_roots(cfg: &Config, csv: Option<&str>) -> Result<Vec<PathBuf>> {
    let names: Vec<String> = csv
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut roots: Vec<PathBuf> = Vec::new();
    if names.is_empty() {
        for space in Space::ALL {
            if let Ok(root) = cfg.root(space) {
                let root = root.to_path_buf();
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        return Ok(roots);
    }
    for name in names {
        let Some(space) = Space::from_name(&name) else {
            return Err(ShardsError::Validation(format!(
                "unknown space: '{name}' (use notes, tasks, memories, scratch, assets)"
            )));
        };
        let root = cfg.root(space)?.to_path_buf();
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    Ok(roots)
}

/// One NDJSON line on stdout, under `--json` only.
fn event(ctx: &Ctx, kind: &str, fields: &[(&str, Json)]) {
    if !ctx.g.json {
        return;
    }
    let mut payload = Map::new();
    payload.insert("event".to_string(), Json::String(kind.to_string()));
    for (key, value) in fields {
        payload.insert((*key).to_string(), value.clone());
    }
    payload.insert(
        "ts".to_string(),
        Json::String(crate::timefmt::iso_z(&crate::timefmt::now_utc())),
    );
    out::line(out::json_line(&Json::Object(payload)).trim_end());
}

fn path_json(path: &Path) -> Json {
    Json::String(path.display().to_string())
}

fn sweep(ctx: &Ctx, cfg: &Config, roots: &[PathBuf]) -> usize {
    let mut moved = 0;
    for root in roots {
        let exclusions = space_of(cfg, root).map_or(&[][..], |s| cfg.spaces.exclusions_for(s));
        for path in crate::storage::iter_md(root, true, exclusions) {
            let dest = reconcile_path(cfg, &path);
            if dest != path {
                moved += 1;
                event(
                    ctx,
                    "reconcile",
                    &[("path", path_json(&path)), ("to", path_json(&dest))],
                );
                continue;
            }
            // A file this pass could not read is not a file it healed. Say so: the task inside
            // is invisible to every surface until a human fixes it, and silence here reads as
            // "that task is gone". Nothing is removed or moved — an unreadable file is never a
            // deletion.
            if let Some(why) = unreadable_task(cfg, &path) {
                let shown = path.strip_prefix(cfg.spaces.vault()).unwrap_or(&path);
                out::notice(
                    ctx,
                    &format!(
                        "shards: {why} {} (left in place; fix it in your editor)",
                        shown.display()
                    ),
                );
            }
        }
    }
    moved
}

/// `Some(why)` when this is a Markdown file in the tasks space that claims to be a document and
/// cannot be read as a task — a truncated save, a fence whose YAML does not parse, a file that
/// cannot be decoded, or one with no readable `id`.
///
/// A plain Markdown file with no fence still reads as a document (empty record), so a foreign file
/// dropped in `tasks/` is not reported: only a file that claims to be a document and isn't. This
/// is the reporting leg of "a malformed save is never a deletion": `reconcile_path` has already
/// left the file where it is, and silence here would read as "that task is gone".
fn unreadable_task(cfg: &Config, path: &Path) -> Option<&'static str> {
    if !matches!(space_of(cfg, path), Some(Space::Tasks)) {
        return None;
    }
    if path.extension().and_then(|e| e.to_str()) != Some("md") {
        return None;
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        // A file that vanished between the walk and this read is not malformed, it is gone.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some("unreadable task file (cannot be decoded)"),
    };
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return None;
    }
    if !lines.any(|l| matches!(l.trim_end(), "---" | "...")) {
        return Some("unreadable task file (frontmatter never closes)");
    }
    let Some(doc) = crate::fm::read_doc(path) else {
        return Some("unreadable task file (frontmatter does not parse)");
    };
    // A frontmattered file that calls itself a task but carries no readable `id` is invisible to
    // the board, the CLI and MCP, and saying nothing about it is how an invisible task starts
    // looking deleted. A foreign document without either marker is not a task: leave it quiet.
    let claims_task =
        meta_str(&doc.meta, "type") == Some("task") || doc.meta.contains_key("line_digest");
    (claims_task && meta_str(&doc.meta, "id").is_none()).then_some("task file has no readable id")
}

/// Run the watcher.
pub fn run(ctx: &mut Ctx, args: WatchArgs) -> Result<()> {
    ctx.coalesce(args.json, false, None);
    let cfg = ctx.cfg()?.clone();
    // The long-running form is the resident core; only `--once` runs the in-process pass.
    if !args.once {
        return exec_core(ctx, &cfg, &args);
    }
    let roots = watched_roots(&cfg, args.space.as_deref())?;

    // Singleton: a second one-shot pass on the same vault exits 4.
    let lock_path = watch_lock_path(&cfg);
    let guard = crate::storage::acquire(&lock_path).map_err(|e| match e {
        ShardsError::Lock(_) => {
            let pid = read_pid(&lock_path).unwrap_or(0);
            ShardsError::Lock(format!("watch: already running (pid {pid})"))
        }
        other => other,
    })?;

    let indexed = !args.no_index && crate::search::indexed_available(&cfg);
    if !args.no_index && !indexed {
        out::notice(ctx, INDEXED_NOTICE);
    }

    let moved = if args.no_reconcile {
        0
    } else {
        sweep(ctx, &cfg, &roots)
    };
    // `search::reindex` is infallible, so `.is_ok()` made this field a constant
    // `!--no-index` — it reported `"indexed": true` on the same run whose stderr said
    // the binary was unavailable. `reindex_status` is the one that knows whether a
    // collection is configured and whether the binary answered.
    let rebuilt = !args.no_index
        && matches!(
            crate::search::reindex_status(&cfg),
            crate::search::IndexOutcome::Ran
        );
    event(
        ctx,
        "sweep",
        &[
            ("reconciled", Json::from(moved)),
            ("indexed", Json::Bool(rebuilt)),
        ],
    );
    drop(guard);
    Ok(())
}

/// The long-running form: replace this process with the vault's resident core,
/// `shards-host --service --no-idle`, on the same config and the canonical vault. `exec` means
/// no parent and no orphan, and the core's own signal handling applies.
///
/// Flags only the retired in-process loop honoured fail closed rather than being silently
/// ignored: they belong to the one-shot pass.
fn exec_core(ctx: &Ctx, cfg: &Config, args: &WatchArgs) -> Result<()> {
    for (used, flag) in [
        (args.space.is_some(), "--space"),
        (args.debounce != DEFAULT_DEBOUNCE_MS, "--debounce"),
        (args.no_index, "--no-index"),
        (args.no_reconcile, "--no-reconcile"),
        (args.no_todoist, "--no-todoist"),
    ] {
        if used {
            return Err(ShardsError::Validation(format!(
                "watch: {flag} applies only to the one-shot pass; use `shards watch --once`"
            )));
        }
    }
    let binary = crate::core_spawn::host_binary()
        .map_err(|e| ShardsError::CoreUnavailable(e.to_string()))?;
    let config = crate::config::resolve_config_path(ctx.g.config.as_deref());
    let mut command = std::process::Command::new(binary);
    command
        .arg("--service")
        .arg("--no-idle")
        .arg("--config")
        .arg(&config)
        .arg("--vault")
        .arg(cfg.vault());
    // `exec` returns only on failure; on success this process *is* the core.
    Err(ShardsError::Io(std::os::unix::process::CommandExt::exec(
        &mut command,
    )))
}

/// `$XDG_RUNTIME_DIR/shards-<hash12>.watch.lock`, else `~/.shards/run/`.
pub fn watch_lock_path(cfg: &Config) -> PathBuf {
    let digest = crate::ids::sha256_hex(cfg.vault().to_string_lossy().as_bytes());
    let short = digest.get(..12).unwrap_or("shards").to_string();
    let dir = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".shards")
                .join("run")
        });
    dir.join(format!("shards-{short}.watch.lock"))
}

fn read_pid(lock_path: &Path) -> Option<u32> {
    std::fs::read_to_string(lock_path)
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
}

/// The pid of a live watcher for this vault, if there is one.
///
/// A stale lock — a dead pid, or one aged past `storage::lock::LOCK_TTL` — reads as "not
/// running", which is exactly what `acquire` would do with it.
pub fn watcher_pid(cfg: &Config) -> Option<u32> {
    let path = watch_lock_path(cfg);
    if !path.is_file() || crate::storage::is_stale(&path) {
        return None;
    }
    read_pid(&path)
}

// --------------------------------------------------------------------------------------------
// reconcile (map/search.md §12)
// --------------------------------------------------------------------------------------------

/// The subfolder a note type lives in, relative to the notes root. `None` for an unknown type.
fn note_subdir(note_type: &str) -> Option<&'static str> {
    match note_type {
        "note" => Some(""),
        "log" => Some("logs"),
        "decision" => Some("decisions"),
        "reference" => Some("references"),
        "project" => Some("projects"),
        _ => None,
    }
}

/// The subfolder a task status lives in, relative to the tasks root.
fn task_subdir(status: &str) -> Option<&'static str> {
    match status {
        "open" | "claimed" => Some("open"),
        "done" | "cancelled" => Some("done"),
        _ => None,
    }
}

/// The enabled space a path belongs to: the longest matching root wins, so a nested space
/// beats an Obsidian-style `notes = "."`.
fn space_of(cfg: &Config, path: &Path) -> Option<Space> {
    let mut best: Option<(usize, Space)> = None;
    for space in Space::ALL {
        let Ok(root) = cfg.root(space) else { continue };
        if path == root || path.starts_with(root) {
            let depth = root.components().count();
            if best.is_none_or(|(seen, _)| depth > seen) {
                best = Some((depth, space));
            }
        }
    }
    best.map(|(_, space)| space)
}

/// Where a file belongs given its frontmatter, moving it there when it is misfiled.
///
/// Every guard from `map/search.md` §12.3 is reproduced in order, and the no-move branch hands
/// back **the caller's own path**, never a realpath — returning the canonical path there moves
/// every edited row into a second path space.
pub fn reconcile_path(cfg: &Config, path: &Path) -> PathBuf {
    let own = path.to_path_buf();
    // 1. Not Markdown: a sidecar carrying shards-shaped frontmatter stays where its owner put it.
    if path.extension().and_then(|e| e.to_str()) != Some("md") {
        return own;
    }
    // Only the note and task spaces have a folder layout to heal.
    let space = match space_of(cfg, path) {
        Some(space @ (Space::Notes | Space::Tasks)) => space,
        _ => return own,
    };
    // 2. Vanished, unreadable or malformed: leave it alone.
    // A task's managed line is an editor's word on the checkbox, the title, `due` and `recur`,
    // so the task reader folds it in — and consumes a tick — before deciding which folder the
    // file belongs in: ticking a box in Obsidian has to move the file the same way `task finish`
    // does. Notes keep the shared reader.
    let Some(doc) = (if space == Space::Tasks {
        crate::domain::tasks::read_task_doc(cfg, path)
    } else {
        crate::fm::read_doc(path)
    }) else {
        return own;
    };
    let meta = doc.meta.clone();
    // 3. Not a shards id: foreign files are never moved.
    let Some(id) = meta_str(&meta, "id") else {
        return own;
    };
    if !crate::text::is_id_form(id) {
        return own;
    }
    let id = id.to_string();
    // 4. Unknown type or status: leave it alone.
    let Some(folder) = correct_folder(cfg, &meta) else {
        return own;
    };
    // 5. Sandbox escape on either side: leave it alone.
    let Ok(src) = crate::storage::safe_resolve(&cfg.spaces, path) else {
        return own;
    };
    let Some(name) = path.file_name() else {
        return own;
    };
    let Ok(dest) = crate::storage::safe_resolve(&cfg.spaces, &folder.join(name)) else {
        return own;
    };
    // 6. Already correct: the caller's own path space, never the realpath.
    if src == dest {
        if space == Space::Tasks && taskline::line_moved(&doc.meta, &doc.body, &id) {
            settle_task_file(cfg, &doc, path, &id);
        }
        return own;
    }
    // 7. A real move, under the same non-blocking per-entity lock every writer holds.
    let Ok(space_root) = cfg.root(space) else {
        return own;
    };
    if let Some(parent) = dest.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return own;
        }
    }
    let Ok(lock_path) = crate::storage::entity_lock(space_root, &id) else {
        return own;
    };
    let Ok(_guard) = crate::storage::acquire(&lock_path) else {
        // A writer holds this entity — heal it on a later event.
        return own;
    };
    if !src.exists() {
        return own;
    }
    // `dest` is the correct folder plus the source's own basename, which two files in different
    // subfolders can share — `notes/Ideas.md` and `notes/logs/Ideas.md` both reconcile to the
    // latter. `rename` is unconditional and would unlink the occupant, and the occupant is a
    // different entity, so this lock does not exclude its writers either. Reconciliation moves
    // a file; it never destroys one, so an occupied destination leaves the source in place.
    if dest.exists() {
        return own;
    }
    // An editor's tick is a completion: write what it means before the file changes folder,
    // so the frontmatter and the folder agree. A plain move still never reserialises.
    if space == Space::Tasks
        && (taskline::line_moved(&doc.meta, &doc.body, &id)
            || taskline::canonical(&doc.meta, &doc.body).1 != doc.body)
    {
        let _ = crate::domain::tasks::persist(cfg, &src, &doc, cfg.agent());
    }
    if std::fs::rename(&src, &dest).is_err() {
        return own;
    }
    dest
}

/// Give a task file the state its frontmatter now describes, when the file disagrees.
///
/// Takes the entity lock first. The caller has already established that the line moved or has
/// no baseline, so persist the reconciled metadata even when the body is already canonical. This
/// write is not a no-op: it stores the new `line_digest`, or later events would keep seeing the
/// stale baseline and repeat the settle.
fn settle_task_file(cfg: &Config, doc: &crate::fm::Doc, path: &Path, id: &str) {
    let Ok(space_root) = cfg.root(Space::Tasks) else {
        return;
    };
    let Ok(lock_path) = crate::storage::entity_lock(space_root, id) else {
        return;
    };
    let Ok(_guard) = crate::storage::acquire(&lock_path) else {
        return;
    };
    // The sweep is a write through Shards too, made by this process, so it carries the stamp.
    let _ = crate::domain::tasks::persist(cfg, path, doc, cfg.agent());
}

/// The folder a file's frontmatter says it belongs in; `None` leaves it in place.
fn correct_folder(cfg: &Config, meta: &crate::fm::Meta) -> Option<PathBuf> {
    let kind = meta_str(meta, "type").unwrap_or("note");
    if kind == "task" {
        let sub = task_subdir(meta_str(meta, "status")?)?;
        return Some(cfg.root(Space::Tasks).ok()?.join(sub));
    }
    if !NOTE_TYPES.contains(&kind) {
        return None;
    }
    let sub = note_subdir(kind)?;
    let root = cfg.root(Space::Notes).ok()?;
    Some(if sub.is_empty() {
        root.to_path_buf()
    } else {
        root.join(sub)
    })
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
    use crate::model::task::TASK_STATUSES;

    fn write(root: &Path, rel: &str, text: &str) -> PathBuf {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    const TASK_DONE: &str = "---\nid: t-AAAA\ntype: task\ntitle: Ship\nstatus: done\n---\n\nBody\n";
    const NOTE_DECISION: &str =
        "---\nid: n-BBBB\ntype: decision\ntitle: Pick\nreviewer: alice\n---\n\nBody\n";

    #[test]
    fn the_subdir_tables_match_the_python_maps() {
        assert_eq!(note_subdir("note"), Some(""));
        assert_eq!(note_subdir("log"), Some("logs"));
        assert_eq!(note_subdir("decision"), Some("decisions"));
        assert_eq!(note_subdir("reference"), Some("references"));
        assert_eq!(note_subdir("project"), Some("projects"));
        assert_eq!(note_subdir("task"), None);
        assert_eq!(task_subdir("open"), Some("open"));
        assert_eq!(task_subdir("claimed"), Some("open"));
        assert_eq!(task_subdir("done"), Some("done"));
        assert_eq!(task_subdir("cancelled"), Some("done"));
        assert_eq!(task_subdir("None"), None);
        for status in TASK_STATUSES {
            assert!(task_subdir(status).is_some());
        }
        for kind in NOTE_TYPES {
            assert!(note_subdir(kind).is_some());
        }
    }

    #[test]
    fn a_misfiled_legacy_task_moves_and_gains_the_managed_line() {
        let dir = tempfile::tempdir().unwrap();
        // `config_for` canonicalises its vault, so every path handed to `reconcile_path`
        // must speak the same path space: a macOS tempdir is `/var/...`, canonicalised to
        // `/private/var/...`, and a raw prefix never matches a canonical space root.
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let src = write(&root, "tasks/open/t-AAAA.md", TASK_DONE);
        let dest = reconcile_path(&cfg, &src);
        assert_eq!(dest, root.join("tasks/done/t-AAAA.md"));
        assert!(!src.exists());
        // The sweep is the one-time migration: a legacy file gains its managed line and the
        // digest that makes the line's authority decidable, and keeps its own body verbatim.
        let text = std::fs::read_to_string(&dest).unwrap();
        assert!(text.contains("line_digest: "), "{text}");
        assert!(
            text.contains("- [x] Ship 🆔 t-AAAA\nBody"),
            "the user's body survives: {text}"
        );
    }

    #[test]
    fn a_misfiled_note_moves_into_its_type_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let src = write(&root, "notes/n-BBBB.md", NOTE_DECISION);
        let dest = reconcile_path(&cfg, &src);
        assert_eq!(dest, root.join("notes/decisions/n-BBBB.md"));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), NOTE_DECISION);
    }

    #[test]
    fn a_correctly_filed_file_returns_the_callers_own_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let src = write(&root, "tasks/done/t-AAAA.md", TASK_DONE);
        // The caller's path space, verbatim — not a realpath.
        assert_eq!(reconcile_path(&cfg, &src), src);
        assert!(src.exists());
    }

    #[test]
    fn a_frontmatter_only_edit_with_matching_line_digest_is_byte_identical() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let line = "- [x] Ship ✅ 2026-12-09 🆔 t-AAAA";
        let initial = format!(
            "---\nid: t-AAAA\ntype: task\ntitle: Ship\nstatus: done\ncompleted: 2026-12-09T00:00:00Z\nline_digest: {}\n---\n\n{line}\nBody\n",
            taskline::digest(line)
        );
        let path = write(&root, "tasks/done/t-AAAA.md", &initial);
        let before = std::fs::read(&path).unwrap();
        let edited = String::from_utf8(before).unwrap().replace(
            "completed: 2026-12-09T00:00:00Z",
            "completed: 2026-12-01T00:00:00Z",
        );
        std::fs::write(&path, edited).unwrap();
        let edited_bytes = std::fs::read(&path).unwrap();

        assert_eq!(reconcile_path(&cfg, &path), path);
        assert_eq!(std::fs::read(&path).unwrap(), edited_bytes);
    }

    #[test]
    fn a_moved_managed_line_is_settled_and_its_digest_updated() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let path = write(
            &root,
            "tasks/open/t-AAAA.md",
            "---\nid: t-AAAA\ntype: task\ntitle: Ship\nstatus: open\nline_digest: deadbeefdeadbeef\n---\n\n- [ ] Renamed 🆔 t-AAAA\nBody\n",
        );

        assert_eq!(reconcile_path(&cfg, &path), path);
        let doc = crate::fm::read_doc(&path).unwrap();
        assert_eq!(
            crate::model::common::meta_str(&doc.meta, "title"),
            Some("Renamed")
        );
        let line = doc.body.lines().next().unwrap();
        assert_eq!(
            crate::model::common::meta_str(&doc.meta, "line_digest"),
            Some(taskline::digest(line).as_str())
        );
    }

    #[test]
    fn a_correctly_filed_legacy_task_without_line_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let path = write(&root, "tasks/done/t-AAAA.md", TASK_DONE);

        assert_eq!(reconcile_path(&cfg, &path), path);
        let doc = crate::fm::read_doc(&path).unwrap();
        assert!(taskline::managed(&doc.body, "t-AAAA").is_some());
        assert!(crate::model::common::meta_str(&doc.meta, "line_digest").is_some());
    }

    #[test]
    fn every_hostile_file_is_left_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let hostile: Vec<(&str, &str)> = vec![
            ("notes/notmarkdown.txt", TASK_DONE),
            ("notes/malformed.md", "---\nid: n-CCCC\n  bad: [\n---\n\nx"),
            ("notes/tabs.md", "---\nid: n-DDDD\n\ttype: note\n---\n\nx"),
            (
                "notes/bogus-type.md",
                "---\nid: n-EEEE\ntype: wat\ntitle: X\n---\n\nx",
            ),
            (
                "tasks/open/bogus-status.md",
                "---\nid: t-FFFF\ntype: task\nstatus: wat\n---\n\nx",
            ),
            ("notes/empty.md", ""),
            ("notes/no-frontmatter.md", "# Just a heading\n"),
            (
                "notes/null-id.md",
                "---\nid: null\ntype: decision\n---\n\nx",
            ),
            (
                "notes/list-id.md",
                "---\nid:\n  - n-1\ntype: decision\n---\n\nx",
            ),
            (
                "notes/foreign.md",
                "---\ntitle: Foreign\ntype: decision\n---\n\nx",
            ),
            (
                "notes/no-status-task.md",
                "---\nid: t-GGGG\ntype: task\ntitle: X\n---\n\nx",
            ),
        ];
        for (rel, body) in &hostile {
            let path = write(&root, rel, body);
            assert_eq!(reconcile_path(&cfg, &path), path, "{rel} must not move");
            assert!(path.exists(), "{rel} must survive");
        }
    }

    #[test]
    fn a_file_outside_the_note_and_task_spaces_is_never_moved() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        // A memory carrying a note-shaped type must not be dragged into notes/.
        let path = write(
            &root,
            "memories/m-AAAA.md",
            "---\nid: m-AAAA\ntype: note\ntitle: X\n---\n\nx",
        );
        assert_eq!(reconcile_path(&cfg, &path), path);
        assert!(path.exists());
        // A path outside every space root is left alone too.
        let outside = write(&root, "stray/n-ZZZZ.md", NOTE_DECISION);
        assert_eq!(reconcile_path(&cfg, &outside), outside);
        assert!(outside.exists());
    }

    #[test]
    fn a_contended_entity_is_left_for_a_later_event() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let src = write(&root, "tasks/open/t-AAAA.md", TASK_DONE);
        let tasks_root = cfg.root(Space::Tasks).unwrap().to_path_buf();
        let held =
            crate::storage::acquire(&crate::storage::entity_lock(&tasks_root, "t-AAAA").unwrap())
                .expect("hold the entity lock");
        assert_eq!(reconcile_path(&cfg, &src), src);
        assert!(src.exists());
        drop(held);
        // Once the writer is gone the next event heals it.
        assert_eq!(
            reconcile_path(&cfg, &src),
            root.join("tasks/done/t-AAAA.md")
        );
    }

    #[test]
    fn reconcile_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let src = write(&root, "notes/n-BBBB.md", NOTE_DECISION);
        let first = reconcile_path(&cfg, &src);
        let second = reconcile_path(&cfg, &first);
        assert_eq!(first, second);
        assert_eq!(std::fs::read_to_string(&second).unwrap(), NOTE_DECISION);
    }

    #[test]
    fn the_lock_path_is_vault_keyed_and_stable() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let one = watch_lock_path(&config_for(a.path()));
        let two = watch_lock_path(&config_for(b.path()));
        assert_ne!(one, two);
        assert_eq!(one, watch_lock_path(&config_for(a.path())));
        let name = one.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("shards-"), "{name}");
        assert!(name.ends_with(".watch.lock"), "{name}");
        assert_eq!(name.len(), "shards-".len() + 12 + ".watch.lock".len());
    }

    #[test]
    fn watcher_pid_reads_the_lock_and_ignores_a_dead_one() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let lock = watch_lock_path(&cfg);
        assert_eq!(watcher_pid(&cfg), None, "no lock, no watcher");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, format!("{}\n", std::process::id())).unwrap();
        assert_eq!(watcher_pid(&cfg), Some(std::process::id()));
        std::fs::write(&lock, "4194303\n").unwrap();
        assert_eq!(watcher_pid(&cfg), None, "a dead pid is not a watcher");
        std::fs::write(&lock, "not-a-pid\n").unwrap();
        assert_eq!(watcher_pid(&cfg), None);
        let _ = std::fs::remove_file(&lock);
    }

    #[test]
    fn watched_roots_default_to_every_enabled_space() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        assert_eq!(watched_roots(&cfg, None).unwrap().len(), 5);
        assert_eq!(watched_roots(&cfg, Some("notes")).unwrap().len(), 1);
        assert_eq!(watched_roots(&cfg, Some("notes,tasks")).unwrap().len(), 2);
        assert_eq!(watched_roots(&cfg, Some("notes,notes")).unwrap().len(), 1);
        let err = watched_roots(&cfg, Some("nope")).unwrap_err();
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn space_of_prefers_the_deepest_root() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "[core]\nvault_path = \"{}\"\n[spaces]\nnotes = \".\"\n",
            dir.path().display()
        );
        let table: toml::Table = text.parse().unwrap();
        let cfg = crate::config::from_table(&table, None).unwrap();
        let root = crate::storage::realpath(dir.path());
        assert_eq!(space_of(&cfg, &root.join("x.md")), Some(Space::Notes));
        assert_eq!(
            space_of(&cfg, &root.join("tasks/open/t-1.md")),
            Some(Space::Tasks)
        );
    }

    #[test]
    fn correct_folder_maps_types_and_statuses() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let mut meta = crate::fm::Meta::new();
        meta.insert("type".into(), crate::fm::Value::str("log"));
        assert_eq!(
            correct_folder(&cfg, &meta),
            Some(cfg.root(Space::Notes).unwrap().join("logs"))
        );
        meta.insert("type".into(), crate::fm::Value::str("note"));
        assert_eq!(
            correct_folder(&cfg, &meta),
            Some(cfg.root(Space::Notes).unwrap().to_path_buf())
        );
        meta.insert("type".into(), crate::fm::Value::str("task"));
        assert_eq!(correct_folder(&cfg, &meta), None, "a task needs a status");
        meta.insert("status".into(), crate::fm::Value::str("claimed"));
        assert_eq!(
            correct_folder(&cfg, &meta),
            Some(cfg.root(Space::Tasks).unwrap().join("open"))
        );
        // A missing type defaults to "note".
        let empty = crate::fm::Meta::new();
        assert_eq!(
            correct_folder(&cfg, &empty),
            Some(cfg.root(Space::Notes).unwrap().to_path_buf())
        );
    }

    #[test]
    fn the_indexed_notice_is_the_documented_one() {
        assert_eq!(
            INDEXED_NOTICE,
            "watch: indexed unavailable — watching for reconcile only"
        );
    }
}
