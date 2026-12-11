//! `shards watch` — the foreground watcher: singleton lock, debounce, reconcile, index update.
//!
//! The foreground CLI consumes a daemon stream. The shared filesystem observer feeds one
//! maintenance session per vault, including reconciliation, indexing and the Todoist tick.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
use crate::todoist::schedule::Schedule;
use crate::todoist::status::{self as todoist_status, Source as TodoistSource};
use crate::todoist::tick::{self, TickOutcome};

/// Capability for the foreground stream, independent of one-shot CLI dispatch.
pub const STREAM_CAPABILITY: &str = "cli.v1.watch.stream";

/// The notice printed once when `indexed` cannot be reached.
pub const INDEXED_NOTICE: &str = "watch: indexed unavailable — watching for reconcile only";
/// The notice printed once while no Todoist token exists.
pub const TODOIST_NO_TOKEN_NOTICE: &str =
    "watch: todoist token not set — skipping background sync (run `shards todoist token set`)";
/// Test seam: how many milliseconds one scheduler "second" lasts (default 1000), so a test can
/// run a real loop with an interval of 10 ms. It scales every delay alike; production never
/// sets it.
const TODOIST_UNIT_ENV: &str = "SHARDS_WATCH_TODOIST_UNIT_MS";
/// How often the watcher touches its own lock so the TTL sweeper cannot reclaim it.
const LOCK_REFRESH: Duration = Duration::from_secs(60);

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

/// Whether a raw watcher event is one this loop should act on.
///
/// Two filters, both load-bearing. `notify`'s inotify mask includes `IN_OPEN`, so **reading a
/// file's frontmatter emits an event for that same file** — acting on `Access` would spin the
/// loop forever on one healed note. And the `.locks/` directory this watcher writes into is
/// skipped for the same reason, along with every other dot path the vault walk skips.
pub fn interesting(kind: &notify::EventKind, path: &Path, roots: &[PathBuf]) -> bool {
    use notify::EventKind;
    if !matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    ) {
        return false;
    }
    if path.is_dir() {
        return false;
    }
    let relative = roots
        .iter()
        .filter_map(|root| path.strip_prefix(root).ok())
        .min_by_key(|rest| rest.components().count())
        .unwrap_or_else(|| Path::new(path.file_name().unwrap_or(path.as_os_str())));
    !relative
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

/// Reconcile then index one changed path. Every error is swallowed.
fn handle_path(ctx: &Ctx, cfg: &Config, path: &Path, args: &WatchArgs, indexed: bool) {
    let landed = if args.no_reconcile {
        path.to_path_buf()
    } else {
        let moved = reconcile_changed_path(cfg, path);
        if moved != path {
            event(
                ctx,
                "reconcile",
                &[("path", path_json(path)), ("to", path_json(&moved))],
            );
        }
        moved
    };
    event(ctx, "change", &[("path", path_json(&landed))]);
    // `.is_ok()` on the infallible wrapper made this event unconditional, so the watcher
    // claimed it had indexed a file it had not. Report only a rebuild that actually ran.
    if indexed
        && matches!(
            crate::search::index_update_status(cfg),
            crate::search::IndexOutcome::Ran
        )
    {
        event(ctx, "index", &[("path", path_json(&landed))]);
    }
}

/// A full reconcile sweep over every watched root. Returns how many files moved.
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

/// Run one sweep in the daemon, or attach a foreground terminal to its watch stream.
pub fn run(ctx: &mut Ctx, mut args: WatchArgs) -> Result<()> {
    ctx.coalesce(args.json, false, None);
    if !args.once {
        args.json = ctx.g.json;
        let config = crate::config::resolve_config_path(ctx.g.config.as_deref());
        let client = crate::core_connection::connect(ctx.cfg()?.vault(), &config)?;
        if !client
            .capabilities_for_cli()
            .map_err(crate::core_connection::client_error)?
            .contains(STREAM_CAPABILITY)
        {
            return Err(ShardsError::CoreUnavailable(
                "the running daemon does not support a foreground watch; upgrade or restart it"
                    .into(),
            ));
        }
        let (mut events, _connection) = client
            .watch_events(&args, ctx.g.quiet)
            .map_err(crate::core_connection::client_error)?;
        loop {
            let frame = events.next_change().map_err(|e| {
                ShardsError::CoreUnavailable(format!("watch subscription closed: {e}"))
            })?;
            if let Some(error) = frame.get("error") {
                return Err(crate::core_connection::client_error(
                    crate::core_client::CoreClientError::Refused {
                        status: 422,
                        envelope: error.clone(),
                        code: frame["code"].as_i64().and_then(|v| i32::try_from(v).ok()),
                    },
                ));
            }
            let stdout = frame["stdout"]
                .as_str()
                .ok_or_else(|| ShardsError::CoreUnavailable("missing watch event output".into()))?;
            let stderr = frame["stderr"].as_str().ok_or_else(|| {
                ShardsError::CoreUnavailable("missing watch diagnostic output".into())
            })?;
            out::emit_rendered(stdout, stderr);
        }
    }

    let cfg = ctx.cfg()?;
    let roots = watched_roots(cfg, args.space.as_deref())?;
    let _guard = claim(&watch_lock_path(cfg))?;
    let _ = indexed_available(ctx, cfg, &args);
    let moved = if args.no_reconcile {
        0
    } else {
        sweep(ctx, cfg, &roots)
    };
    let rebuilt = !args.no_index
        && matches!(
            crate::search::reindex_status(cfg),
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
    Ok(())
}

fn claim(path: &Path) -> Result<crate::storage::LockGuard> {
    crate::storage::acquire(path).map_err(|e| match e {
        ShardsError::Lock(_) => ShardsError::Lock(format!(
            "watch: already running (pid {})",
            read_pid(path).unwrap_or(0)
        )),
        other => other,
    })
}

fn indexed_available(ctx: &Ctx, cfg: &Config, args: &WatchArgs) -> bool {
    let indexed = !args.no_index && crate::search::indexed_available(cfg);
    if !args.no_index && !indexed {
        out::notice(ctx, INDEXED_NOTICE);
    }
    indexed
}

/// A single foreground subscription. The daemon owns the observer and delivers batches here.
pub struct Maintenance {
    guard: crate::storage::LockGuard,
    ctx: Ctx,
    args: WatchArgs,
    roots: Vec<PathBuf>,
    indexed: bool,
    todoist: Option<TodoistLoop>,
    refresh: Instant,
    pending: BTreeSet<PathBuf>,
    flush_at: Option<Instant>,
    rescan: bool,
}

impl Maintenance {
    pub fn start(ctx: Ctx, args: WatchArgs) -> Result<Self> {
        let lock_path = watch_lock_path(ctx.cfg()?);
        Self::start_with_lock(ctx, args, &lock_path)
    }

    fn start_with_lock(ctx: Ctx, args: WatchArgs, lock_path: &Path) -> Result<Self> {
        let cfg = ctx.cfg()?;
        let roots = watched_roots(cfg, args.space.as_deref())?;
        let guard = claim(lock_path)?;
        let indexed = indexed_available(&ctx, cfg, &args);
        let todoist = TodoistLoop::new(
            cfg,
            &args,
            crate::config::resolve_config_path(ctx.g.config.as_deref()),
        );
        event(
            &ctx,
            "start",
            &[
                ("vault", path_json(cfg.vault())),
                (
                    "roots",
                    Json::Array(roots.iter().map(|r| path_json(r)).collect()),
                ),
                ("pid", Json::from(std::process::id())),
                ("debounce", Json::from(args.debounce)),
            ],
        );
        if let Some(background) = &todoist {
            background.announce_off(&ctx, cfg);
        }
        Ok(Self {
            guard,
            ctx,
            args,
            roots,
            indexed,
            todoist,
            refresh: Instant::now(),
            pending: BTreeSet::new(),
            flush_at: None,
            rescan: false,
        })
    }

    pub fn wake_after(&self) -> Duration {
        let now = Instant::now();
        // Filesystem changes and client disconnects wake the stream directly. A quiet
        // session only needs a timer for its next lock refresh or scheduled operation.
        let refresh_in = LOCK_REFRESH.saturating_sub(now.duration_since(self.refresh));
        let wait = self
            .todoist
            .as_ref()
            .map_or(refresh_in, |t| t.schedule.wait(now, refresh_in));
        self.flush_at.map_or(wait, |deadline| {
            wait.min(deadline.saturating_duration_since(now))
        })
    }

    /// A lagged broadcast receiver supplies `None` to recover with a full maintenance pass.
    pub fn advance(&mut self, cfg: Config, changed: Option<Vec<String>>) -> Result<()> {
        let schedule = |cfg: &Config| {
            cfg.todoist
                .as_ref()
                .map(|t| (t.interval_secs, t.background))
        };
        if schedule(self.ctx.cfg()?) != schedule(&cfg) {
            self.todoist = TodoistLoop::new(
                &cfg,
                &self.args,
                crate::config::resolve_config_path(self.ctx.g.config.as_deref()),
            );
        }
        self.ctx = Ctx::with_config(self.ctx.g.clone(), cfg, false);
        let now = Instant::now();
        match changed {
            None => self.rescan = true,
            Some(paths) => {
                self.pending.extend(
                    paths
                        .into_iter()
                        .map(PathBuf::from)
                        .filter(|p| self.roots.iter().any(|r| p.starts_with(r))),
                );
                if self.pending.len() > 4096 {
                    self.rescan = true;
                }
                if !self.pending.is_empty() && self.flush_at.is_none() {
                    self.flush_at = Some(
                        now.checked_add(Duration::from_millis(self.args.debounce))
                            .unwrap_or(now),
                    );
                }
            }
        }
        let cfg = self.ctx.cfg()?;
        if self.rescan {
            if !self.args.no_reconcile {
                sweep(&self.ctx, cfg, &self.roots);
            }
            if self.indexed {
                crate::search::index_update_status(cfg);
            }
            self.pending.clear();
            self.flush_at = None;
            self.rescan = false;
        } else if self.flush_at.is_some_and(|when| when <= now) {
            for path in std::mem::take(&mut self.pending) {
                handle_path(&self.ctx, cfg, &path, &self.args, self.indexed);
            }
            self.flush_at = None;
        }
        if self
            .todoist
            .as_mut()
            .is_some_and(|t| t.tick(&self.ctx, cfg))
            || self.refresh.elapsed() >= LOCK_REFRESH
        {
            crate::storage::touch(self.guard.path());
            self.refresh = Instant::now();
        }
        Ok(())
    }
}

/// The background Todoist sync, driven by the loop above. [`Schedule`] only decides when the
/// loop may wake; the tick itself (due-ness, the sync, the status file) is
/// [`crate::todoist::tick`], shared with the desktop host.
struct TodoistLoop {
    schedule: Schedule,
    config_path: PathBuf,
    /// What one schedule second lasts: a real second, or the test seam's unit.
    unit: Duration,
    /// The no-token notice was printed and no sync has run since.
    told_no_token: bool,
    /// The current failure streak was printed.
    told_error: bool,
}

impl TodoistLoop {
    /// `None` when there is nothing to schedule: `--no-todoist`, or no `[todoist]` table.
    fn new(cfg: &Config, args: &WatchArgs, config_path: PathBuf) -> Option<TodoistLoop> {
        if args.no_todoist {
            return None;
        }
        let todoist = cfg.todoist.as_ref()?;
        let unit = std::env::var(TODOIST_UNIT_ENV)
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .map_or(Duration::from_secs(1), Duration::from_millis);
        Some(TodoistLoop {
            schedule: Schedule::scaled(
                todoist.interval_secs,
                todoist.background,
                Instant::now(),
                unit,
            ),
            config_path,
            unit,
            told_no_token: false,
            told_error: false,
        })
    }

    /// Record `off` once at start when background sync is switched off.
    fn announce_off(&self, ctx: &Ctx, cfg: &Config) {
        if self.schedule.enabled() {
            return;
        }
        let _ = todoist_status::record_off(cfg.vault(), TodoistSource::Watch);
        event(ctx, "todoist", &[("outcome", Json::from("off"))]);
    }

    /// Run the shared tick when the loop's schedule says it may. Returns whether a sync was due
    /// (or tried): a tick the shared status says is early counts as "not yet".
    fn tick(&mut self, ctx: &Ctx, cfg: &Config) -> bool {
        if !self.schedule.due(Instant::now()) {
            return false;
        }
        let result = tick::tick_in(
            cfg,
            &self.config_path,
            self.unit,
            TodoistSource::Watch,
            self.schedule.failures(),
        );
        // The tick may have taken a while: schedule from when it ended, exactly as before.
        let ended = Instant::now();
        match result {
            Ok(TickOutcome::NotDue) => {
                // A background tick or another watcher may have advanced the persisted
                // deadline. Wake when it is due instead of polling an expired local timer.
                if let Some(settings) = &cfg.todoist {
                    self.schedule = Schedule::resume(
                        settings.interval_secs,
                        settings.background,
                        self.unit,
                        self.schedule.failures(),
                        tick::scheduled_delay(cfg.vault()),
                    );
                }
                return false;
            }
            Ok(TickOutcome::NoToken) => {
                // Not a failure and not worth a backoff: look again at the next interval, so a
                // token set from the CLI or the app is picked up without restarting the watcher.
                if !self.told_no_token {
                    out::notice(ctx, TODOIST_NO_TOKEN_NOTICE);
                    self.told_no_token = true;
                }
                event(ctx, "todoist", &[("outcome", Json::from("no_token"))]);
                self.schedule.record_ok(ended);
            }
            Ok(TickOutcome::Synced(counts)) => {
                self.told_error = false;
                self.told_no_token = false;
                event(
                    ctx,
                    "todoist",
                    &[
                        ("outcome", Json::from("ok")),
                        ("pulled", Json::from(counts.pulled)),
                        ("pushed", Json::from(counts.pushed)),
                        ("conflicts", Json::from(counts.conflicts)),
                        ("failed", Json::from(counts.failed)),
                    ],
                );
                self.schedule.record_ok(ended);
            }
            // Another process (the CLI or the app) is syncing: not a failure, try later.
            Ok(TickOutcome::Busy) => {
                self.told_no_token = false;
                event(ctx, "todoist", &[("outcome", Json::from("busy"))]);
                self.schedule.record_busy(ended);
            }
            Ok(TickOutcome::Failed(message)) => {
                self.told_no_token = false;
                self.schedule.record_err(ended);
                if !self.told_error {
                    out::notice(
                        ctx,
                        &format!("watch: todoist sync failed, will retry: {message}"),
                    );
                    self.told_error = true;
                }
                event(
                    ctx,
                    "todoist",
                    &[
                        ("outcome", Json::from("error")),
                        ("error", Json::from(message)),
                    ],
                );
            }
            Err(error) => {
                self.schedule.record_err(ended);
                let message = error.to_string();
                if !self.told_error {
                    out::notice(
                        ctx,
                        &format!("watch: todoist sync failed, will retry: {message}"),
                    );
                    self.told_error = true;
                }
                event(
                    ctx,
                    "todoist",
                    &[
                        ("outcome", Json::from("error")),
                        ("error", Json::from(message)),
                    ],
                );
            }
        }
        true
    }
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
    watcher_pid_at(&watch_lock_path(cfg))
}

fn watcher_pid_at(path: &Path) -> Option<u32> {
    if !path.is_file() || crate::storage::is_stale(path) {
        return None;
    }
    read_pid(path)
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
    reconcile(cfg, path, false)
}

/// Reconcile a watcher event while preserving notes stored under a user-chosen filename.
pub fn reconcile_changed_path(cfg: &Config, path: &Path) -> PathBuf {
    reconcile(cfg, path, true)
}

fn reconcile(cfg: &Config, path: &Path, keep_custom_note_paths: bool) -> PathBuf {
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
    // Adoption gives a note an id while keeping its original filename and folder.
    if keep_custom_note_paths && space == Space::Notes && path.file_stem() != Some(id.as_ref()) {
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
        let dest = reconcile_changed_path(&cfg, &src);
        assert_eq!(dest, root.join("notes/decisions/n-BBBB.md"));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), NOTE_DECISION);
    }

    #[test]
    fn automatic_reconciliation_keeps_adopted_notes_at_their_original_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::storage::realpath(dir.path());
        let cfg = config_for(&root);
        let loose = write(&root, "notes/Raw/loose.md", "# Loose\n");
        let decision = write(
            &root,
            "notes/Raw/decision.md",
            "---\ntype: decision\ntitle: Adopted decision\n---\n\nBody\n",
        );
        let paths = [loose, decision];
        let adopted = crate::domain::notes::adopt(&cfg, &paths, None).unwrap();

        for (path, expected) in paths.iter().zip(adopted) {
            let bytes = std::fs::read(path).unwrap();
            assert_eq!(reconcile_changed_path(&cfg, path), *path);
            let repeated =
                crate::domain::notes::adopt(&cfg, std::slice::from_ref(path), None).unwrap();
            assert_eq!(repeated[0].id, expected.id);
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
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
        let lock = dir.path().join("watch.lock");
        assert_eq!(watcher_pid_at(&lock), None, "no lock, no watcher");
        std::fs::write(&lock, format!("{}\n", std::process::id())).unwrap();
        assert_eq!(watcher_pid_at(&lock), Some(std::process::id()));
        std::fs::write(&lock, "4194303\n").unwrap();
        assert_eq!(watcher_pid_at(&lock), None, "a dead pid is not a watcher");
        std::fs::write(&lock, "not-a-pid\n").unwrap();
        assert_eq!(watcher_pid_at(&lock), None);
    }

    #[test]
    fn a_quiet_stream_waits_for_its_lock_refresh() {
        use clap::Parser;
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let ctx = Ctx::with_config(Default::default(), cfg, false);
        let cli = crate::cli::Cli::parse_from(["shards", "watch", "--no-index", "--no-todoist"]);
        let Some(crate::cli::Command::Watch(args)) = cli.command else {
            panic!("expected watch args");
        };
        let session =
            Maintenance::start_with_lock(ctx, args, &dir.path().join("watch.lock")).unwrap();
        assert!(session.wake_after() > LOCK_REFRESH / 2);
        assert!(session.wake_after() <= LOCK_REFRESH);
    }

    #[test]
    fn a_foreground_watch_sleeps_until_an_existing_todoist_deadline() {
        use clap::Parser;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        cfg.todoist = Some(Default::default());
        let next = crate::timefmt::now_utc() + chrono::Duration::seconds(30);
        todoist_status::record_next_due(cfg.vault(), Some(next)).unwrap();
        let ctx = Ctx::with_config(Default::default(), cfg.clone(), false);
        let cli = crate::cli::Cli::parse_from(["shards", "watch", "--no-index"]);
        let Some(crate::cli::Command::Watch(args)) = cli.command else {
            panic!("expected watch args");
        };
        let mut session =
            Maintenance::start_with_lock(ctx, args, &dir.path().join("watch.lock")).unwrap();
        session.advance(cfg, Some(Vec::new())).unwrap();
        assert!(session.wake_after() > Duration::from_secs(20));
        assert!(session.wake_after() <= Duration::from_secs(30));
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
    fn only_write_shaped_events_on_real_files_are_acted_on() {
        use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
        use notify::EventKind;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(root.join(".locks")).unwrap();
        let roots = vec![root.clone()];
        let file = write(dir.path(), "notes/n-AAAA.md", "x");

        assert!(interesting(
            &EventKind::Create(CreateKind::File),
            &file,
            &roots
        ));
        assert!(interesting(
            &EventKind::Modify(ModifyKind::Any),
            &file,
            &roots
        ));
        assert!(interesting(
            &EventKind::Remove(RemoveKind::File),
            &file,
            &roots
        ));
        // Reading a file emits IN_OPEN; acting on it would spin this loop forever.
        assert!(!interesting(
            &EventKind::Access(AccessKind::Open(AccessMode::Read)),
            &file,
            &roots
        ));
        assert!(!interesting(&EventKind::Other, &file, &roots));
        // Directories and dot paths are never events worth handling.
        assert!(!interesting(
            &EventKind::Create(CreateKind::Folder),
            &root,
            &roots
        ));
        assert!(!interesting(
            &EventKind::Create(CreateKind::File),
            &root.join(".locks/n-AAAA.lock"),
            &roots
        ));
        // A vault that itself lives under a dot directory is still watchable.
        let hidden_root = dir.path().join(".hidden/notes");
        let hidden_file = write(dir.path(), ".hidden/notes/n-BBBB.md", "x");
        assert!(interesting(
            &EventKind::Create(CreateKind::File),
            &hidden_file,
            &[hidden_root]
        ));
    }

    #[test]
    fn the_indexed_notice_is_the_documented_one() {
        assert_eq!(
            INDEXED_NOTICE,
            "watch: indexed unavailable — watching for reconcile only"
        );
    }
}
