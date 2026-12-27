//! Task lifecycle verbs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Utc};

use crate::config::Config;
use crate::domain::claim_session::{held_from_meta, ClaimSession, HeldSession};
use crate::domain::recur::{self, Due, Rule};
use crate::domain::select::SortKey;
use crate::domain::taskline;
use crate::domain::{deps, validate_owner, AppendOpts, Filter};
use crate::error::{Result, ShardsError};
use crate::fm::{write_doc, Doc, Meta, Row, Value, View};
use crate::ids::generate_id;
use crate::model::common::{meta_str, meta_strings, meta_time, optional_str, ts_value};
use crate::model::task::{is_terminal, Task, TASK_PRIORITIES, TASK_STATUSES};
use crate::model::{ordered, TASK_FIELDS};
use crate::spaces::Space;
use crate::storage::trash::Placed;
use crate::storage::{create_lock, entity_lock, hold, iter_md, safe_resolve};
use crate::text::{
    append_to_end, append_under_section, edit_distance, format_block, format_stamp, slugify,
};
use crate::timefmt::{iso_seconds_z, iso_z, now_local, now_utc, parse_since, today_local, Zone};

/// The two folders a task can live in, walked in this order and never recursively.
pub const TASK_SUBDIRS: [&str; 2] = ["open", "done"];

/// The heading `finish` writes.
pub const OUTCOME_HEADING: &str = "## Outcome";
/// The heading `cancel` writes.
pub const CANCELLED_HEADING: &str = "## Cancelled";

/// How old a claim must be before a peer may take it over, judged from `updated`.
///
/// A claim writes `status`, `claimed_by` and `updated` and nothing else, so the `updated`
/// stamp is the claim's only age signal. One value serves the takeover gate and the `status`
/// census, so the two can never disagree about what "stale" means. Widening it to a real
/// lease stamp is a schema decision, not a tweak.
pub const CLAIM_STALE_WINDOW: &str = "2d";

/// The body section a takeover appends under. The frontmatter has no room for the previous
/// holder, so this is the audit trail a later reader finds.
pub const CLAIM_HISTORY_SECTION: &str = "Claim history";

/// Whether a claim last written at `updated` is old enough to be taken over.
///
/// An absent or unreadable stamp is never stale: a takeover has to be provable, never
/// assumed, so a hand-edited file cannot hand its claim to the next caller.
pub fn claim_is_stale(updated: Option<DateTime<Utc>>) -> bool {
    let Some(updated) = updated else {
        return false;
    };
    parse_since(CLAIM_STALE_WINDOW).is_ok_and(|cutoff| updated < cutoff)
}

/// Whether `task` carries a claim a peer may take over: it is claimed, someone holds it, and
/// its claim is past [`CLAIM_STALE_WINDOW`]. The read surfaces use this one predicate so a row
/// marked recoverable and a takeover that succeeds always agree.
pub fn claim_is_recoverable(task: &Task) -> bool {
    task.status == "claimed"
        && task
            .claimed_by
            .as_deref()
            .is_some_and(|who| !who.is_empty())
        && claim_is_stale(task.updated)
}

/// Which slice of the task list a caller wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Availability {
    #[default]
    Any,
    /// `status == open && claimed_by == null` — the Python meaning, dependency-blind.
    Available,
    /// Available and unblocked.
    Ready,
    /// Open or claimed with at least one unsatisfied blocker.
    Blocked,
}

/// The two terminal transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal {
    Finish,
    Cancel,
}

impl Terminal {
    /// The section heading this transition appends under.
    pub fn heading(self) -> &'static str {
        match self {
            Terminal::Finish => OUTCOME_HEADING,
            Terminal::Cancel => CANCELLED_HEADING,
        }
    }

    /// The status this transition writes.
    pub fn status(self) -> &'static str {
        match self {
            Terminal::Finish => "done",
            Terminal::Cancel => "cancelled",
        }
    }

    /// The mutation verb the CLI reports.
    pub fn verb(self) -> &'static str {
        match self {
            Terminal::Finish => "finished",
            Terminal::Cancel => "cancelled",
        }
    }

    /// The verb for a status already on disk, so a no-op reports the state it found.
    pub fn verb_for(status: &str) -> Option<&'static str> {
        match status {
            "done" => Some(Terminal::Finish.verb()),
            "cancelled" => Some(Terminal::Cancel.verb()),
            _ => None,
        }
    }
}

/// What `task new` was asked to create.
///
/// The task-model-v2 values arrive as raw text and are validated before any lock or write.
/// For a field a fresh task starts empty (`due`, `deadline`, `recur`, `recur_from`, `section`,
/// `order`) an empty string is the same as absent. `parent` and `project` are the exception:
/// they name a relation, so an explicitly empty value is a validation error — see
/// [`required`].
#[derive(Clone, Debug, Default)]
pub struct NewTask {
    pub priority: Option<String>,
    pub tags: Vec<String>,
    pub owner: Option<String>,
    pub body: String,
    pub project: Option<String>,
    pub blocks: Vec<String>,
    pub blocked_by: Vec<String>,
    /// `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`, floating local time.
    pub due: Option<String>,
    /// `YYYY-MM-DD`.
    pub deadline: Option<String>,
    /// An RRULE subset string; stored in canonical spelling.
    pub recur: Option<String>,
    /// `due` | `completion`.
    pub recur_from: Option<String>,
    /// An existing task id.
    pub parent: Option<String>,
    pub section: Option<String>,
    pub order: Option<f64>,
}

/// What `task update` was asked to change.
///
/// `None` keeps a field. For `priority`, `project` and every v2 text field, `Some("")`
/// clears it: v1 keys become `null`, v2 keys are removed. `order: Some(None)` clears the rank.
#[derive(Clone, Debug, Default)]
pub struct UpdateTask {
    pub priority: Option<String>,
    pub tags: Option<String>,
    pub title: Option<String>,
    pub project: Option<String>,
    pub owner: Option<String>,
    pub blocks: Option<Vec<String>>,
    pub blocked_by: Option<Vec<String>>,
    /// Only `open` is accepted: it reopens a done or cancelled task (moving it back to
    /// `open/`, clearing `completed` and any stale claim) and clears `completed` on an open one.
    pub status: Option<String>,
    pub due: Option<String>,
    pub deadline: Option<String>,
    pub recur: Option<String>,
    pub recur_from: Option<String>,
    pub parent: Option<String>,
    pub section: Option<String>,
    pub order: Option<Option<f64>>,
}

/// What a `finish`/`cancel` reports.
#[derive(Clone, Debug)]
pub struct Terminated {
    pub task: Task,
    /// Dependents that became ready — a report; nothing is written to them.
    pub unblocked: Vec<String>,
    /// Set when a recurring task was advanced instead of closed, or when an `expected_due`
    /// precondition found it already advanced (then it is the current `due`).
    pub next_due: Option<String>,
    /// Things the caller should know that did not stop the call: a stored `recur` that does
    /// not parse (the task was closed instead), or a precondition that turned the call into a
    /// no-op.
    pub warnings: Vec<String>,
}

/// Task-only date predicates for `task list`, applied before the shared select so a limit
/// cannot defeat them. `before`/`after` compare on the calendar day of `due`; `overdue` also
/// reads a timed `due` against the local wall clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DueFilter {
    /// `due` strictly before this date.
    pub before: Option<NaiveDate>,
    /// `due` strictly after this date.
    pub after: Option<NaiveDate>,
    /// Not done or cancelled, with `due` before now (local time): a date-only `due` before
    /// today, or a timed `due` whose moment has passed — earlier today counts.
    pub overdue: bool,
    /// Has any `due`.
    pub has_due: bool,
}

impl DueFilter {
    fn is_empty(&self) -> bool {
        *self == DueFilter::default()
    }

    fn matches(&self, meta: &Meta, now: NaiveDateTime) -> bool {
        if self.is_empty() {
            return true;
        }
        let Some(due) = meta.get("due").and_then(Due::from_value) else {
            return false;
        };
        if self.before.is_some_and(|d| due.date >= d) {
            return false;
        }
        if self.after.is_some_and(|d| due.date <= d) {
            return false;
        }
        if self.overdue
            && (is_terminal(meta_str(meta, "status").unwrap_or("open")) || !is_past(due, now))
        {
            return false;
        }
        true
    }
}

/// A relation selector for `task list`: any value, the *absence* of the relation, or one exact
/// value.
///
/// `--parent none` / `--section none` select tasks where the relation is absent (product R12).
/// That is a predicate on the frontmatter, never a string comparison against the word "none":
/// before this the value went through [`Filter::extra`], so `none` matched only a task whose
/// `parent` field literally said `none`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sel {
    /// No predicate.
    #[default]
    Any,
    /// The key is absent, null, or blank.
    None,
    /// The key equals this value exactly.
    Is(String),
}

impl Sel {
    /// Read one `--parent` / `--section` value: exactly `none` selects the absence, anything
    /// else is an exact match. Case is significant, like every other section match.
    pub fn parse(value: Option<&str>) -> Sel {
        match value {
            None => Sel::Any,
            Some("none") => Sel::None,
            Some(v) => Sel::Is(v.to_string()),
        }
    }

    fn matches(&self, meta: &Meta, key: &str) -> bool {
        match self {
            Sel::Any => true,
            Sel::None => meta
                .get(key)
                .and_then(Value::as_scalar_text)
                .is_none_or(|text| text.trim().is_empty()),
            Sel::Is(want) => meta_str(meta, key) == Some(want.as_str()),
        }
    }
}

/// The task-only listing predicates, applied to the row set before `Availability` and the
/// shared [`Filter`] so neither readiness nor the limit can defeat them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskQuery {
    pub due: DueFilter,
    pub parent: Sel,
    pub section: Sel,
}

impl TaskQuery {
    fn matches(&self, meta: &Meta, now: NaiveDateTime) -> bool {
        self.due.matches(meta, now)
            && self.parent.matches(meta, "parent")
            && self.section.matches(meta, "section")
    }
}

/// A date-only `due` is past from the next day on; a timed one once its minute is behind
/// `now` (the rule the app's due chips use).
fn is_past(due: Due, now: NaiveDateTime) -> bool {
    match due.time {
        None => due.date < now.date(),
        Some(time) => due.date.and_time(time) < now,
    }
}

/// One validated frontmatter edit: `Some` sets the key, `None` removes it.
type Edit = (&'static str, Option<Value>);

// ---------------------------------------------------------------------------------------
// paths, scanning and validation
// ---------------------------------------------------------------------------------------

/// Full dependency authority is independent of which task paths a principal can see.
pub(crate) fn graph_rows(cfg: &Config) -> Vec<Row> {
    if cfg.spaces.principal().is_none() {
        return rows(cfg);
    }
    let mut full = cfg.clone();
    full.spaces.set_principal(None);
    rows(&full)
}

pub(crate) struct DesktopTaskReadiness {
    pub effective: Vec<String>,
    pub unsatisfied: Vec<String>,
    pub ready: bool,
    pub available_ready: bool,
}

pub(crate) type DesktopReadiness = std::collections::BTreeMap<String, DesktopTaskReadiness>;

fn project_task(
    row: &Row,
    id: &str,
    graph: &deps::ReadinessAll,
    today: NaiveDate,
) -> DesktopTaskReadiness {
    let (effective, unsatisfied, ready) = graph.projection(id);
    DesktopTaskReadiness {
        effective,
        unsatisfied,
        ready,
        available_ready: ready && is_available(&row.meta) && !rests(&row.meta, today),
    }
}

pub(crate) fn desktop_readiness(zone: Zone, rows: &[Row]) -> DesktopReadiness {
    let graph = deps::readiness_all(rows);
    let today = today_local(zone);
    rows.iter()
        .filter_map(|row| {
            let id = meta_str(&row.meta, "id")?;
            Some((id.to_string(), project_task(row, id, &graph, today)))
        })
        .collect()
}

pub(crate) fn desktop_task_readiness(
    zone: Zone,
    rows: &[Row],
    id: &str,
) -> Option<DesktopTaskReadiness> {
    let row = rows
        .iter()
        .rev()
        .find(|row| meta_str(&row.meta, "id") == Some(id))?;
    let graph = deps::readiness_all(rows);
    Some(project_task(row, id, &graph, today_local(zone)))
}

/// The sort keys `task list` accepts.
pub const TASK_SORT_KEYS: [SortKey; 6] = [
    SortKey::Updated,
    SortKey::Created,
    SortKey::Title,
    SortKey::Priority,
    SortKey::Due,
    SortKey::Order,
];

/// The stderr line `task next` prints when the queue is empty.
pub const NO_READY_TASK: &str = "no ready task";

/// The tasks space root, or the disabled-space validation error.
pub(crate) fn root(cfg: &Config) -> Result<&Path> {
    cfg.root(Space::Tasks)
}

/// `tasks/open` or `tasks/done`.
pub(crate) fn folder(cfg: &Config, sub: &str) -> Result<PathBuf> {
    Ok(root(cfg)?.join(sub))
}

/// Whether the tasks space resolves and at least one of its `open/` or `done/` folders exists.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn folders_present(cfg: &Config) -> bool {
    let Ok(base) = root(cfg) else {
        return false;
    };
    TASK_SUBDIRS.iter().any(|sub| base.join(sub).is_dir())
}

/// Every task file, `open/` then `done/`, non-recursively — the canonical scope.
pub(crate) fn task_files(cfg: &Config) -> Vec<PathBuf> {
    all_task_files(cfg)
        .into_iter()
        .filter(|p| crate::mcp::remote::visible_path(cfg, p))
        .collect()
}

/// [`task_files`] without the caller's visibility filter. Only the allocator uses this.
fn all_task_files(cfg: &Config) -> Vec<PathBuf> {
    let Ok(base) = root(cfg) else {
        return Vec::new();
    };
    TASK_SUBDIRS
        .iter()
        .flat_map(|sub| iter_md(&base.join(sub), false, &[]))
        .collect()
}

/// Id-only resolution: the file in `open/` or `done/` whose stem is exactly `id`.
///
/// A title slug never resolves a task. A corrupt sibling never blocks a different id, because
/// a non-matching file is never read.
pub(crate) fn resolve(cfg: &Config, id: &str) -> Result<PathBuf> {
    // The id is checked before it is joined to anything, so `task get ''` is an id error
    // rather than a lookup that misses.
    check_id(id)?;
    // `task_files` degrades to `[]` when the space is disabled so cross-space scans survive;
    // a verb addressing the space must still fail validation rather than report not-found.
    root(cfg)?;
    root(cfg)?;
    for path in task_files(cfg) {
        if path.file_stem().and_then(|s| s.to_str()) == Some(id) {
            return safe_resolve(&cfg.spaces, &path);
        }
    }
    Err(not_found(cfg, id))
}

/// `TaskNotFound` with up to five near-miss ids attached.
pub(crate) fn not_found(cfg: &Config, id: &str) -> ShardsError {
    ShardsError::TaskNotFound(id.to_string()).with_candidates(near_ids(cfg, id))
}

/// The five ids closest to `target` by edit distance over their slugs.
fn near_ids(cfg: &Config, target: &str) -> Vec<String> {
    let want = slugify(target);
    let mut scored: Vec<(usize, String)> = task_files(cfg)
        .into_iter()
        .filter_map(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .map(|s| (edit_distance(&want, &slugify(s)), s.to_string()))
        })
        .collect();
    scored.sort_by(|a, b| a.1.cmp(&b.1));
    scored.sort_by_key(|(d, _)| *d);
    scored.into_iter().take(5).map(|(_, id)| id).collect()
}

/// Whether any task file already carries this id.
pub(crate) fn id_taken(cfg: &Config, candidate: &str) -> bool {
    all_task_files(cfg)
        .iter()
        .any(|p| p.file_stem().and_then(|s| s.to_str()) == Some(candidate))
        // A file the walk skips (oversized or not UTF-8) still holds its name.
        || root(cfg).is_ok_and(|base| {
            TASK_SUBDIRS.iter().any(|sub| {
                base.join(sub)
                    .join(format!("{candidate}.md"))
                    .symlink_metadata()
                    .is_ok()
            })
        })
}

/// A validated view, or not-found — the corrupt-entity rule, in one place.
pub(crate) fn validated(meta: &Meta, id: &str) -> Result<Task> {
    use crate::domain::FromMeta;
    Task::from_meta(meta).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))
}

/// `invalid priority: 'x' (use urgent, high, normal, low)` — checked before any lock or write.
pub fn validate_priority(priority: Option<&str>) -> Result<()> {
    match priority {
        None => Ok(()),
        Some(p) if TASK_PRIORITIES.contains(&p) => Ok(()),
        Some(p) => Err(ShardsError::Validation(format!(
            "invalid priority: '{p}' (use {})",
            TASK_PRIORITIES.join(", ")
        ))),
    }
}

/// `unknown status: x (use open, claimed, done, cancelled)` — trims, drops empties,
/// order-preserving dedupe, and names every offender.
pub fn parse_status_csv(value: &str) -> Result<Option<Vec<String>>> {
    let statuses = crate::domain::select::parse_csv(value);
    if statuses.is_empty() {
        return Ok(None);
    }
    let unknown: Vec<&str> = statuses
        .iter()
        .filter(|s| !TASK_STATUSES.contains(&s.as_str()))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Err(ShardsError::Validation(format!(
            "unknown status: {} (use {})",
            unknown.join(", "),
            TASK_STATUSES.join(", ")
        )));
    }
    Ok(Some(statuses))
}

/// The raw text of a v2 field: `None` keeps, `Some("")` clears (an edit removing the key).
/// A create-time value: present and non-blank, else unset.
fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|s| !s.trim().is_empty())
}

/// The `task list` flags that name a relation, with what a real value looks like.
///
/// These are the filters a blank value makes unmatchable: an empty `parent` is not "every
/// root task" and an empty `project` is not "every unlinked task", they are ids that cannot
/// exist. `--section ''` is left out on purpose: shards#39 names only these two, and its
/// empty matches nothing for the same reason — reported, not redefined here.
const RELATION_FILTERS: [(&str, &str); 2] = [
    ("parent", "needs a task id"),
    ("project", "needs a note id"),
];

/// A relation filter that was typed with a blank value is a usage error, not an empty result.
///
/// Before this `task list --parent ''` and `--project ''` exited 0 with zero rows, which reads
/// as "no matches" for a filter that can never match — the shards#39 class, one layer up from
/// the create-time flags. Every `task list` path (CLI and MCP) builds a [`Filter`], so the
/// check sits at the one place they both reach.
fn validate_relation_filters(f: &Filter) -> Result<()> {
    for (key, values) in &f.extra {
        let Some((_, needs)) = RELATION_FILTERS.iter().find(|(k, _)| k == key) else {
            continue;
        };
        if let Some(blank) = values.iter().find(|v| v.trim().is_empty()) {
            return Err(ShardsError::Validation(format!(
                "invalid {key}: '{blank}' ({needs})"
            )));
        }
    }
    Ok(())
}

/// A create-time flag that was typed. `None` means the flag was not given.
///
/// Create has nothing to clear, so a present but blank value is an error rather than
/// "absent": a dropped value is a lost capture, and for a relation it is a lost one silently.
fn required<'a>(flag: &str, needs: &str, value: &'a Option<String>) -> Result<Option<&'a str>> {
    match value.as_deref() {
        None => Ok(None),
        Some(v) if v.trim().is_empty() => Err(ShardsError::Validation(format!(
            "invalid {flag}: '{v}' ({needs})"
        ))),
        Some(v) => Ok(Some(v.trim())),
    }
}

/// `invalid task id: '{id}'` for anything that cannot name one ordinary file in the space.
///
/// An id reaches a path in two places — the entity lock and the resolver — and both go through
/// here first, so a bad id is always an id error and never a filesystem sandbox escape.
pub(crate) fn check_id(id: &str) -> Result<()> {
    let plain = !id.trim().is_empty()
        && id != "."
        && id != ".."
        && !id.starts_with('.')
        && !id.contains(['/', '\\', '\0']);
    if plain {
        Ok(())
    } else {
        Err(ShardsError::Validation(format!("invalid task id: '{id}'")))
    }
}

/// The entity lock for `id`, once the id is known to be one ordinary path component.
///
/// Every mutating verb locks *before* it resolves its target, so this is the first point where
/// an id is joined into a path — and therefore where a malformed one has to stop.
pub(crate) fn lock_entity(cfg: &Config, id: &str) -> Result<crate::storage::LockGuard> {
    check_id(id)?;
    hold(&entity_lock(root(cfg)?, id)?)
}

fn text_edit(value: Option<&str>) -> Option<Option<&str>> {
    value.map(|v| {
        let t = v.trim();
        (!t.is_empty()).then_some(t)
    })
}

/// Validate every v2 value except `parent` (which needs the graph) into edits, before any
/// lock or write. Shared by `create` (where "" means unset) and `update` (where "" clears).
#[allow(clippy::too_many_arguments)]
fn v2_edits(
    due: Option<&str>,
    deadline: Option<&str>,
    recur: Option<&str>,
    recur_from: Option<&str>,
    section: Option<&str>,
    order: Option<Option<f64>>,
) -> Result<Vec<Edit>> {
    let mut edits: Vec<Edit> = Vec::new();
    if let Some(value) = text_edit(due) {
        edits.push(("due", value.map(Due::parse).transpose()?.map(Due::to_value)));
    }
    if let Some(value) = text_edit(deadline) {
        let date = value.map(recur::parse_deadline).transpose()?;
        edits.push(("deadline", date.map(recur::date_value)));
    }
    if let Some(value) = text_edit(recur) {
        let rule = value.map(Rule::parse).transpose()?;
        edits.push(("recur", rule.map(|r| Value::str(r.to_string()))));
    }
    if let Some(value) = text_edit(recur_from) {
        if let Some(v) = value {
            recur::validate_recur_from(v)?;
        }
        edits.push(("recur_from", value.map(Value::str)));
    }
    if let Some(value) = text_edit(section) {
        edits.push(("section", value.map(Value::str)));
    }
    if let Some(value) = order {
        edits.push(("order", value.map(order_value).transpose()?));
    }
    Ok(edits)
}

/// The model's cross-field rules (task-model-v2/3), applied to the map a write would persist.
///
/// `due_cleared` is true when this write explicitly emptied `due`: a recurrence rule that
/// stays set then refuses the write instead of silently picking a new date. `recur_written` is
/// true when this write set a freshly validated rule, the only case where a missing `due` is
/// filled from the schedule — an unrelated update never invents a date on a hand-edited file.
///
/// A stored key is read leniently here: `recur` counts by presence (a hand-edited rule still
/// makes the task recurring), while the default needs a rule this write parsed.
fn recur_rules(
    meta: &mut Meta,
    due_cleared: bool,
    recur_written: bool,
    today: NaiveDate,
) -> Result<()> {
    let recurring = meta_str(meta, "recur").is_some_and(|rule| !rule.trim().is_empty());
    if !recurring {
        // R11 removes `recur_from` alongside `recur`; a survivor means no rule is left to
        // anchor it.
        if meta_str(meta, "recur_from").is_some_and(|from| !from.trim().is_empty()) {
            return Err(ShardsError::Validation("recur_from requires recur".into()));
        }
        return Ok(());
    }
    let has_due = meta.get("due").is_some_and(|value| !value.is_null());
    if has_due {
        return Ok(());
    }
    if due_cleared {
        return Err(ShardsError::Validation("recur requires due".into()));
    }
    if recur_written {
        let raw = meta_str(meta, "recur").unwrap_or_default();
        let rule = Rule::parse(raw)?;
        let next = rule.first_on_or_after(today).ok_or_else(|| {
            ShardsError::Validation(format!(
                "recur '{rule}' has no occurrence on or after {today}"
            ))
        })?;
        // A defaulted first occurrence can itself clamp (yearly `BYMONTH=2` from the 31st):
        // pin the day the series was meant to fall on, or the next finish would anchor on the
        // clamped date and drift. An unclamped default keeps the rule exactly as written.
        if next.day() != today.day() {
            if let Some(pinned) = rule.pinned_to(today) {
                meta.insert("recur".into(), Value::str(pinned.to_string()));
            }
        }
        meta.insert(
            "due".into(),
            Due {
                date: next,
                time: None,
            }
            .to_value(),
        );
    }
    Ok(())
}

/// A finite rank as a frontmatter number: an integral value stays an integer on disk.
fn order_value(order: f64) -> Result<Value> {
    if !order.is_finite() {
        return Err(ShardsError::Validation(format!(
            "invalid order: '{order}' (use a finite number)"
        )));
    }
    // 2^53: every integer up to here is exactly representable, so the cast is lossless.
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if order.fract() == 0.0 && order.abs() < EXACT {
        #[allow(clippy::cast_possible_truncation)]
        let int = order as i64;
        return Ok(Value::Int(int));
    }
    Ok(Value::Float(order))
}

/// Parse an `--order` flag value: a finite number, or "" to clear.
pub fn parse_order(value: &str) -> Result<Option<f64>> {
    let text = value.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
        .map(Some)
        .ok_or_else(|| {
            ShardsError::Validation(format!("invalid order: '{text}' (use a finite number)"))
        })
}

/// `parent` must name an existing task, never the task itself, and never close a cycle.
fn validate_parent(rows: &[Row], id: Option<&str>, parent: &str) -> Result<()> {
    if id == Some(parent) {
        return Err(ShardsError::Validation(format!(
            "invalid parent: '{parent}' (a task cannot be its own parent)"
        )));
    }
    let parents: HashMap<&str, Option<&str>> = rows
        .iter()
        .filter_map(|r| {
            let rid = meta_str(&r.meta, "id").filter(|i| i.starts_with("t-"))?;
            Some((rid, meta_str(&r.meta, "parent")))
        })
        .collect();
    if !parents.contains_key(parent) {
        return Err(ShardsError::Validation(format!(
            "invalid parent: '{parent}' (no such task)"
        )));
    }
    let Some(id) = id else {
        return Ok(());
    };
    // Walk up from the proposed parent; reaching `id` means the edit closes a loop. The step
    // bound also ends a walk through a pre-existing hand-made cycle.
    let mut chain: Vec<&str> = vec![id, parent];
    let mut cursor = parents.get(parent).copied().flatten();
    for _ in 0..=parents.len() {
        let Some(next) = cursor else {
            return Ok(());
        };
        chain.push(next);
        if next == id {
            return Err(ShardsError::Validation(format!(
                "parent cycle: {}",
                chain.join(" -> ")
            )));
        }
        cursor = parents.get(next).copied().flatten();
    }
    Ok(())
}

/// Apply validated edits to a frontmatter map in place. A removal keeps the relative order
/// of every other key (IndexMap `shift_remove`, never `swap_remove`).
fn apply_edits(meta: &mut Meta, edits: Vec<Edit>) {
    for (key, value) in edits {
        match value {
            Some(v) => {
                meta.insert(key.to_string(), v);
            }
            None => {
                meta.shift_remove(key);
            }
        }
    }
}

/// Write a task document to `path` under the sandbox.
///
/// The body's managed task line is re-emitted from this frontmatter first, so every verb —
/// create, update, finish, append, set-body — leaves the file with the one canonical line and
/// no stale copy. The digest of that exact line is stored as `line_digest`: it is the baseline a
/// later read compares against to tell an editor's change from a frontmatter one. A body that
/// never had a line gains one here: that is the legacy migration, and it happens on the first
/// Shards write to the file rather than behind a separate verb.
///
/// `actor` is the acting identity (R19), resolved by the caller from the process — `[core].agent`
/// / `$SHARDS_AGENT` for the CLI and MCP, `[core].me` for the app — never from a tool argument.
/// It is written as `updated_by`; when no actor resolves the key is removed, so a stale stamp
/// never names the wrong writer. This is the one funnel every task writer goes through, which is
/// what makes "every write records its actor" true by construction. `created_by` is not touched
/// here: `create` writes it once.
pub(crate) fn persist(cfg: &Config, path: &Path, doc: &Doc, actor: Option<&str>) -> Result<()> {
    keep_editor_version(cfg, path, doc)?;
    write_doc(&cfg.spaces, path, &stamped(doc, actor))
}

/// [`persist`] for a write nobody asked for: it gives way when the file is no longer the one
/// `doc` was read from, so a delete or a newer edit wins. `false` means nothing was written.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn persist_unchanged(
    cfg: &Config,
    path: &Path,
    doc: &Doc,
    actor: Option<&str>,
) -> Result<bool> {
    let seen = doc.origin.as_deref();
    crate::fm::replace_doc(&cfg.spaces, path, &stamped(doc, actor), seen)
}

/// The document as Shards writes it: canonical line and digest, and who wrote it.
fn stamped(doc: &Doc, actor: Option<&str>) -> Doc {
    let (line, body) = taskline::canonical(&doc.meta, &doc.body);
    let mut meta = doc.meta.clone();
    match actor.filter(|actor| !actor.is_empty()) {
        Some(actor) => {
            meta.insert("updated_by".into(), Value::str(actor));
        }
        None => {
            meta.shift_remove("updated_by");
        }
    }
    if let Some(line) = line {
        meta.insert("line_digest".into(), Value::str(taskline::digest(&line)));
    }
    ordered(&TASK_FIELDS, &Doc::new(meta, body))
}

/// The sha256 of a description, lowercase hex — the token a caller passes back to refuse a
/// write it would otherwise clobber.
///
/// A hash, not a timestamp: a Markdown editor saves a body without touching `updated`, so only
/// a digest of the content itself can tell "the description I read" from "the description here
/// now" (`docs/spec/features/desktop-app/tech.md` § Core seams S2, DR1).
pub fn body_sha256(body: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The task reader with its two failures kept apart.
///
/// A file that is there but unparsable is [`ShardsError::Malformed`], never "no such task": a
/// caller that reads "gone" deletes what it thinks is gone, and a truncated save is not a
/// deletion.
fn readable_task_doc(cfg: &Config, id: &str, path: &Path) -> Result<Doc> {
    read_task_doc(cfg, path).ok_or_else(|| {
        if path.exists() {
            ShardsError::Malformed {
                path: path.to_path_buf(),
            }
        } else {
            ShardsError::TaskNotFound(id.to_string())
        }
    })
}

/// Who the vault says wrote last: the claim, else the owner. Best-effort attribution, the same
/// one a surface shows for a "changed on disk" notice — the vault records no writer for a save
/// made in a plain editor.
fn holder_of(doc: &Doc) -> Option<String> {
    meta_str(&doc.meta, "claimed_by")
        .or_else(|| meta_str(&doc.meta, "owner"))
        .map(str::to_string)
}

/// How many same-stamp archive slots one id can try. Two archives for one id inside one
/// microsecond is already impossible under the entity lock; the bound keeps the search total.
const ARCHIVE_SLOTS: u32 = 64;

/// The first free archive path `<dir>/<base>[-n].md`.
///
/// Every caller runs it under the entity lock, so for one id there is exactly one writer at a
/// time and the `exists` check cannot be raced by a Shards peer: an archive is picked only when
/// the slot is genuinely free, and an existing kept version is never overwritten. The suffix is
/// for the two archives that share one namespace — an editor save kept mid-write and a refused
/// draft — landing within the same microsecond.
pub(crate) fn free_archive_path(dir: &Path, base: &str) -> PathBuf {
    for n in 0..ARCHIVE_SLOTS {
        let name = if n == 0 {
            format!("{base}.md")
        } else {
            format!("{base}-{n}.md")
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    // Unreachable under the lock; keep the draft at the last slot rather than drop it.
    dir.join(format!("{base}-{ARCHIVE_SLOTS}.md"))
}

/// `<tasks-root>/.conflicts/`, where every losing version is kept.
pub(crate) fn conflicts_dir(cfg: &Config) -> Result<PathBuf> {
    Ok(root(cfg)?.join(".conflicts"))
}

/// Keep the draft this write was refused for, as the file it would have landed as.
///
/// `<tasks>/.conflicts/` is dot-prefixed, so the walk never sees it and it is never an entity:
/// one id, one task file. It is the same folder `persist` uses when an editor's save lands
/// mid-write, so both losing sides of a race end up in one place a human can look.
fn keep_refused_draft(
    cfg: &Config,
    doc: &Doc,
    id: &str,
    body: &str,
    actor: Option<&str>,
) -> Result<PathBuf> {
    let dir = conflicts_dir(cfg)?;
    std::fs::create_dir_all(&dir)?;
    let stamp = iso_z(&now_utc()).replace(':', "-");
    let dest = free_archive_path(&dir, &format!("{id}.{stamp}"));
    let dest = safe_resolve(&cfg.spaces, &dest)?;
    let mut candidate = doc.clone();
    // An archive is written, never compared against: no baseline, so `persist` cannot mistake
    // its own absence for an editor's save.
    candidate.origin = None;
    candidate.body = body.to_string();
    let related = crate::domain::resolve_wikilinks(cfg, &candidate.body);
    candidate
        .meta
        .insert("related".into(), Value::strings(related));
    persist(cfg, &dest, &candidate, actor)?;
    Ok(dest)
}

/// Keep the version an editor wrote if it landed between this document's read and this write.
///
/// Shards reads, edits and writes the whole file, so an editor's save in that window would
/// otherwise be lost. The whole file is compared with the bytes read, not just the managed line,
/// because a plain editor can also change the body. When they differ, the on-disk version is
/// copied to `<tasks-root>/.conflicts/` before our write replaces it. The directory is
/// dot-prefixed, so it is never walked and never an entity — one id, one task file.
fn keep_editor_version(cfg: &Config, path: &Path, doc: &Doc) -> Result<()> {
    let (Some(baseline), Some(id)) = (doc.origin.as_deref(), meta_str(&doc.meta, "id")) else {
        return Ok(());
    };
    let Ok(current) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    if current == baseline {
        return Ok(());
    }
    // If the editor's bytes cannot be kept, this write must not discard them.
    copy_to_conflicts(cfg, id, &current).map(|_| ())
}

/// Copy `content` to `<tasks-root>/.conflicts/<id>.<stamp>.md` and return the new path.
fn copy_to_conflicts(cfg: &Config, id: &str, content: &str) -> Result<PathBuf> {
    let dir = conflicts_dir(cfg)?;
    std::fs::create_dir_all(&dir)?;
    let stamp = iso_z(&now_utc()).replace(':', "-");
    let dest = free_archive_path(&dir, &format!("{id}.{stamp}"));
    let dest = safe_resolve(&cfg.spaces, &dest)?;
    crate::storage::atomic_write(&dest, content)?;
    Ok(dest)
}

/// Keep the current bytes of one task file in `.conflicts/` before a sync replaces them.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn keep_conflict_copy(cfg: &Config, path: &Path, id: &str) -> Result<PathBuf> {
    let current = std::fs::read_to_string(path)?;
    copy_to_conflicts(cfg, id, &current)
}

/// The one task reader: the shared safe reader, with any editor's change applied in memory.
///
/// A read never writes. The managed line is compared with the `line_digest` Shards stored when it
/// last wrote the file: a different digest means an editor rewrote the line, so its checkbox,
/// title, `due` and `recur` are folded into the parsed frontmatter; an equal one means the
/// frontmatter moved instead, and the frontmatter wins (R4). With no stored digest there is no
/// baseline, so the frontmatter record wins and the line is re-rendered on the next write.
///
/// A ticked box is a completion. For a series it advances exactly one occurrence here, in
/// memory, and marks the document `pending`; the next write puts that state on disk, which
/// re-renders the line unchecked so the tick cannot advance a second time. A file whose first
/// line names another task keeps its frontmatter untouched — identity is the frontmatter id.
pub(crate) fn read_task_doc(cfg: &Config, path: &Path) -> Option<Doc> {
    let mut doc = crate::mcp::remote::read_doc(cfg, path)?;
    meta_str(&doc.meta, "id")?;
    fold_editor_line(&mut doc, None, today_local(cfg.zone()));
    Some(doc)
}

/// Fold an editor's rewrite of the managed line into the frontmatter, in memory.
///
/// `done_on` dates a tick that carries no `✅`; `None` means now. A sync merge passes the edit's
/// own date, so that merging the same change twice gives the same text.
pub(crate) fn fold_editor_line(doc: &mut Doc, done_on: Option<NaiveDate>, today: NaiveDate) {
    let Some(id) = meta_str(&doc.meta, "id") else {
        return;
    };
    let first = doc.body.lines().next().unwrap_or_default();
    let Some(mut line) = taskline::managed(&doc.body, id) else {
        return;
    };
    let stale = meta_str(&doc.meta, "line_digest")
        .is_some_and(|known| known != taskline::digest(first).as_str());
    if !stale {
        return;
    }
    line.done_on = line.done_on.or(done_on);
    let had_completed = doc.meta.get("completed").is_some();
    taskline::reconcile(&mut doc.meta, &line);
    if line.checked && !line.cancelled && !had_completed {
        doc.pending =
            taskline::advance_on_tick(&mut doc.meta, taskline::tick_instant(line.done_on), today);
    }
}

/// Move a terminal file into `done/` when it is not already there, creating the folder.
///
/// `finish`/`cancel` write in place and then move, so a crash between the two strands a
/// terminal file in `open/`; the idempotent branch calls this and heals it.
pub(crate) fn move_if_needed(src: &Path, dest: &Path) -> Result<()> {
    if src == dest {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(src, dest)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// verbs
// ---------------------------------------------------------------------------------------

pub fn create(cfg: &Config, title: &str, o: NewTask) -> Result<Task> {
    create_imported(cfg, title, o, &[], None)
}

/// [`create`], plus the hooks an importer needs: extra frontmatter keys written in the same
/// transaction, and a task that is already completed (written straight to `done/`).
///
/// A Todoist pull is the only caller. Keeping the id allocation, validation and write in one
/// place is what stops an importer from becoming a second, drifting task writer.
pub(crate) fn create_imported(
    cfg: &Config,
    title: &str,
    o: NewTask,
    extra: &[(String, Value)],
    completed: Option<DateTime<Utc>>,
) -> Result<Task> {
    // Every validation runs before any lock or write.
    // A task's title is the only thing a UI has to show, so a blank one is a rejected capture
    // rather than a file nobody can render (shards#39 residue: `task new ''` wrote
    // `title: ""`). Every other key is set afterwards, so nothing else is read first.
    if title.trim().is_empty() {
        return Err(ShardsError::Validation(format!(
            "invalid title: '{title}' (needs a title)"
        )));
    }
    validate_owner(cfg, o.owner.as_deref())?;
    validate_priority(o.priority.as_deref())?;
    // A create has nothing to clear, so an explicitly blank relation is an error rather than
    // "absent": silently dropping it is how a capture loses a subtask or a project link.
    let parent = required("parent", "needs a task id", &o.parent)?;
    let project = required("project", "needs a note id", &o.project)?;
    // Every other v2 value has an empty default on a fresh task, so "" is a true no-op there.
    let mut v2 = v2_edits(
        set(&o.due),
        set(&o.deadline),
        set(&o.recur),
        set(&o.recur_from),
        set(&o.section),
        o.order.map(Some),
    )?;
    // Cross-field rules on the map this create would write, before any lock: a rule with no
    // due date starts on its first occurrence on or after today (task-model-v2/3). Only the
    // due default can add a key here, so re-emitting it from the plan keeps `v2` complete.
    let mut planned = Meta::new();
    apply_edits(&mut planned, v2.clone());
    recur_rules(
        &mut planned,
        false,
        set(&o.recur).is_some(),
        today_local(cfg.zone()),
    )?;
    if let Some(due) = planned.get("due") {
        if !v2.iter().any(|(key, _)| *key == "due") {
            v2.push(("due", Some(due.clone())));
        }
    }

    // The graph is the full dependency authority, independent of a principal's visible paths.
    let existing = graph_rows(cfg);
    if let Some(parent) = parent {
        validate_parent(&existing, None, parent)?;
    }
    let now = now_utc();
    let related = crate::domain::resolve_wikilinks(cfg, &o.body);
    let done = completed.is_some();
    let open_dir = folder(cfg, if done { "done" } else { "open" })?;

    let task = {
        // The allocator lock spans id allocation AND the write.
        let _guard = hold(&create_lock(root(cfg)?))?;
        let device = cfg.sync.device.as_deref();
        let id = generate_id("t-", &iso_z(&now), title, device, &|c| id_taken(cfg, c));

        // A new node plus its proposed edges must not close a cycle.
        deps::check_acyclic(
            &with_lists(&existing, &id, &o.blocks, &o.blocked_by),
            &proposed_edges(&id, &o.blocks, &o.blocked_by),
        )?;

        let mut meta = Meta::new();
        meta.insert("id".into(), Value::str(&id));
        meta.insert("type".into(), Value::str("task"));
        meta.insert("title".into(), Value::str(title));
        meta.insert("tags".into(), Value::strings(o.tags.clone()));
        meta.insert(
            "owner".into(),
            optional_str(crate::domain::effective_owner(cfg, o.owner.as_deref()).as_deref()),
        );
        meta.insert("created".into(), ts_value(&now));
        meta.insert("updated".into(), ts_value(&now));
        meta.insert("related".into(), Value::strings(related));
        meta.insert(
            "status".into(),
            Value::str(if done { "done" } else { "open" }),
        );
        meta.insert("priority".into(), optional_str(o.priority.as_deref()));
        meta.insert("claimed_by".into(), Value::Null);
        meta.insert("project".into(), optional_str(project));
        meta.insert("blocks".into(), Value::strings(o.blocks.clone()));
        meta.insert("blocked_by".into(), Value::strings(o.blocked_by.clone()));
        // v2 keys exist only when set; TASK_FIELDS orders them on write.
        let mut v2 = v2.clone();
        if let Some(parent) = parent {
            v2.push(("parent", Some(Value::str(parent))));
        }
        apply_edits(&mut meta, v2);
        if let Some(at) = completed {
            meta.insert("completed".into(), ts_value(&at));
        }
        // Importer-owned keys are written here, in the same transaction and the same canonical
        // order, so an import never needs a second write to attach its link.
        for (key, value) in extra {
            meta.insert(key.clone(), value.clone());
        }
        // R19: `created_by` is written once, here, and no later write changes it. `updated_by`
        // is `persist`'s rule (it sets the same actor); it is inserted here as well so the task
        // this call returns carries the stamps the file now has. No actor resolves → no stamp,
        // and a v1-shaped file stays v1-shaped.
        if let Some(actor) = cfg.agent() {
            meta.insert("created_by".into(), Value::str(actor));
            meta.insert("updated_by".into(), Value::str(actor));
        }
        let meta = TASK_FIELDS.reorder(&meta);

        let task = validated(&meta, &id)?;
        // A new task lands in open/, or straight in done/ when it is created completed.
        let path = safe_resolve(&cfg.spaces, &open_dir.join(format!("{id}.md")))?;
        persist(cfg, &path, &Doc::new(meta, o.body.clone()), cfg.agent())?;
        task
    };

    // Best-effort mirrors: the authoritative side is already durable.
    deps::apply_mirrors(
        cfg,
        deps::mirror_edits(&task.id, &[], &o.blocks, &[], &o.blocked_by),
    );
    Ok(task)
}

pub fn update(cfg: &Config, id: &str, o: UpdateTask) -> Result<Task> {
    validate_owner(cfg, o.owner.as_deref())?;
    // An empty priority clears it; anything else must be in the vocabulary.
    let priority = o.priority.as_deref().map(str::trim);
    validate_priority(priority.filter(|p| !p.is_empty()))?;
    if let Some(status) = o.status.as_deref().map(str::trim) {
        if status != "open" {
            return Err(ShardsError::Validation(format!(
                "invalid status for update: '{status}' (only 'open' reopens a task; use task claim, finish or cancel)"
            )));
        }
    }
    let mut edits = v2_edits(
        o.due.as_deref(),
        o.deadline.as_deref(),
        o.recur.as_deref(),
        o.recur_from.as_deref(),
        o.section.as_deref(),
        o.order,
    )?;
    let due_cleared = matches!(text_edit(o.due.as_deref()), Some(None));
    let recur_written = matches!(text_edit(o.recur.as_deref()), Some(Some(_)));
    // R11: clearing `recur` also clears `recur_from`, unless this write sets a new
    // `recur_from` too — the cross-field rule then refuses that pair instead.
    if matches!(text_edit(o.recur.as_deref()), Some(None))
        && !edits.iter().any(|(key, _)| *key == "recur_from")
    {
        edits.push(("recur_from", None));
    }

    let before = graph_rows(cfg);
    if let Some(parent) = text_edit(o.parent.as_deref()) {
        if let Some(p) = parent {
            validate_parent(&before, Some(id), p)?;
        }
        edits.push(("parent", parent.map(Value::str)));
    }
    let (old_blocks, old_blocked_by) = node_lists(&before, id);
    let new_blocks = o.blocks.clone().unwrap_or_else(|| old_blocks.clone());
    let new_blocked_by = o
        .blocked_by
        .clone()
        .unwrap_or_else(|| old_blocked_by.clone());
    let edges_change = o.blocks.is_some() || o.blocked_by.is_some();
    if edges_change {
        deps::check_acyclic(
            &with_lists(&before, id, &new_blocks, &new_blocked_by),
            &proposed_edges(id, &new_blocks, &new_blocked_by),
        )?;
    }
    // The cross-field rules run on the map this write would leave on disk, from the same graph
    // scan the parent check uses, so a violation fails before the entity lock. The write
    // re-checks the map it actually reads: a plain editor can change the file in between.
    if let Some(row) = before
        .iter()
        .find(|row| meta_str(&row.meta, "id") == Some(id))
    {
        let mut planned = row.meta.clone();
        apply_edits(&mut planned, edits.clone());
        recur_rules(
            &mut planned,
            due_cleared,
            recur_written,
            today_local(cfg.zone()),
        )?;
    }

    let task = {
        let _guard = lock_entity(cfg, id)?;
        // Resolution happens again inside the lock (the TOCTOU rule).
        let path = resolve(cfg, id)?;
        let mut doc =
            read_task_doc(cfg, &path).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;
        // The state as read: every edit below is compared against it, so a write that changes
        // nothing is recognised before it touches `updated` or the file.
        let before = doc.meta.clone();
        // The map is mutated in place, so unknown keys and absent optionals round-trip.
        if let Some(p) = priority {
            doc.meta.insert(
                "priority".into(),
                optional_str(Some(p).filter(|p| !p.is_empty())),
            );
        }
        if let Some(t) = &o.title {
            doc.meta.insert("title".into(), Value::str(t));
        }
        if let Some(p) = o.project.as_deref().map(str::trim) {
            doc.meta.insert(
                "project".into(),
                optional_str(Some(p).filter(|p| !p.is_empty())),
            );
        }
        if let Some(owner) = o
            .owner
            .as_deref()
            .filter(|owner| !crate::domain::is_blank(owner))
        {
            doc.meta.insert("owner".into(), Value::str(owner));
        }
        if let Some(spec) = &o.tags {
            let existing = meta_strings(&doc.meta, "tags");
            let applied = crate::domain::apply_tag_spec(&existing, spec)?;
            doc.meta.insert("tags".into(), Value::strings(applied));
        }
        if let Some(list) = &o.blocks {
            doc.meta
                .insert("blocks".into(), Value::strings(list.clone()));
        }
        if let Some(list) = &o.blocked_by {
            doc.meta
                .insert("blocked_by".into(), Value::strings(list.clone()));
        }
        apply_edits(&mut doc.meta, edits);
        if o.status.is_some() {
            reopen(&mut doc.meta, id)?;
        }
        // The same rules on the map actually read under the lock, so a file that moved between
        // the pre-lock scan and here is still refused before it is written.
        recur_rules(
            &mut doc.meta,
            due_cleared,
            recur_written,
            today_local(cfg.zone()),
        )?;
        // No-op detection, before `updated` and before `persist`: an update that changes nothing
        // writes nothing, so the file stays byte-identical and both `updated` and `updated_by`
        // keep the values the last real write gave them.
        let changed = doc.meta != before;
        if changed {
            let now = now_utc();
            doc.meta.insert("updated".into(), ts_value(&now));
        }
        let task = validated(&doc.meta, id)?;
        if changed {
            persist(cfg, &path, &doc, cfg.agent())?;
        }
        // A reopened task leaves done/; a crash-stranded open file there is healed too.
        if !is_terminal(&task.status) {
            let open_path =
                safe_resolve(&cfg.spaces, &folder(cfg, "open")?.join(format!("{id}.md")))?;
            move_if_needed(&path, &open_path)?;
        }
        task
    };

    if edges_change {
        // A replace also retracts the mirrors it dropped, or the union rule would resurrect them.
        deps::apply_mirrors(
            cfg,
            deps::mirror_edits(
                id,
                &old_blocks,
                &new_blocks,
                &old_blocked_by,
                &new_blocked_by,
            ),
        );
    }
    Ok(task)
}

/// `update --status open`: a done or cancelled task becomes open again with no claim; an
/// open task just loses `completed`. A claimed task is refused — releasing someone's claim
/// is `task release`'s job, with its own ownership rule.
fn reopen(meta: &mut Meta, id: &str) -> Result<()> {
    let status = meta_str(meta, "status").unwrap_or("open").to_string();
    if status == "claimed" {
        let holder = meta_str(meta, "claimed_by")
            .unwrap_or("someone")
            .to_string();
        return Err(ShardsError::Validation(format!(
            "task {id} is claimed by {holder}; release it instead of reopening"
        )));
    }
    if is_terminal(&status) {
        meta.insert("status".into(), Value::str("open"));
        meta.insert("claimed_by".into(), Value::Null);
        clear_claim_session(meta);
    }
    meta.shift_remove("completed");
    Ok(())
}

pub fn append(cfg: &Config, id: &str, text: &str, o: AppendOpts) -> Result<Task> {
    let actor = o
        .actor
        .clone()
        .or_else(|| cfg.agent().map(str::to_string))
        .filter(|s| !s.is_empty());
    let block = format_block(text, o.timestamp, actor.as_deref());

    let _guard = lock_entity(cfg, id)?;
    let path = resolve(cfg, id)?;
    let mut doc =
        read_task_doc(cfg, &path).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;
    doc.body = match &o.section {
        Some(section) => append_under_section(&doc.body, &block, section),
        None => append_to_end(&doc.body, &block),
    };
    // Never a lifecycle transition: status and folder are untouched.
    let related = crate::domain::resolve_wikilinks(cfg, &doc.body);
    doc.meta.insert("related".into(), Value::strings(related));
    let now = now_utc();
    doc.meta.insert("updated".into(), ts_value(&now));
    let task = validated(&doc.meta, id)?;
    persist(cfg, &path, &doc, actor.as_deref())?;
    Ok(task)
}

/// Returns the task and its unsatisfied blockers (empty when it was ready).
pub fn claim(cfg: &Config, id: &str, claimer: &str, strict: bool) -> Result<(Task, Vec<String>)> {
    claim_with(cfg, id, claimer, strict, false)
}

/// [`claim`] plus the staleness-gated takeover.
///
/// `takeover` lets a different agent take a claim that has not been written for
/// [`CLAIM_STALE_WINDOW`] — the signal a killed process leaves behind. A claim inside the
/// window still returns the same `claim_conflict`, so the lock is never weakened. The previous
/// holder is recorded under [`CLAIM_HISTORY_SECTION`] in the task's own body.
pub fn claim_with(
    cfg: &Config,
    id: &str,
    claimer: &str,
    strict: bool,
    takeover: bool,
) -> Result<(Task, Vec<String>)> {
    claim_session_with(cfg, id, claimer, strict, takeover, None)
}

/// [`claim_with`] plus the session identity the claim is held under.
///
/// A same-actor reclaim from a different live session is a `claim_conflict`; the same session,
/// or either side carrying no session, stays the no-write no-op. The session keys are written
/// beside `claimed_by` in the same single write.
pub fn claim_session_with(
    cfg: &Config,
    id: &str,
    claimer: &str,
    strict: bool,
    takeover: bool,
    session: Option<&ClaimSession>,
) -> Result<(Task, Vec<String>)> {
    claim_session_confirmed(cfg, id, claimer, strict, takeover, session)
        .map(|(task, blockers, _)| (task, blockers))
}

/// [`claim_session_with`] that also says whether the claim is only tentative.
pub(crate) fn claim_session_confirmed(
    cfg: &Config,
    id: &str,
    claimer: &str,
    strict: bool,
    takeover: bool,
    session: Option<&ClaimSession>,
) -> Result<(Task, Vec<String>, bool)> {
    claim_view(cfg, id, claimer, strict, takeover, session)
        .map(|(view, blockers, tentative)| (view.item, blockers, tentative))
}

/// The frontmatter keys a session-owned claim adds beside `claimed_by`.
const CLAIM_SESSION_KEYS: [&str; 4] = [
    "claim_harness",
    "claim_session",
    "claim_label",
    "claim_link",
];

/// Drop every session key; called wherever `claimed_by` stops naming a holder.
pub(crate) fn clear_claim_session(meta: &mut Meta) {
    for key in CLAIM_SESSION_KEYS {
        meta.shift_remove(key);
    }
}

/// Replace the session keys with `session`'s (none when absent; the label only when set).
fn write_claim_session(meta: &mut Meta, session: Option<&ClaimSession>) {
    clear_claim_session(meta);
    if let Some(s) = session {
        meta.insert("claim_harness".into(), Value::str(&s.harness));
        meta.insert("claim_session".into(), Value::str(&s.session));
        if let Some(label) = &s.label {
            meta.insert("claim_label".into(), Value::str(label));
        }
    }
}

/// `<actor> (<harness> session <first 8 chars>)` for a session-aware conflict message.
fn held_owner_label(actor: &str, held: &HeldSession) -> String {
    match (&held.harness, &held.session) {
        (Some(h), Some(s)) => {
            let short: String = s.chars().take(8).collect();
            format!("{actor} ({h} session {short})")
        }
        (None, Some(s)) => {
            let short: String = s.chars().take(8).collect();
            format!("{actor} (session {short})")
        }
        _ => actor.to_string(),
    }
}

/// [`claim_locked`], then on a linked vault put the claim to the hub. Every surface claims through
/// here. The flag is `true` when the hub did not answer and the claim is only tentative.
pub(crate) fn claim_view(
    cfg: &Config,
    id: &str,
    claimer: &str,
    strict: bool,
    takeover: bool,
    session: Option<&ClaimSession>,
) -> Result<(View<Task>, Vec<String>, bool)> {
    // The entity lock is released when this returns: the pass needs it.
    let (view, blockers) = claim_locked(cfg, id, claimer, strict, takeover, session)?;
    #[cfg(not(target_family = "wasm"))]
    if cfg.sync.hub.is_some() && !is_terminal(&view.item.status) {
        let tentative = crate::sync::claim::confirm(cfg, id, claimer)?;
        return Ok((view, blockers, tentative));
    }
    Ok((view, blockers, false))
}

/// Retain the exact authorized document used by the claim for body-returning callers.
fn claim_locked(
    cfg: &Config,
    id: &str,
    claimer: &str,
    strict: bool,
    takeover: bool,
    session: Option<&ClaimSession>,
) -> Result<(View<Task>, Vec<String>)> {
    // Resolve first, so a missing task is not-found rather than "unblocked".
    resolve(cfg, id)?;

    let _guard = lock_entity(cfg, id)?;
    let path = resolve(cfg, id)?;
    let mut doc =
        read_task_doc(cfg, &path).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;

    // Readiness is derived from a scan taken *inside* the lock, and it is the same snapshot the
    // strict gate refuses on and the caller reports.
    //
    // `block` edits `blocked_by` under this same entity lock (`deps::amend_blocked_by`), so the
    // two writes serialise — but a snapshot read before the lock was granted is a claim about the
    // past, and an edge that landed while this call waited out the lock was invisible to it: a
    // strict claim then succeeded with an unsatisfied blocker. Re-deriving here is what makes the
    // decision and the write share one serialisation point. That covers remote admission too: a
    // principal-scoped caller cannot reuse a graph observed before waiting for this entity.
    //
    // The scan re-enters the walk while this lock is held. That is safe: the walk only reads
    // Markdown under the space roots and takes no lock of its own (`.locks/` is dot-prefixed and
    // skipped by construction), so it cannot re-enter this lock or any other.
    //
    // `graph_rows` is the full dependency authority: readiness is judged against every task, not
    // only the paths a principal can see, so visibility never turns a blocked task ready.
    let unsatisfied = deps::readiness(&graph_rows(cfg), id).unsatisfied;
    if strict && !unsatisfied.is_empty() {
        return Err(ShardsError::Blocked {
            task_id: id.to_string(),
            blockers: unsatisfied.join(", "),
        });
    }

    let status = meta_str(&doc.meta, "status").unwrap_or("open").to_string();
    // 1. Terminal is an idempotent no-op — checked BEFORE claimed_by, so claiming an
    //    already-finished task is a no-op rather than a conflict.
    let task = if is_terminal(&status) {
        validated(&doc.meta, id)?
    } else {
        let existing = meta_str(&doc.meta, "claimed_by").map(str::to_string);
        match existing {
            // 2. Same-owner reclaim: no write, `updated` untouched — unless the caller carries a
            //    session and the holder carries none (adopt: one write binds the session), or
            //    the caller is a different session of that owner (conflict; only a stale claim
            //    with `takeover` is replaced, and the previous session is recorded).
            Some(ref who) if who == claimer => {
                let held = held_from_meta(&doc.meta);
                let conflict = session.is_some_and(|s| s.conflicts(&held));
                let adopt = session.is_some() && held.session.is_none();
                if !conflict && !adopt {
                    validated(&doc.meta, id)?
                } else {
                    let now = now_utc();
                    if conflict {
                        let previous_updated = meta_time(&doc.meta, "updated");
                        if !(takeover && claim_is_stale(previous_updated)) {
                            return Err(ShardsError::ClaimConflict {
                                noun: "task",
                                task_id: id.to_string(),
                                existing_owner: held_owner_label(who, &held),
                            });
                        }
                        record_takeover(
                            cfg,
                            &mut doc,
                            claimer,
                            &held_owner_label(who, &held),
                            previous_updated,
                            "took over",
                            now,
                        );
                    }
                    write_claim_session(&mut doc.meta, session);
                    doc.meta.insert("status".into(), Value::str("claimed"));
                    doc.meta.insert("updated".into(), ts_value(&now));
                    let task = validated(&doc.meta, id)?;
                    persist(cfg, &path, &doc, cfg.agent())?;
                    task
                }
            }
            // 3. Someone else holds it. `takeover` is the only way through, and only once the
            //    claim is provably stale.
            Some(who) => {
                let previous_updated = meta_time(&doc.meta, "updated");
                if !(takeover && claim_is_stale(previous_updated)) {
                    return Err(ShardsError::ClaimConflict {
                        noun: "task",
                        task_id: id.to_string(),
                        existing_owner: who,
                    });
                }
                let now = now_utc();
                record_takeover(
                    cfg,
                    &mut doc,
                    claimer,
                    &who,
                    previous_updated,
                    "took over",
                    now,
                );
                doc.meta.insert("claimed_by".into(), Value::str(claimer));
                write_claim_session(&mut doc.meta, session);
                doc.meta.insert("status".into(), Value::str("claimed"));
                doc.meta.insert("updated".into(), ts_value(&now));
                let task = validated(&doc.meta, id)?;
                persist(cfg, &path, &doc, cfg.agent())?;
                task
            }
            // 4. Take it. `open` and `claimed` share a folder, so a claim never moves the file.
            None => {
                doc.meta.insert("claimed_by".into(), Value::str(claimer));
                write_claim_session(&mut doc.meta, session);
                doc.meta.insert("status".into(), Value::str("claimed"));
                let now = now_utc();
                doc.meta.insert("updated".into(), ts_value(&now));
                let task = validated(&doc.meta, id)?;
                persist(cfg, &path, &doc, cfg.agent())?;
                task
            }
        }
    };
    Ok((
        View {
            item: task,
            body: doc.body,
            path,
        },
        unsatisfied,
    ))
}

pub fn release(cfg: &Config, id: &str, releaser: &str, force: bool) -> Result<Task> {
    release_with(cfg, id, releaser, force, false, None)
}

/// [`release`] plus the staleness-gated takeover.
///
/// `takeover` clears a different holder's claim once it is older than [`CLAIM_STALE_WINDOW`],
/// so a peer can recover work whose owner died without the human-only `force`. A claim inside
/// the window is still refused, and `force` (unconditional) still wins over `takeover`.
pub fn release_with(
    cfg: &Config,
    id: &str,
    releaser: &str,
    force: bool,
    takeover: bool,
    session: Option<&ClaimSession>,
) -> Result<Task> {
    let _guard = lock_entity(cfg, id)?;
    let path = resolve(cfg, id)?;
    let mut doc =
        read_task_doc(cfg, &path).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;
    let status = meta_str(&doc.meta, "status").unwrap_or("open").to_string();
    if is_terminal(&status) {
        return validated(&doc.meta, id);
    }
    let Some(holder) = meta_str(&doc.meta, "claimed_by").map(str::to_string) else {
        // Releasing an unclaimed task is an idempotent no-op.
        return validated(&doc.meta, id);
    };
    let now = now_utc();
    // The same actor releasing from a different live session is refused unless the claim is
    // stale and `takeover` is set; absent session on either side stays compatible.
    if holder == releaser && !force {
        let held = held_from_meta(&doc.meta);
        if session.is_some_and(|s| s.conflicts(&held)) {
            let previous_updated = meta_time(&doc.meta, "updated");
            if !(takeover && claim_is_stale(previous_updated)) {
                return Err(ShardsError::ClaimConflict {
                    noun: "task",
                    task_id: id.to_string(),
                    existing_owner: held_owner_label(&holder, &held),
                });
            }
            record_takeover(
                cfg,
                &mut doc,
                releaser,
                &held_owner_label(&holder, &held),
                previous_updated,
                "released",
                now,
            );
        }
    }
    // `force` is a cooperation override and an audit affordance, never an auth check;
    // `takeover` is the narrow, staleness-gated override the MCP surface does carry.
    if holder != releaser && !force {
        let previous_updated = meta_time(&doc.meta, "updated");
        if !(takeover && claim_is_stale(previous_updated)) {
            return Err(ShardsError::ClaimConflict {
                noun: "task",
                task_id: id.to_string(),
                existing_owner: holder,
            });
        }
        record_takeover(
            cfg,
            &mut doc,
            releaser,
            &holder,
            previous_updated,
            "released",
            now,
        );
    }
    doc.meta.insert("claimed_by".into(), Value::Null);
    clear_claim_session(&mut doc.meta);
    doc.meta.insert("status".into(), Value::str("open"));
    doc.meta.insert("updated".into(), ts_value(&now));
    let task = validated(&doc.meta, id)?;
    persist(cfg, &path, &doc, cfg.agent())?;
    Ok(task)
}

/// Record a takeover under [`CLAIM_HISTORY_SECTION`] in the task's own body.
///
/// The frontmatter has no field for the previous holder (and this change adds none), so the
/// body block *is* the audit record: who acted, whose claim it was, and when that claim was
/// last written. The caller owns the single write; this only edits the document.
fn record_takeover(
    cfg: &Config,
    doc: &mut Doc,
    actor: &str,
    previous: &str,
    previous_updated: Option<DateTime<Utc>>,
    action: &str,
    now: DateTime<Utc>,
) {
    let seen = previous_updated.map_or_else(|| "unknown".to_string(), |t| iso_seconds_z(&t));
    let stamp = format_stamp(&iso_seconds_z(&now), Some(actor));
    let block = format!(
        "{stamp}\n{action} {previous}'s claim (last updated {seen}; stale window \
         {CLAIM_STALE_WINDOW})"
    );
    doc.body = append_under_section(&doc.body, &block, CLAIM_HISTORY_SECTION);
    let related = crate::domain::resolve_wikilinks(cfg, &doc.body);
    doc.meta.insert("related".into(), Value::strings(related));
}

/// Returns the task and the ids that became ready — a report; nothing is written to them.
///
/// A thin wrapper over [`terminate_report`] for callers that do not need `next_due`.
pub fn terminate(
    cfg: &Config,
    id: &str,
    kind: Terminal,
    text: Option<&str>,
    actor: Option<&str>,
) -> Result<(Task, Vec<String>)> {
    let report = terminate_report(cfg, id, kind, text, actor)?;
    Ok((report.task, report.unblocked))
}

/// `finish` / `cancel` with no precondition and no `--final`. See [`terminate_with`].
pub fn terminate_report(
    cfg: &Config,
    id: &str,
    kind: Terminal,
    text: Option<&str>,
    actor: Option<&str>,
) -> Result<Terminated> {
    terminate_with(cfg, id, kind, text, actor, None, false)
}

/// `finish` / `cancel`.
///
/// Finishing a task with a `recur` rule does not close it: `due` advances to the next
/// occurrence (and `deadline` by the same number of days), `status` stays `open`, any claim is
/// released, `completed` records now, the file stays in `open/` and nothing is appended to the
/// body. `final_` overrides that for one call: the series ends through the ordinary finish
/// (status `done`, `completed`, the `## Outcome` section, the file in `done/`, the rule kept in
/// the frontmatter as history) and no `next_due` is reported. When that advance clamps a day
/// the rule does not name (day 31 into April, Feb 29 into a common year) the rule is stored
/// with the day pinned, so the series never drifts. Every other finish sets `completed` and
/// moves the file to `done/`; a task linked to Todoist (`todoist_id`) always takes this path,
/// because Todoist owns its recurrence. A stored `recur` that does not parse never blocks a
/// finish: the task is closed and a warning says why.
///
/// A recurring finish is not idempotent on its own: each call advances once more. A caller
/// that may retry passes `expected_due`, the `due` it saw (`""` for none). When the stored
/// `due` differs, the recurring finish writes nothing and reports the current `due` with a
/// warning. The precondition does not apply to a one-off task, whose finish is idempotent, nor
/// to a `final_` finish, which closes the series instead of advancing it.
pub fn terminate_with(
    cfg: &Config,
    id: &str,
    kind: Terminal,
    text: Option<&str>,
    actor: Option<&str>,
    expected_due: Option<&str>,
    final_: bool,
) -> Result<Terminated> {
    let expected: Option<Option<Due>> = expected_due
        .map(|v| {
            if v.trim().is_empty() {
                Ok(None)
            } else {
                Due::parse(v)
                    .map(Some)
                    .map_err(|e| ShardsError::Validation(format!("expected_due: {e}")))
            }
        })
        .transpose()?;
    let done_path = safe_resolve(&cfg.spaces, &folder(cfg, "done")?.join(format!("{id}.md")))?;
    let mut next_due: Option<String> = None;
    let mut warnings: Vec<String> = Vec::new();
    let task = {
        let _guard = lock_entity(cfg, id)?;
        let path = resolve(cfg, id)?;
        let mut doc =
            read_task_doc(cfg, &path).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;
        let status = meta_str(&doc.meta, "status").unwrap_or("open").to_string();
        // A task mirrored from Todoist is a plain completion here: Todoist owns the next
        // occurrence, so the finish closes the file, the sync pushes one close, and the next
        // pull sets the new due. Advancing `due` locally would hide the completion.
        let linked = doc.meta.get("todoist_id").is_some();
        // `--final` is the one way to end a series: it takes the ordinary finish branch below
        // (done, completed, `## Outcome`, file in done/) instead of advancing the rule.
        let recurring = kind == Terminal::Finish && !final_ && !is_terminal(&status) && !linked;
        let recurrence = match doc.meta.get("recur").and_then(Value::as_scalar_text) {
            Some(rule) if recurring && !rule.trim().is_empty() => match Rule::parse(&rule) {
                Ok(parsed) => Some(parsed),
                Err(e) => {
                    // A malformed v2 field reads as absent and never blocks the task.
                    warnings.push(format!(
                        "{e}; the task was closed instead of repeating. To keep it repeating, \
                         reopen it (status open) and set a valid recur; an empty recur clears \
                         the rule"
                    ));
                    None
                }
            },
            _ => None,
        };
        let current = doc.meta.get("due").and_then(Due::from_value);
        if is_terminal(&status) {
            // Idempotent: no second section, no `updated` bump — but a crash-stranded file
            // still gets reconciled into done/.
            let task = validated(&doc.meta, id)?;
            move_if_needed(&path, &done_path)?;
            task
        } else if doc.pending {
            // The editor's tick already advanced this series in this read. Commit that one step
            // and stop: a repeated finish is the same completion, not a second occurrence.
            let task = validated(&doc.meta, id)?;
            persist(cfg, &path, &doc, cfg.agent())?;
            next_due = current.map(|d| d.to_string());
            task
        } else if recurrence.is_some() && expected.is_some_and(|want| want != current) {
            // A retried or stale finish: the series already moved. Write nothing.
            let shown = current.map_or_else(|| "none".to_string(), |d| d.to_string());
            let wanted = expected
                .flatten()
                .map_or_else(|| "none".to_string(), |d| d.to_string());
            warnings.push(format!(
                "due is {shown}, not the expected {wanted}; nothing changed (an earlier finish \
                 or an edit already moved it)"
            ));
            next_due = current.map(|d| d.to_string());
            validated(&doc.meta, id)?
        } else if let Some(rule) = recurrence {
            let now = now_utc();
            let from_completion = meta_str(&doc.meta, "recur_from") == Some("completion");
            let step = recur::advance(&rule, from_completion, current, today_local(cfg.zone()))?;
            doc.meta.insert("due".into(), step.due.to_value());
            if let Some(pinned) = &step.rule {
                doc.meta
                    .insert("recur".into(), Value::str(pinned.to_string()));
            }
            if let Some(deadline) = doc
                .meta
                .get("deadline")
                .and_then(recur::deadline_from_value)
            {
                let moved = recur::shift_days(deadline, step.delta_days);
                doc.meta.insert("deadline".into(), recur::date_value(moved));
            }
            doc.meta.insert("status".into(), Value::str("open"));
            doc.meta.insert("claimed_by".into(), Value::Null);
            clear_claim_session(&mut doc.meta);
            doc.meta.insert("completed".into(), ts_value(&now));
            doc.meta.insert("updated".into(), ts_value(&now));
            let task = validated(&doc.meta, id)?;
            // One write to the task's own file; it never leaves open/.
            persist(cfg, &path, &doc, cfg.agent())?;
            next_due = Some(step.due.to_string());
            task
        } else {
            let now = now_utc();
            let actor = actor
                .map(str::to_string)
                .or_else(|| cfg.agent().map(str::to_string))
                .filter(|s| !s.is_empty());
            let stamp = format_stamp(&iso_seconds_z(&now), actor.as_deref());
            let block = match text.filter(|t| !t.is_empty()) {
                Some(t) => format!("{stamp}\n{t}"),
                None => stamp,
            };
            let section = format!("{}\n\n{block}", kind.heading());
            doc.body = append_to_end(&doc.body, &section);
            let related = crate::domain::resolve_wikilinks(cfg, &doc.body);
            doc.meta.insert("related".into(), Value::strings(related));
            doc.meta.insert("status".into(), Value::str(kind.status()));
            if kind == Terminal::Finish {
                doc.meta.insert("completed".into(), ts_value(&now));
            }
            doc.meta.insert("updated".into(), ts_value(&now));
            let task = validated(&doc.meta, id)?;
            // Write-then-move: a crash between the two is repaired by the branch above.
            persist(cfg, &path, &doc, actor.as_deref())?;
            move_if_needed(&path, &done_path)?;
            task
        }
    };
    // The cascade is a report, computed from a fresh scan; no other file is ever written.
    // A task that stayed open (advanced, or a no-op) releases nothing.
    let unblocked = if is_terminal(&task.status) {
        deps::newly_ready(&graph_rows(cfg), id)
    } else {
        Vec::new()
    };
    Ok(Terminated {
        task,
        unblocked,
        next_due,
        warnings,
    })
}

pub fn get(cfg: &Config, id: &str) -> Result<View<Task>> {
    let path = resolve(cfg, id)?;
    let doc = read_task_doc(cfg, &path).ok_or_else(|| ShardsError::TaskNotFound(id.to_string()))?;
    let item = validated(&doc.meta, id)?;
    Ok(View {
        item,
        body: taskline::without_line(&doc.body, id),
        path,
    })
}

pub fn list(cfg: &Config, f: &Filter, av: Availability) -> Result<Vec<View<Task>>> {
    list_with(cfg, f, av, &TaskQuery::default())
}

/// `list` plus the task-only predicates, applied before the shared select.
pub fn list_with(
    cfg: &Config,
    f: &Filter,
    av: Availability,
    q: &TaskQuery,
) -> Result<Vec<View<Task>>> {
    list_with_counted(cfg, f, av, q).map(|(views, _)| views)
}

/// `list_with` plus the true match count before `f.limit` truncated the result.
///
/// A capped listing reports that count as its total, so `task list` can say "showing 20 of
/// 25" without walking or filtering the folder twice.
pub fn list_with_counted(
    cfg: &Config,
    f: &Filter,
    av: Availability,
    q: &TaskQuery,
) -> Result<(Vec<View<Task>>, usize)> {
    list_with_projection(cfg, f, av, q, false).map(|(views, count, _)| (views, count))
}

pub(crate) fn list_with_projection(
    cfg: &Config,
    f: &Filter,
    av: Availability,
    q: &TaskQuery,
    project: bool,
) -> Result<(Vec<View<Task>>, usize, Option<DesktopReadiness>)> {
    // A blank relation filter is a usage error, and finding out beats reading the folder.
    validate_relation_filters(f)?;
    // A blank `--parent` is the same lost relation: the selector is a predicate now, so the
    // check follows it here. A blank section stays a literal "match nothing", as before.
    if let Sel::Is(value) = &q.parent {
        if value.trim().is_empty() {
            return Err(ShardsError::Validation(format!(
                "invalid parent: '{value}' (needs a task id)"
            )));
        }
    }
    root(cfg)?;
    let now = now_local(cfg.zone());
    // Readiness is judged against the whole graph: an undated blocker must still block a
    // dated task, so the snapshot is taken before the predicates narrow the rows.
    let snapshot = graph_rows(cfg);
    let projection = project.then(|| desktop_readiness(cfg.zone(), &snapshot));
    let all: Vec<Row> = snapshot
        .iter()
        .filter(|r| {
            q.matches(&r.meta, now)
                && cfg
                    .spaces
                    .principal()
                    .is_none_or(|p| p.visible(&cfg.spaces, &r.path, &r.meta))
        })
        .cloned()
        .collect();
    // Availability and dates are applied before `select` so the limit cannot defeat them.
    let admitted: Vec<Row> = match av {
        Availability::Any => all,
        Availability::Available => all.into_iter().filter(|r| is_available(&r.meta)).collect(),
        Availability::Ready => {
            // One graph build for the whole slice: readiness is a property of the scan, not of
            // the row, so asking `deps::readiness` per row rebuilt the index O(n) times.
            let readiness = deps::readiness_all(&snapshot);
            let today = today_local(cfg.zone());
            all.into_iter()
                .filter(|r| {
                    is_available(&r.meta)
                        && !rests(&r.meta, today)
                        && meta_str(&r.meta, "id").is_some_and(|id| readiness.readiness(id).ready)
                })
                .collect()
        }
        Availability::Blocked => {
            let readiness = deps::readiness_all(&snapshot);
            all.into_iter()
                .filter(|r| {
                    !is_terminal(meta_str(&r.meta, "status").unwrap_or("open"))
                        && meta_str(&r.meta, "id")
                            .is_some_and(|id| !readiness.readiness(id).unsatisfied.is_empty())
                })
                .collect()
        }
    };
    let (views, count) = crate::domain::select_counted(admitted, f);
    Ok((views, count, projection))
}

/// R14: a recurring task whose due date is after today is resting — it is not ready work until
/// the day arrives. A non-recurring task with a future due stays ready, and a task with no due
/// date (a deadline alone, or neither) can never rest.
fn rests(meta: &Meta, today: NaiveDate) -> bool {
    let Some(recur) = meta_str(meta, "recur") else {
        return false;
    };
    Rule::parse(recur).is_ok()
        && meta
            .get("due")
            .and_then(Due::from_value)
            .is_some_and(|due| due.date > today)
}

/// `status == open && claimed_by == null` — excludes a hand-edited open task that still
/// carries a stale `claimed_by`, and never filters on owner.
fn is_available(meta: &Meta) -> bool {
    meta_str(meta, "status").unwrap_or("open") == "open" && meta_str(meta, "claimed_by").is_none()
}

/// Delete a task: the file leaves the vault and lands in the Trash, and the caller gets where.
///
/// The removal goes through [`crate::storage::trash`], so a delete is recoverable — see that
/// module for the platform Trash, the vault fallback and `SHARDS_TRASH`.
pub fn delete(cfg: &Config, id: &str) -> Result<(String, Placed)> {
    let _guard = lock_entity(cfg, id)?;
    // No read: a corrupt task is still deletable — that is the repair path.
    let path = resolve(cfg, id)?;
    let placed = cfg.trash_file(&path)?;
    Ok((id.to_string(), placed))
}

/// Delete a task and hand back its exact text and where it went, for a host that offers undo.
///
/// Same lock and resolution as [`delete`]; the read and the move both happen inside the lock,
/// so the text is exactly what was removed. Non-UTF-8 content is refused untouched.
pub fn delete_raw(cfg: &Config, id: &str) -> Result<(PathBuf, String, Placed)> {
    let _guard = lock_entity(cfg, id)?;
    let path = resolve(cfg, id)?;
    let (text, placed) = crate::storage::raw::take_utf8(cfg.vault(), &path)?;
    Ok((path, text, placed))
}

/// Replace a task's Markdown body, keeping its frontmatter.
///
/// The `append` write path with the body swapped instead of extended: `related` is
/// re-resolved from the new body's wikilinks and `updated` is bumped. An identical body is a
/// no-op that never rewrites the file. Never a lifecycle transition.
///
/// Unchecked: a caller that has no baseline in hand can still overwrite. [`set_body_checked`]
/// is the form every surface with a draft should use.
pub fn set_body(cfg: &Config, id: &str, body: &str) -> Result<Task> {
    set_body_checked(cfg, id, body, None)
}

/// Replace a task's body only if the description on disk is still the one the caller read.
///
/// `expected` is [`body_sha256`] of the description the caller last read (`task get --json`
/// reports it as `body_sha256`). One lock, one read: two writers that each read before either
/// wrote are serialised by the lock, so the later one would otherwise overwrite the earlier
/// one's body with no trace. With a baseline it is refused instead — nothing is written, the
/// draft is kept under `<tasks>/.conflicts/`, and [`ShardsError::Conflict`] names the sha the
/// file has now, the last writer, and that copy. Because the task file is never touched, a
/// refused write leaves its managed line and `line_digest` exactly as they were.
///
/// An identical body is a no-op before the comparison, so retrying a write that already landed
/// succeeds instead of reporting a conflict against itself.
pub fn set_body_checked(
    cfg: &Config,
    id: &str,
    body: &str,
    expected: Option<&str>,
) -> Result<Task> {
    set_body_sealed(cfg, id, body, expected).map(|(task, _)| task)
}

/// [`set_body_checked`] that also answers the [`body_sha256`] of the description the file holds
/// once the call returns — the baseline the caller's *next* checked write must pass.
///
/// The hash is taken under the same lock as the write, so it is the hash of exactly the bytes
/// this call left (or found, for an identical body). A caller that re-read the task afterwards
/// could not promise that: another writer may land in between, and the next autosave would then
/// adopt their description as its own baseline.
pub fn set_body_sealed(
    cfg: &Config,
    id: &str,
    body: &str,
    expected: Option<&str>,
) -> Result<(Task, String)> {
    let _guard = lock_entity(cfg, id)?;
    let path = resolve(cfg, id)?;
    let mut doc = readable_task_doc(cfg, id, &path)?;
    let on_disk = taskline::without_line(&doc.body, id);
    if on_disk == body.trim() {
        return Ok((validated(&doc.meta, id)?, body_sha256(&on_disk)));
    }
    if let Some(expected) = expected {
        let current = body_sha256(&on_disk);
        if !expected.trim().eq_ignore_ascii_case(&current) {
            let kept = keep_refused_draft(cfg, &doc, id, body, cfg.agent())?;
            return Err(ShardsError::Conflict {
                target: id.to_string(),
                current_sha256: current,
                // `updated` is written as a timestamp scalar, so it must be read through the
                // scalar-text conversion: `meta_str` answers only for a plain string and would
                // silently drop the one attribution every Shards write leaves.
                updated: doc.meta.get("updated").and_then(Value::as_scalar_text),
                holder: holder_of(&doc),
                kept,
            });
        }
    }
    doc.body = body.to_string();
    let related = crate::domain::resolve_wikilinks(cfg, &doc.body);
    doc.meta.insert("related".into(), Value::strings(related));
    doc.meta.insert("updated".into(), ts_value(&now_utc()));
    let task = validated(&doc.meta, id)?;
    persist(cfg, &path, &doc, cfg.agent())?;
    // The hash is derived from the body this call wrote, never from a re-read: an editor saving
    // between the write and a readback would hand its own text back as this call's baseline, and
    // the next autosave would then overwrite that edit with no conflict. `canonical_body` is
    // exactly what `persist` renders, and the reader trims it back to the description `get`
    // reports, so the same token guards the next checked write.
    let sealed = taskline::canonical_body(&doc.meta, &doc.body);
    Ok((
        task,
        body_sha256(&taskline::without_line(sealed.trim(), id)),
    ))
}

pub fn rows(cfg: &Config) -> Vec<Row> {
    task_files(cfg)
        .into_iter()
        .filter_map(|path| {
            read_task_doc(cfg, &path).map(|doc| Row {
                path,
                meta: doc.meta,
            })
        })
        .collect()
}

pub fn find_duplicate_title(cfg: &Config, title: &str) -> Option<String> {
    let want = slugify(title);
    rows(cfg).into_iter().find_map(|row| {
        let id = meta_str(&row.meta, "id")?;
        if !id.starts_with("t-") {
            return None;
        }
        let other = meta_str(&row.meta, "title")?;
        (slugify(other) == want).then(|| id.to_string())
    })
}

/// The ids of a view list, in order — a convenience for the CLI and for tests.
pub fn view_ids(views: &[View<Task>]) -> Vec<String> {
    views.iter().map(|v| v.item.id.clone()).collect()
}

// ---------------------------------------------------------------------------------------
// graph helpers shared with `deps`
// ---------------------------------------------------------------------------------------

/// `(blocks, blocked_by)` for one id in a scan; two empty lists when it is absent.
pub(crate) fn node_lists(rows: &[Row], id: &str) -> (Vec<String>, Vec<String>) {
    for row in rows {
        if meta_str(&row.meta, "id") == Some(id) {
            return (
                meta_strings(&row.meta, "blocks"),
                meta_strings(&row.meta, "blocked_by"),
            );
        }
    }
    (Vec::new(), Vec::new())
}

/// A copy of `rows` where `id` carries the given lists, adding a synthetic row when absent.
fn with_lists(rows: &[Row], id: &str, blocks: &[String], blocked_by: &[String]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(rows.len() + 1);
    let mut seen = false;
    for row in rows {
        if meta_str(&row.meta, "id") == Some(id) {
            seen = true;
            let mut meta = row.meta.clone();
            meta.insert("blocks".into(), Value::strings(blocks.to_vec()));
            meta.insert("blocked_by".into(), Value::strings(blocked_by.to_vec()));
            out.push(Row {
                path: row.path.clone(),
                meta,
            });
        } else {
            out.push(row.clone());
        }
    }
    if !seen {
        let mut meta = Meta::new();
        meta.insert("id".into(), Value::str(id));
        meta.insert("type".into(), Value::str("task"));
        meta.insert("status".into(), Value::str("open"));
        meta.insert("blocks".into(), Value::strings(blocks.to_vec()));
        meta.insert("blocked_by".into(), Value::strings(blocked_by.to_vec()));
        out.push(Row {
            path: PathBuf::from(format!("{id}.md")),
            meta,
        });
    }
    out
}

/// The `(blocked, blocker)` pairs a `--blocks` / `--blocked-by` pair proposes.
fn proposed_edges(id: &str, blocks: &[String], blocked_by: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for b in blocked_by {
        out.push((id.to_string(), b.clone()));
    }
    for b in blocks {
        out.push((b.clone(), id.to_string()));
    }
    out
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
    use crate::domain::SortKey;
    use crate::fm::{read_doc, read_meta_only};
    use chrono::Datelike;

    fn vault() -> (tempfile::TempDir, Config) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        (dir, cfg)
    }

    fn new_task(cfg: &Config, title: &str, o: NewTask) -> Task {
        create(cfg, title, o).unwrap()
    }

    fn open_dir(cfg: &Config) -> PathBuf {
        let dir = folder(cfg, "open").unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn alice() -> crate::mcp::remote::Principal {
        use crate::mcp::remote::{Principal, RemoteMember};
        let member = |id: &str| RemoteMember {
            id: id.into(),
            kind: "human".into(),
            sponsor: None,
        };
        Principal::new(
            "alice",
            &["tasks:write".to_string()],
            &[member("alice"), member("bob")],
        )
        .unwrap()
    }

    #[test]
    fn the_allocator_reserves_an_id_a_private_task_already_holds() {
        let (_dir, mut cfg) = vault();
        let text = "---\nid: t-BOB1\ntype: task\ntitle: secret\nowner: bob\nscope: private\n---\n";
        // This root sits under the memories root, so the private rule reaches it.
        cfg.spaces = crate::spaces::Spaces::resolve(
            cfg.vault(),
            &[(
                crate::spaces::Space::Tasks,
                crate::spaces::SpaceSetting::Path("memories/tasks".to_string()),
            )],
        )
        .unwrap();
        std::fs::write(open_dir(&cfg).join("t-BOB1.md"), text).unwrap();
        cfg.spaces.set_principal(Some(alice()));

        assert!(task_files(&cfg).is_empty(), "alice cannot see it");
        assert!(id_taken(&cfg, "t-BOB1"));
        assert!(!id_taken(&cfg, "t-FREE"));
    }

    #[test]
    fn an_archive_slot_is_never_a_taken_name() {
        let dir = tempfile::tempdir().unwrap();
        let base = "t-abc.2026-11-23T07-00-00.000000Z";
        let name = |n: u32| {
            if n == 0 {
                format!("{base}.md")
            } else {
                format!("{base}-{n}.md")
            }
        };
        // Each picked slot is the next free name, and writing it forces the next one sideways
        // instead of over the kept version.
        for n in 0..4 {
            let picked = free_archive_path(dir.path(), base);
            assert_eq!(
                picked,
                dir.path().join(name(n)),
                "slot {n} is the next free name"
            );
            std::fs::write(&picked, "kept earlier").unwrap();
        }
    }

    fn raw(cfg: &Config, id: &str, extra: &str) {
        let dir = open_dir(cfg);
        std::fs::write(
            dir.join(format!("{id}.md")),
            format!(
                "---\nid: {id}\ntype: task\ntitle: {id}\ncreated: 2026-01-01T00:00:00Z\n\
                 updated: 2026-01-01T00:00:00Z\nstatus: open\n{extra}---\n\nx\n"
            ),
        )
        .unwrap();
    }

    #[test]
    fn create_writes_the_canonical_key_set_into_open() {
        let (_d, cfg) = vault();
        let task = new_task(&cfg, "Ship it", NewTask::default());
        assert!(task.id.starts_with("t-"));
        assert_eq!(task.status, "open");
        let path = resolve(&cfg, &task.id).unwrap();
        assert!(path.to_string_lossy().contains("/tasks/open/"));
        let keys: Vec<&str> = task.meta.keys().map(String::as_str).collect();
        // The fourteen v1 keys, then the two R19 actor stamps the configured agent gives it:
        // v2 keys are written only when set.
        let v1 = crate::model::task::TASK_V1_FIELD_COUNT;
        assert_eq!(keys[..v1], crate::model::task::TASK_FIELDS.fields()[..v1]);
        assert_eq!(keys[v1..], ["created_by", "updated_by"]);
        assert_eq!(task.created_by.as_deref(), Some("test-agent"));
        assert_eq!(task.updated_by.as_deref(), Some("test-agent"));
        // priority / claimed_by / project are written as null, never omitted.
        assert!(task.meta["priority"].is_null());
        assert!(task.meta["claimed_by"].is_null());
        assert!(task.meta["project"].is_null());
        assert_eq!(task.owner.as_deref(), Some("test-agent"));
    }

    #[test]
    fn priority_is_validated_before_any_write() {
        let (_d, cfg) = vault();
        let o = NewTask {
            priority: Some("critical".into()),
            ..NewTask::default()
        };
        let err = create(&cfg, "T", o).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(
            err.to_string(),
            "invalid priority: 'critical' (use urgent, high, normal, low)"
        );
        assert!(rows(&cfg).is_empty(), "nothing was created");
    }

    #[test]
    fn an_unknown_owner_is_rejected_before_any_write() {
        let (_d, mut cfg) = vault();
        cfg.tasks.collections = vec!["alice".into()];
        let o = NewTask {
            owner: Some("ghost".into()),
            ..NewTask::default()
        };
        let err = create(&cfg, "T", o).unwrap_err();
        assert_eq!(err.to_string(), "unknown owner: 'ghost'");
        assert!(rows(&cfg).is_empty());
    }

    #[test]
    fn resolution_is_id_only_and_never_a_slug() {
        let (_d, cfg) = vault();
        let task = new_task(&cfg, "Ship it", NewTask::default());
        assert!(resolve(&cfg, &task.id).is_ok());
        assert_eq!(resolve(&cfg, "ship-it").unwrap_err().code(), 3);
        assert_eq!(get(&cfg, "ship-it").unwrap_err().code(), 3);
    }

    #[test]
    fn claim_is_a_four_branch_test_and_set() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let (task, _) = claim(&cfg, &t.id, "alice", false).unwrap();
        assert_eq!(task.status, "claimed");
        assert_eq!(task.claimed_by.as_deref(), Some("alice"));

        // Same-owner reclaim: `updated` untouched, no rewrite.
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let (again, _) = claim(&cfg, &t.id, "alice", false).unwrap();
        assert_eq!(again.updated, task.updated);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        let err = claim(&cfg, &t.id, "bob", false).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(
            err.to_string(),
            format!("task {} already claimed by alice", t.id)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn a_claim_inside_the_window_resists_takeover() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();

        let err = claim_with(&cfg, &t.id, "bob", false, true).unwrap_err();
        assert!(matches!(
            err,
            ShardsError::ClaimConflict { ref existing_owner, .. } if existing_owner == "alice"
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        let err = release_with(&cfg, &t.id, "bob", false, true, None).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert_eq!(
            validated(&read_doc(&path).unwrap().meta, &t.id)
                .unwrap()
                .claimed_by
                .as_deref(),
            Some("alice")
        );
    }

    /// A claim's only age signal is `updated`, so aging one means rewriting that stamp — what
    /// the dogfood repro did by hand.
    fn age(cfg: &Config, id: &str, stamp: &str) {
        let path = resolve(cfg, id).unwrap();
        let mut doc = read_doc(&path).unwrap();
        doc.meta.insert("updated".into(), Value::str(stamp));
        persist(cfg, &path, &doc, None).unwrap();
    }

    #[test]
    fn an_abandoned_claim_is_taken_over_once_and_once_only() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        age(&cfg, &t.id, "2020-01-01T00:00:00Z");

        let (task, _) = claim_with(&cfg, &t.id, "bob", false, true).unwrap();
        assert_eq!(task.status, "claimed");
        assert_eq!(task.claimed_by.as_deref(), Some("bob"));
        let path = resolve(&cfg, &t.id).unwrap();
        let body = body_at(&path);
        assert!(body.contains("## Claim history"), "{body}");
        assert!(
            body.contains("took over alice's claim (last updated 2020-01-01T00:00:00Z"),
            "{body}"
        );

        // The new owner's second takeover is the same-owner no-op: no rewrite, no second block.
        let before = std::fs::read_to_string(&path).unwrap();
        let (again, _) = claim_with(&cfg, &t.id, "bob", false, true).unwrap();
        assert_eq!(again.updated, task.updated);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert_eq!(body.matches("## Claim history").count(), 1);
    }

    #[test]
    fn release_takeover_clears_an_abandoned_claim_and_is_idempotent() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        age(&cfg, &t.id, "2020-01-01T00:00:00Z");

        let task = release_with(&cfg, &t.id, "bob", false, true, None).unwrap();
        assert_eq!(task.status, "open");
        assert_eq!(task.claimed_by, None);
        let path = resolve(&cfg, &t.id).unwrap();
        let body = body_at(&path);
        assert!(
            body.contains("released alice's claim (last updated 2020-01-01T00:00:00Z"),
            "{body}"
        );

        // Nothing holds it now, so a second takeover-release is the unclaimed no-op.
        let before = std::fs::read_to_string(&path).unwrap();
        release_with(&cfg, &t.id, "bob", false, true, None).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    fn sess(id: &str) -> ClaimSession {
        ClaimSession::parse("claude-code", id, Some("reviewer")).unwrap()
    }

    #[test]
    fn adopting_a_session_less_claim_writes_the_keys_once() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(!before.contains("claim_session"));

        let (task, _) =
            claim_session_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-1"))).unwrap();
        assert_eq!(task.claimed_by.as_deref(), Some("alice"));
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.contains("claim_harness: claude-code"), "{after}");
        assert!(after.contains("claim_session: s-1"), "{after}");
        assert!(after.contains("claim_label: reviewer"), "{after}");

        // The identical retry is a byte-for-byte no-op.
        claim_session_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-1"))).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), after);

        // A different session of the same actor now conflicts.
        let err =
            claim_session_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-2"))).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), after);

        // A session-less caller against the held session stays a write-less no-op.
        claim(&cfg, &t.id, "alice", false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), after);
    }

    #[test]
    fn a_stale_same_actor_session_is_taken_over_only_with_takeover() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim_session_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-1"))).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();

        // Fresh + takeover still conflicts.
        let before = std::fs::read_to_string(&path).unwrap();
        let err =
            claim_session_with(&cfg, &t.id, "alice", false, true, Some(&sess("s-2"))).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        // Stale without takeover conflicts.
        age(&cfg, &t.id, "2020-01-01T00:00:00Z");
        let before = std::fs::read_to_string(&path).unwrap();
        let err =
            claim_session_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-2"))).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        // Stale + takeover replaces the session keys and records the previous session.
        let (task, _) =
            claim_session_with(&cfg, &t.id, "alice", false, true, Some(&sess("s-2"))).unwrap();
        assert_eq!(task.claim_session.as_deref(), Some("s-2"));
        let body = body_at(&path);
        assert!(body.contains("## Claim history"), "{body}");
        assert!(
            body.contains("took over alice (claude-code session s-1)'s claim"),
            "{body}"
        );
    }

    #[test]
    fn a_stale_same_actor_session_is_released_only_with_takeover() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim_session_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-1"))).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();

        let before = std::fs::read_to_string(&path).unwrap();
        let err = release_with(&cfg, &t.id, "alice", false, true, Some(&sess("s-2"))).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        age(&cfg, &t.id, "2020-01-01T00:00:00Z");
        let before = std::fs::read_to_string(&path).unwrap();
        let err = release_with(&cfg, &t.id, "alice", false, false, Some(&sess("s-2"))).unwrap_err();
        assert_eq!(err.code(), 4);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        let task = release_with(&cfg, &t.id, "alice", false, true, Some(&sess("s-2"))).unwrap();
        assert_eq!(task.claimed_by, None);
        assert_eq!(task.status, "open");
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(!after.contains("claim_session"), "{after}");
        let body = body_at(&path);
        assert!(
            body.contains("released alice (claude-code session s-1)'s claim"),
            "{body}"
        );
    }

    #[test]
    fn an_unreadable_claim_age_is_never_stale() {
        // Absent and future stamps are not provably stale; the window's edge is strict.
        assert!(!claim_is_stale(None));
        assert!(!claim_is_stale(Some(now_utc())));
        assert!(claim_is_stale(Some(now_utc() - chrono::Duration::days(3))));

        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();
        let mut doc = read_doc(&path).unwrap();
        doc.meta.insert("updated".into(), Value::str("not-a-date"));
        persist(&cfg, &path, &doc, None).unwrap();
        let err = claim_with(&cfg, &t.id, "bob", false, true).unwrap_err();
        assert_eq!(err.code(), 4);
    }

    #[test]
    fn claiming_a_terminal_task_is_a_no_op_not_a_conflict() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        terminate(&cfg, &t.id, Terminal::Finish, None, Some("alice")).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let (task, _) = claim(&cfg, &t.id, "bob", false).unwrap();
        assert_eq!(task.status, "done");
        // finish never clears claimed_by.
        assert_eq!(task.claimed_by.as_deref(), Some("alice"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn release_is_idempotent_and_force_breaks_a_foreign_claim() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let task = release(&cfg, &t.id, "alice", false).unwrap();
        assert_eq!(task.status, "open");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        claim(&cfg, &t.id, "alice", false).unwrap();
        let err = release(&cfg, &t.id, "bob", false).unwrap_err();
        assert_eq!(err.code(), 4);
        let task = release(&cfg, &t.id, "bob", true).unwrap();
        assert_eq!(task.status, "open");
        assert_eq!(task.claimed_by, None);
    }

    #[test]
    fn releasing_a_terminal_task_is_a_no_op() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        terminate(&cfg, &t.id, Terminal::Cancel, None, None).unwrap();
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let task = release(&cfg, &t.id, "bob", false).unwrap();
        assert_eq!(task.status, "cancelled");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    /// The user's body as a surface sees it: the file's body without the managed task line.
    fn body_at(path: &Path) -> String {
        let body = crate::fm::read_body(path);
        match taskline::parse(body.lines().next().unwrap_or_default()) {
            Some(line) => taskline::without_line(&body, &line.id),
            None => body,
        }
    }

    #[test]
    fn an_editor_save_between_the_read_and_the_write_is_kept_as_a_conflict_copy() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let path = resolve(&cfg, &t.id).unwrap();
        // Shards reads the file, and keeps the line it saw.
        let mut doc = read_task_doc(&cfg, &path).unwrap();
        // While it holds that snapshot, an editor renames the task in the line.
        let edited = std::fs::read_to_string(&path)
            .unwrap()
            .replace("- [ ] T", "- [ ] Renamed by the editor");
        std::fs::write(&path, &edited).unwrap();
        // Shards writes its own edit over it.
        doc.meta
            .insert("title".into(), Value::str("Renamed by shards"));
        persist(&cfg, &path, &doc, None).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("- [ ] Renamed by shards"), "{text}");
        let conflicts = path.parent().unwrap().parent().unwrap().join(".conflicts");
        let kept: Vec<String> = std::fs::read_dir(&conflicts)
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        // Both versions survive: ours in the task file, the editor's in the copy.
        assert!(
            kept[0].contains("- [ ] Renamed by the editor"),
            "{}",
            kept[0]
        );
        assert!(!text.contains("Renamed by the editor"), "{text}");
    }

    #[test]
    fn a_body_edit_between_the_read_and_the_write_keeps_both_versions() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let path = resolve(&cfg, &t.id).unwrap();
        // Shards reads the task, then the user adds a paragraph in a plain editor.
        let mut doc = read_task_doc(&cfg, &path).unwrap();
        let edited = format!("{}\n\nA paragraph the editor added.\n", {
            std::fs::read_to_string(&path).unwrap().trim_end()
        });
        std::fs::write(&path, &edited).unwrap();
        // Shards writes an unrelated field over it.
        doc.meta.insert("priority".into(), Value::str("high"));
        persist(&cfg, &path, &doc, None).unwrap();

        let conflicts = path.parent().unwrap().parent().unwrap().join(".conflicts");
        let kept: Vec<String> = std::fs::read_dir(&conflicts)
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(
            kept[0].contains("A paragraph the editor added."),
            "{}",
            kept[0]
        );
    }

    #[test]
    fn a_write_with_no_external_change_leaves_no_conflict_copy() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let path = resolve(&cfg, &t.id).unwrap();
        let mut doc = read_task_doc(&cfg, &path).unwrap();
        doc.meta.insert("priority".into(), Value::str("high"));
        persist(&cfg, &path, &doc, None).unwrap();
        let conflicts = path.parent().unwrap().parent().unwrap().join(".conflicts");
        assert!(!conflicts.exists());
    }

    #[test]
    fn terminate_appends_a_stamped_section_and_moves_the_file() {
        let (_d, cfg) = vault();
        let o = NewTask {
            body: "Original body.".into(),
            ..NewTask::default()
        };
        let t = new_task(&cfg, "T", o);
        let (task, unblocked) = terminate(
            &cfg,
            &t.id,
            Terminal::Finish,
            Some("Shipped."),
            Some("alice"),
        )
        .unwrap();
        assert_eq!(task.status, "done");
        assert!(unblocked.is_empty());
        let path = resolve(&cfg, &t.id).unwrap();
        assert!(path.to_string_lossy().contains("/tasks/done/"));
        let body = body_at(&path);
        assert!(
            body.starts_with("Original body.\n\n## Outcome\n\n"),
            "{body}"
        );
        assert!(body.ends_with(" — alice\nShipped."), "{body}");

        // A second finish is a pure no-op.
        let before = std::fs::read_to_string(&path).unwrap();
        terminate(&cfg, &t.id, Terminal::Finish, Some("again"), Some("alice")).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        // A cross-transition is refused as a no-op too.
        let (task, _) = terminate(&cfg, &t.id, Terminal::Cancel, None, None).unwrap();
        assert_eq!(task.status, "done");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn terminate_with_no_text_is_heading_plus_stamp_only() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        terminate(&cfg, &t.id, Terminal::Cancel, None, Some("alice")).unwrap();
        let body = body_at(&resolve(&cfg, &t.id).unwrap());
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines[0], "## Cancelled");
        assert_eq!(lines[1], "");
        assert!(lines[2].ends_with(" — alice"));
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_crash_stranded_terminal_file_is_reconciled_into_done() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        // Simulate a crash between the write and the rename.
        let path = resolve(&cfg, &t.id).unwrap();
        let mut doc = read_doc(&path).unwrap();
        doc.meta.insert("status".into(), Value::str("done"));
        persist(&cfg, &path, &doc, None).unwrap();
        assert!(path.to_string_lossy().contains("/tasks/open/"));

        terminate(&cfg, &t.id, Terminal::Finish, None, None).unwrap();
        let healed = resolve(&cfg, &t.id).unwrap();
        assert!(healed.to_string_lossy().contains("/tasks/done/"));
        assert!(!path.exists());
    }

    #[test]
    fn append_never_transitions_a_lifecycle() {
        let (_d, cfg) = vault();
        let o = NewTask {
            body: "start".into(),
            ..NewTask::default()
        };
        let t = new_task(&cfg, "T", o);
        terminate(&cfg, &t.id, Terminal::Finish, None, None).unwrap();
        let task = append(&cfg, &t.id, "more", AppendOpts::default()).unwrap();
        assert_eq!(task.status, "done");
        let path = resolve(&cfg, &t.id).unwrap();
        assert!(path.to_string_lossy().contains("/tasks/done/"));
        let body = body_at(&path);
        assert_eq!(body.matches("## Outcome").count(), 1);
        assert!(body.ends_with("more"));
    }

    #[test]
    fn append_under_a_section_and_with_a_stamp() {
        let (_d, cfg) = vault();
        let o = NewTask {
            body: "Intro.\n\n## A\n\nitem1\n\n## B\n\nitem2".into(),
            ..NewTask::default()
        };
        let t = new_task(&cfg, "T", o);
        append(
            &cfg,
            &t.id,
            "NEW",
            AppendOpts {
                section: Some("A".into()),
                ..AppendOpts::default()
            },
        )
        .unwrap();
        let body = body_at(&resolve(&cfg, &t.id).unwrap());
        assert_eq!(body, "Intro.\n\n## A\n\nitem1\n\nNEW\n\n## B\n\nitem2");

        append(
            &cfg,
            &t.id,
            "stamped",
            AppendOpts {
                section: None,
                timestamp: true,
                actor: Some("carol".into()),
            },
        )
        .unwrap();
        let body = body_at(&resolve(&cfg, &t.id).unwrap());
        assert!(body.contains(" — carol\nstamped"), "{body}");
    }

    #[test]
    fn update_touches_only_the_supplied_fields() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        let o = UpdateTask {
            owner: Some("bob".into()),
            title: Some("Renamed".into()),
            ..UpdateTask::default()
        };
        let task = update(&cfg, &t.id, o).unwrap();
        assert_eq!(task.title, "Renamed");
        assert_eq!(task.owner.as_deref(), Some("bob"));
        // Reassignment never touches the claim.
        assert_eq!(task.claimed_by.as_deref(), Some("alice"));
        assert_eq!(task.status, "claimed");
    }

    #[test]
    fn update_round_trips_unknown_keys_and_absent_optionals() {
        let (_d, cfg) = vault();
        let dir = open_dir(&cfg);
        std::fs::write(
            dir.join("t-LEG.md"),
            "---\nid: t-LEG\ntype: task\ntitle: Legacy\ncreated: 2026-01-01T00:00:00Z\n\
             updated: 2026-01-01T00:00:00Z\nstatus: open\ncustom: keep\n---\n\nbody\n",
        )
        .unwrap();
        let o = UpdateTask {
            priority: Some("low".into()),
            ..UpdateTask::default()
        };
        update(&cfg, "t-LEG", o).unwrap();
        let meta = read_meta_only(&dir.join("t-LEG.md")).unwrap();
        assert_eq!(meta_str(&meta, "custom"), Some("keep"));
        assert_eq!(meta_str(&meta, "priority"), Some("low"));
        // An update without --project injects none.
        assert!(!meta.contains_key("project"));
    }

    #[test]
    fn update_tags_go_through_the_shared_spec_grammar() {
        let (_d, cfg) = vault();
        let t = new_task(
            &cfg,
            "T",
            NewTask {
                tags: vec!["a".into(), "b".into()],
                ..NewTask::default()
            },
        );
        let task = update(
            &cfg,
            &t.id,
            UpdateTask {
                tags: Some("+c,-a".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(task.tags, ["b", "c"]);
        let err = update(
            &cfg,
            &t.id,
            UpdateTask {
                tags: Some("+c,d".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn delete_removes_a_task_in_any_state_including_a_corrupt_one() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        assert_eq!(delete(&cfg, &t.id).unwrap().0, t.id);
        assert_eq!(delete(&cfg, &t.id).unwrap_err().code(), 3);

        let dir = open_dir(&cfg);
        std::fs::write(dir.join("t-BAD.md"), "---\n: : :\n---\nbroken\n").unwrap();
        assert_eq!(get(&cfg, "t-BAD").unwrap_err().code(), 3);
        assert_eq!(delete(&cfg, "t-BAD").unwrap().0, "t-BAD");
    }

    #[test]
    fn status_csv_parsing_trims_dedupes_and_names_every_offender() {
        assert_eq!(parse_status_csv(" , ").unwrap(), None);
        assert_eq!(
            parse_status_csv(" open , done , open ").unwrap(),
            Some(vec!["open".into(), "done".into()])
        );
        let err = parse_status_csv("open,wat,nope").unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(
            err.to_string(),
            "unknown status: wat, nope (use open, claimed, done, cancelled)"
        );
    }

    #[test]
    fn list_availability_slices() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(&cfg, "B", NewTask::default());
        claim(&cfg, &b.id, "alice", false).unwrap();
        let c = new_task(
            &cfg,
            "C",
            NewTask {
                blocked_by: vec![a.id.clone()],
                ..NewTask::default()
            },
        );
        let f = Filter::unbounded();
        assert_eq!(list(&cfg, &f, Availability::Any).unwrap().len(), 3);
        let available = view_ids(&list(&cfg, &f, Availability::Available).unwrap());
        assert!(available.contains(&a.id) && available.contains(&c.id));
        assert!(!available.contains(&b.id));
        assert_eq!(
            view_ids(&list(&cfg, &f, Availability::Ready).unwrap()),
            [a.id.clone()][..]
        );
        assert_eq!(
            view_ids(&list(&cfg, &f, Availability::Blocked).unwrap()),
            [c.id.clone()][..]
        );

        // Finishing the blocker flips C to ready.
        terminate(&cfg, &a.id, Terminal::Finish, None, None).unwrap();
        assert_eq!(
            view_ids(&list(&cfg, &f, Availability::Ready).unwrap()),
            [c.id]
        );
        assert!(list(&cfg, &f, Availability::Blocked).unwrap().is_empty());
    }

    #[test]
    fn available_excludes_a_hand_edited_open_task_carrying_a_claim() {
        let (_d, cfg) = vault();
        raw(&cfg, "t-STALE", "claimed_by: ghost\n");
        let f = Filter::unbounded();
        assert_eq!(list(&cfg, &f, Availability::Any).unwrap().len(), 1);
        assert!(list(&cfg, &f, Availability::Available).unwrap().is_empty());
    }

    #[test]
    fn resting_recurring_tasks_leave_ready_but_stay_in_every_other_list() {
        let (_d, cfg) = vault();
        let today = today_local(Zone::System);
        let tomorrow = recur::date_text(recur::shift_days(today, 1));
        let daily = |due: String| NewTask {
            due: Some(due),
            recur: Some("FREQ=DAILY".into()),
            ..NewTask::default()
        };

        // R14: recurring and due after today = resting, so it is not ready work.
        let resting = new_task(&cfg, "daily tomorrow", daily(tomorrow.clone())).id;
        // The same future due without `recur` is work now — the rule keys on `recur`, not on a
        // future date.
        let plain_future = new_task(
            &cfg,
            "plain tomorrow",
            NewTask {
                due: Some(tomorrow.clone()),
                ..NewTask::default()
            },
        )
        .id;
        // Edge: due today with no time is today, not after it, so a recurring task is ready.
        let due_today = new_task(&cfg, "daily today", daily(recur::date_text(today))).id;
        // Edge: a past due is overdue, not resting.
        let due_past = new_task(
            &cfg,
            "daily yesterday",
            daily(recur::date_text(recur::shift_days(today, -1))),
        )
        .id;
        // Edge: a deadline with no due can never rest — the rule reads `due` only.
        let deadline_only = new_task(
            &cfg,
            "deadline only",
            NewTask {
                deadline: Some(tomorrow.clone()),
                ..NewTask::default()
            },
        )
        .id;
        // Edge: a task with neither date has nothing to compare against today.
        let undated = new_task(&cfg, "undated", NewTask::default()).id;

        let f = Filter::unbounded();
        let ready = view_ids(&list(&cfg, &f, Availability::Ready).unwrap());
        assert!(
            !ready.contains(&resting),
            "a recurring task due tomorrow is resting: {ready:?}"
        );
        for id in [
            &plain_future,
            &due_today,
            &due_past,
            &deadline_only,
            &undated,
        ] {
            assert!(ready.contains(id), "{id} is not rest: {ready:?}");
        }
        // R14 removes it from ready work only; every other listing still shows it.
        assert!(view_ids(&list(&cfg, &f, Availability::Any).unwrap()).contains(&resting));
        assert!(view_ids(&list(&cfg, &f, Availability::Blocked).unwrap()).is_empty());
    }

    #[test]
    fn next_skips_a_resting_recurring_task_and_takes_the_same_task_without_recur() {
        let (_d, cfg) = vault();
        let tomorrow = recur::date_text(recur::shift_days(today_local(Zone::System), 1));
        new_task(
            &cfg,
            "daily tomorrow",
            NewTask {
                due: Some(tomorrow.clone()),
                recur: Some("FREQ=DAILY".into()),
                ..NewTask::default()
            },
        );
        // `task next` reads the same Ready slice, so it inherits the rule.
        assert!(
            deps::next(&cfg, &Filter::unbounded(), false, false, None, None)
                .unwrap()
                .is_none()
        );
        let plain = new_task(
            &cfg,
            "plain tomorrow",
            NewTask {
                due: Some(tomorrow),
                ..NewTask::default()
            },
        );
        assert_eq!(
            deps::next(&cfg, &Filter::unbounded(), false, false, None, None)
                .unwrap()
                .map(|v| v.item.id),
            Some(plain.id)
        );
    }

    #[test]
    fn a_legacy_priority_sorts_last_and_is_never_dropped() {
        let (_d, cfg) = vault();
        let dir = open_dir(&cfg);
        for (id, priority, created) in [
            ("t-AAA", "critical", "2026-01-01T00:00:00Z"),
            ("t-BBB", "high", "2026-01-02T00:00:00Z"),
            ("t-CCC", "low", "2026-01-03T00:00:00Z"),
        ] {
            std::fs::write(
                dir.join(format!("{id}.md")),
                format!(
                    "---\nid: {id}\ntype: task\ntitle: {id}\ncreated: {created}\n\
                     updated: {created}\nstatus: open\npriority: {priority}\n---\n\nx\n"
                ),
            )
            .unwrap();
        }
        let f = Filter {
            sort: SortKey::Priority,
            ..Filter::unbounded()
        };
        assert_eq!(
            view_ids(&list(&cfg, &f, Availability::Any).unwrap()),
            ["t-BBB", "t-CCC", "t-AAA"]
        );
    }

    #[test]
    fn urgent_outranks_high_under_the_priority_sort() {
        let (_d, cfg) = vault();
        let mk = |title: &str, p: &str| {
            new_task(
                &cfg,
                title,
                NewTask {
                    priority: Some(p.into()),
                    ..NewTask::default()
                },
            )
            .id
        };
        let low = mk("low", "low");
        let high = mk("high", "high");
        let urgent = mk("urgent", "urgent");
        let normal = mk("normal", "normal");
        let f = Filter {
            sort: SortKey::Priority,
            ..Filter::unbounded()
        };
        assert_eq!(
            view_ids(&list(&cfg, &f, Availability::Any).unwrap()),
            [urgent, high, normal, low]
        );
    }

    fn v2(o: NewTask) -> NewTask {
        o
    }

    #[test]
    fn create_writes_v2_keys_only_when_set_in_canonical_order() {
        let (_d, cfg) = vault();
        let parent = new_task(&cfg, "P", NewTask::default());
        let t = new_task(
            &cfg,
            "Child",
            v2(NewTask {
                order: Some(2.5),
                section: Some("Doing".into()),
                parent: Some(parent.id.clone()),
                recur_from: Some("completion".into()),
                recur: Some("freq=weekly;byday=we,mo".into()),
                deadline: Some("2026-12-31".into()),
                due: Some("2026-12-01T09:30".into()),
                ..NewTask::default()
            }),
        );
        let keys: Vec<&str> = t.meta.keys().map(String::as_str).collect();
        // The seven set v2 keys after the v1 block, then the stamps; `completed` is unset.
        assert_eq!(keys[..21], crate::model::task::TASK_FIELDS.fields()[..21]);
        assert_eq!(keys[21..], ["created_by", "updated_by"]);
        let text = std::fs::read_to_string(resolve(&cfg, &t.id).unwrap()).unwrap();
        assert!(text.contains("\ndue: 2026-12-01T09:30\n"), "{text}");
        assert!(text.contains("\ndeadline: 2026-12-31\n"), "{text}");
        assert!(
            text.contains("\nrecur: FREQ=WEEKLY;BYDAY=MO,WE\n"),
            "{text}"
        );
        assert!(text.contains("\norder: 2.5\n"), "{text}");
        // Read back through the loader, the typed view agrees.
        let back = get(&cfg, &t.id).unwrap().item;
        assert_eq!(back.due.unwrap().to_string(), "2026-12-01T09:30");
        assert_eq!(back.parent.as_deref(), Some(parent.id.as_str()));
        assert_eq!(back.order, Some(2.5));
        // An integral order stays an integer on disk.
        let u = update(
            &cfg,
            &t.id,
            UpdateTask {
                order: Some(Some(3.0)),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(u.meta["order"], Value::Int(3));
    }

    #[test]
    fn invalid_v2_values_are_refused_before_any_write() {
        let (_d, cfg) = vault();
        for (o, prefix) in [
            (
                NewTask {
                    due: Some("tomorrow".into()),
                    ..NewTask::default()
                },
                "invalid due: ",
            ),
            (
                NewTask {
                    deadline: Some("2026-12-31T10:00".into()),
                    ..NewTask::default()
                },
                "invalid deadline: ",
            ),
            (
                NewTask {
                    recur: Some("FREQ=HOURLY".into()),
                    ..NewTask::default()
                },
                "invalid recur: ",
            ),
            (
                NewTask {
                    recur_from: Some("whenever".into()),
                    ..NewTask::default()
                },
                "invalid recur_from: ",
            ),
            (
                NewTask {
                    parent: Some("t-NOPE".into()),
                    ..NewTask::default()
                },
                "invalid parent: ",
            ),
            (
                NewTask {
                    order: Some(f64::NAN),
                    ..NewTask::default()
                },
                "invalid order: ",
            ),
        ] {
            let err = create(&cfg, "T", o).unwrap_err();
            assert_eq!(err.code(), 2);
            assert!(err.to_string().starts_with(prefix), "{err}");
        }
        assert!(rows(&cfg).is_empty(), "nothing was created");
    }

    #[test]
    fn a_rule_without_due_starts_on_the_first_occurrence_on_or_after_today() {
        let (_d, cfg) = vault();
        let today = today_local(Zone::System);
        let t = new_task(
            &cfg,
            "Review",
            NewTask {
                recur: Some("FREQ=WEEKLY;BYDAY=MO".into()),
                ..NewTask::default()
            },
        );
        let due = t.due.expect("a rule without a due date fills one");
        assert!(due.date >= today, "due {due} is not before today {today}");
        assert_eq!(due.date.weekday(), chrono::Weekday::Mon);
        assert!(
            (due.date - today).num_days() < 7,
            "the first Monday is within a week of {today}"
        );
        let text = std::fs::read_to_string(resolve(&cfg, &t.id).unwrap()).unwrap();
        assert!(text.contains(&format!("\ndue: {due}\n")), "{text}");

        // The same default applies to an update that sets a rule on a task with no due date.
        let plain = new_task(&cfg, "Plain", NewTask::default());
        let updated = update(
            &cfg,
            &plain.id,
            UpdateTask {
                recur: Some("FREQ=MONTHLY".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(updated.due.map(|due| due.date), Some(today));
    }

    #[test]
    fn a_defaulted_rule_pins_the_day_its_first_occurrence_clamped() {
        let today = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap();
        let mut meta = Meta::new();
        meta.insert("recur".into(), Value::str("FREQ=YEARLY;BYMONTH=2,3"));
        recur_rules(&mut meta, false, true, today).unwrap();
        // February has no 31st, so the first occurrence is the 28th — and the rule keeps the
        // day the series was meant to fall on, or the next finish would anchor on the 28th.
        let due = meta
            .get("due")
            .and_then(Due::from_value)
            .expect("a due date");
        assert_eq!(due.to_string(), "2027-02-28");
        assert_eq!(
            meta_str(&meta, "recur"),
            Some("FREQ=YEARLY;BYMONTH=2,3;BYMONTHDAY=31")
        );

        // An unclamped default stores the rule exactly as written.
        let mut monthly = Meta::new();
        monthly.insert("recur".into(), Value::str("FREQ=MONTHLY"));
        recur_rules(&mut monthly, false, true, today).unwrap();
        let due = monthly
            .get("due")
            .and_then(Due::from_value)
            .expect("a due date");
        assert_eq!(due.to_string(), "2027-01-31");
        assert_eq!(meta_str(&monthly, "recur"), Some("FREQ=MONTHLY"));
    }

    #[test]
    fn recur_from_without_recur_is_refused_on_create_and_on_update() {
        let (_d, cfg) = vault();
        let err = create(
            &cfg,
            "T",
            NewTask {
                recur_from: Some("completion".into()),
                ..NewTask::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "recur_from requires recur");
        assert!(rows(&cfg).is_empty(), "a rejected create writes nothing");

        let t = new_task(&cfg, "T", NewTask::default());
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let err = update(
            &cfg,
            &t.id,
            UpdateTask {
                recur_from: Some("completion".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "recur_from requires recur");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            before,
            "a rejected update leaves the file byte-identical"
        );
    }

    #[test]
    fn clearing_due_on_a_recurring_task_is_refused_but_clearing_recur_is_not() {
        let (_d, cfg) = vault();
        let t = new_task(
            &cfg,
            "Standup",
            NewTask {
                due: Some("2026-12-01".into()),
                recur: Some("FREQ=DAILY".into()),
                recur_from: Some("completion".into()),
                ..NewTask::default()
            },
        );
        let path = resolve(&cfg, &t.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let err = update(
            &cfg,
            &t.id,
            UpdateTask {
                due: Some(String::new()),
                ..UpdateTask::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "recur requires due");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            before,
            "the refused clear leaves the file byte-identical"
        );

        // Clearing the rule instead is allowed, and takes `recur_from` with it.
        let cleared = update(
            &cfg,
            &t.id,
            UpdateTask {
                recur: Some(String::new()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert!(cleared.recur.is_none());
        assert!(
            cleared.recur_from.is_none(),
            "clearing recur also removes recur_from"
        );
        assert!(cleared.due.is_some(), "the planned date itself stays");
    }

    #[test]
    fn update_sets_and_clears_v2_fields_keeping_unknown_key_order() {
        let (_d, cfg) = vault();
        raw(&cfg, "t-LEG", "custom: keep\nzzz: last\n");
        update(
            &cfg,
            "t-LEG",
            UpdateTask {
                due: Some("2026-11-02".into()),
                section: Some("Later".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        let task = update(
            &cfg,
            "t-LEG",
            UpdateTask {
                due: Some(String::new()),
                priority: Some(String::new()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert!(!task.meta.contains_key("due"));
        assert_eq!(task.section.as_deref(), Some("Later"));
        assert!(task.meta["priority"].is_null());
        // On disk: owned keys in declaration order, unknown keys after in their own order.
        let meta = read_meta_only(&resolve(&cfg, "t-LEG").unwrap()).unwrap();
        let keys: Vec<&str> = meta.keys().map(String::as_str).collect();
        let tail: Vec<&str> = keys.iter().rev().take(5).rev().copied().collect();
        assert_eq!(
            tail,
            ["section", "updated_by", "line_digest", "custom", "zzz"],
            "{keys:?}"
        );
    }

    /// The two actor stamps of one task, read from the file the way a client reads them.
    fn stamps(cfg: &Config, id: &str) -> (Option<String>, Option<String>) {
        let meta = read_meta_only(&resolve(cfg, id).unwrap()).unwrap();
        (
            meta_str(&meta, "created_by").map(str::to_string),
            meta_str(&meta, "updated_by").map(str::to_string),
        )
    }

    #[test]
    fn create_stamps_both_actors_and_a_later_update_changes_only_updated_by() {
        let (_d, mut cfg) = vault();
        cfg.core.agent = Some("flights-agent".into());
        let t = create(
            &cfg,
            "Approve budget",
            NewTask {
                owner: Some("alice".into()),
                ..NewTask::default()
            },
        )
        .unwrap();
        // `--owner` names the assignee and is never a stamp: the acting identity writes both.
        assert_eq!(t.owner.as_deref(), Some("alice"));
        assert_eq!(
            stamps(&cfg, &t.id),
            (Some("flights-agent".into()), Some("flights-agent".into()))
        );
        // A later write by another actor moves `updated_by` only; `created_by` never changes.
        cfg.core.agent = Some("alice".into());
        update(
            &cfg,
            &t.id,
            UpdateTask {
                section: Some("Doing".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(
            stamps(&cfg, &t.id),
            (Some("flights-agent".into()), Some("alice".into()))
        );
    }

    #[test]
    fn a_write_with_no_actor_writes_no_stamp_and_removes_a_stale_one() {
        let (_d, mut cfg) = vault();
        cfg.core.agent = None;
        let t = create(&cfg, "Unstamped", NewTask::default()).unwrap();
        // Format A is unchanged for a v1 file: no actor, no stamp.
        assert_eq!(stamps(&cfg, &t.id), (None, None));
        let text = std::fs::read_to_string(resolve(&cfg, &t.id).unwrap()).unwrap();
        assert!(
            !text.contains("created_by") && !text.contains("updated_by"),
            "{text}"
        );
        // A real write by an actor stamps; a later write with no actor removes the stale stamp
        // rather than leave one naming a writer who did not make this change.
        cfg.core.agent = Some("maya".into());
        update(
            &cfg,
            &t.id,
            UpdateTask {
                section: Some("A".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(stamps(&cfg, &t.id), (None, Some("maya".into())));
        cfg.core.agent = None;
        update(
            &cfg,
            &t.id,
            UpdateTask {
                section: Some("B".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(stamps(&cfg, &t.id), (None, None));
    }

    #[test]
    fn an_update_that_changes_nothing_leaves_the_file_byte_identical() {
        let (_d, mut cfg) = vault();
        let t = create(
            &cfg,
            "Steady",
            NewTask {
                section: Some("A".into()),
                ..NewTask::default()
            },
        )
        .unwrap();
        let path = resolve(&cfg, &t.id).unwrap();
        // Setting the section it already has changes nothing: no write, no restamp, no `updated`
        // bump. A repeated identical update is byte-identical, `updated_by` included — another
        // actor does not make a no-op a write.
        let before = std::fs::read(&path).unwrap();
        cfg.core.agent = Some("maya".into());
        update(
            &cfg,
            &t.id,
            UpdateTask {
                section: Some("A".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        update(
            &cfg,
            &t.id,
            UpdateTask {
                section: Some("A".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            stamps(&cfg, &t.id),
            (Some("test-agent".into()), Some("test-agent".into()))
        );
    }

    #[test]
    fn claim_release_append_finish_and_the_blocks_mirror_each_stamp_updated_by() {
        let (_d, mut cfg) = vault();
        // The `blocks` mirror is a write to the *other* task, made by this actor.
        cfg.core.agent = Some("maya".into());
        let b = create(&cfg, "B", NewTask::default()).unwrap();
        create(
            &cfg,
            "C",
            NewTask {
                blocks: vec![b.id.clone()],
                ..NewTask::default()
            },
        )
        .unwrap();
        assert_eq!(stamps(&cfg, &b.id).1.as_deref(), Some("maya"));

        cfg.core.agent = Some("bob".into());
        let a = create(
            &cfg,
            "A",
            NewTask {
                due: Some("2026-11-02".into()),
                ..NewTask::default()
            },
        )
        .unwrap();
        // A claim stamps the writer, not the claimer argument: the two are different people.
        cfg.core.agent = Some("maya".into());
        claim(&cfg, &a.id, "bob", false).unwrap();
        assert_eq!(
            stamps(&cfg, &a.id),
            (Some("bob".into()), Some("maya".into()))
        );
        cfg.core.agent = Some("alice".into());
        release(&cfg, &a.id, "bob", false).unwrap();
        assert_eq!(stamps(&cfg, &a.id).1.as_deref(), Some("alice"));
        cfg.core.agent = Some("carol".into());
        append(&cfg, &a.id, "checkpoint", AppendOpts::default()).unwrap();
        assert_eq!(stamps(&cfg, &a.id).1.as_deref(), Some("carol"));
        cfg.core.agent = Some("dave".into());
        terminate(&cfg, &a.id, Terminal::Finish, None, None).unwrap();
        assert_eq!(stamps(&cfg, &a.id).1.as_deref(), Some("dave"));
        assert_eq!(stamps(&cfg, &a.id).0.as_deref(), Some("bob"));
    }

    #[test]
    fn parent_refuses_self_and_cycles() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(
            &cfg,
            "B",
            NewTask {
                parent: Some(a.id.clone()),
                ..NewTask::default()
            },
        );
        let set_parent = |id: &str, parent: &str| {
            update(
                &cfg,
                id,
                UpdateTask {
                    parent: Some(parent.into()),
                    ..UpdateTask::default()
                },
            )
        };
        let err = set_parent(&a.id, &a.id).unwrap_err();
        assert!(err.to_string().contains("its own parent"), "{err}");
        let err = set_parent(&a.id, &b.id).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(
            err.to_string(),
            format!("parent cycle: {} -> {} -> {}", a.id, b.id, a.id)
        );
        // Clearing is always allowed.
        let cleared = set_parent(&b.id, "").unwrap();
        assert!(cleared.parent.is_none() && !cleared.meta.contains_key("parent"));
    }

    #[test]
    fn finishing_sets_completed_and_reopen_clears_it_and_moves_back() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        claim(&cfg, &t.id, "alice", false).unwrap();
        let done = terminate_report(&cfg, &t.id, Terminal::Finish, None, None).unwrap();
        assert!(done.task.completed.is_some());
        assert!(done.next_due.is_none());
        let task = update(
            &cfg,
            &t.id,
            UpdateTask {
                status: Some("open".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert_eq!(task.status, "open");
        assert!(task.completed.is_none() && !task.meta.contains_key("completed"));
        assert_eq!(task.claimed_by, None);
        assert!(resolve(&cfg, &t.id)
            .unwrap()
            .to_string_lossy()
            .contains("/tasks/open/"));
        // Cancel never sets completed.
        let (cancelled, _) = terminate(&cfg, &t.id, Terminal::Cancel, None, None).unwrap();
        assert!(cancelled.completed.is_none());
    }

    #[test]
    fn update_status_accepts_only_open_and_never_breaks_a_claim() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let reopen = || {
            update(
                &cfg,
                &t.id,
                UpdateTask {
                    status: Some("open".into()),
                    ..UpdateTask::default()
                },
            )
        };
        let err = update(
            &cfg,
            &t.id,
            UpdateTask {
                status: Some("done".into()),
                ..UpdateTask::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), 2);
        claim(&cfg, &t.id, "alice", false).unwrap();
        let err = reopen().unwrap_err();
        assert_eq!(err.code(), 2);
        assert!(err.to_string().contains("claimed by alice"), "{err}");
        release(&cfg, &t.id, "alice", false).unwrap();
        assert_eq!(reopen().unwrap().status, "open");
    }

    #[test]
    fn finishing_a_recurring_task_advances_due_and_deadline_in_place() {
        let (_d, cfg) = vault();
        let today = today_local(Zone::System);
        let past = recur::shift_days(today, -10);
        let t = new_task(
            &cfg,
            "Water plants",
            NewTask {
                due: Some(format!("{}T08:00", recur::date_text(past))),
                deadline: Some(recur::date_text(recur::shift_days(past, 2))),
                recur: Some("FREQ=DAILY".into()),
                body: "Keep it short.".into(),
                ..NewTask::default()
            },
        );
        claim(&cfg, &t.id, "alice", false).unwrap();
        let done = terminate_report(&cfg, &t.id, Terminal::Finish, None, None).unwrap();
        let tomorrow = recur::shift_days(today, 1);
        assert_eq!(
            done.next_due.as_deref(),
            Some(format!("{}T08:00", recur::date_text(tomorrow)).as_str())
        );
        let task = done.task;
        assert_eq!(task.status, "open");
        assert_eq!(task.claimed_by, None);
        assert!(task.completed.is_some());
        assert_eq!(task.deadline, Some(recur::shift_days(tomorrow, 2)));
        let path = resolve(&cfg, &t.id).unwrap();
        assert!(path.to_string_lossy().contains("/tasks/open/"));
        assert_eq!(body_at(&path), "Keep it short.");
        // Each finish advances again — a recurring finish is not idempotent.
        let again = terminate_report(&cfg, &t.id, Terminal::Finish, None, None).unwrap();
        assert_eq!(
            again.next_due.as_deref(),
            Some(format!("{}T08:00", recur::date_text(recur::shift_days(today, 2))).as_str())
        );
        // Cancel still closes it.
        let (cancelled, _) = terminate(&cfg, &t.id, Terminal::Cancel, None, None).unwrap();
        assert_eq!(cancelled.status, "cancelled");
    }

    #[test]
    fn final_ends_a_series_in_done_and_keeps_the_rule() {
        let (_d, cfg) = vault();
        let t = new_task(
            &cfg,
            "Standup",
            NewTask {
                due: Some(recur::date_text(recur::shift_days(
                    today_local(Zone::System),
                    -2,
                ))),
                recur: Some("FREQ=DAILY".into()),
                body: "Template body.".into(),
                ..NewTask::default()
            },
        );
        let report = terminate_with(
            &cfg,
            &t.id,
            Terminal::Finish,
            Some("series ended"),
            None,
            None,
            true,
        )
        .unwrap();
        assert_eq!(report.task.status, "done");
        assert!(report.task.completed.is_some());
        assert!(report.next_due.is_none(), "{:?}", report.next_due);
        // The rule stays in the file as history (product R6).
        assert_eq!(
            report
                .task
                .meta
                .get("recur")
                .and_then(|v| v.as_scalar_text()),
            Some("FREQ=DAILY".to_string())
        );
        assert!(resolve(&cfg, &t.id)
            .unwrap()
            .to_string_lossy()
            .contains("/tasks/done/"));

        // Without `--final` the same task is advanced, not closed: the regression guard.
        let plain = new_task(
            &cfg,
            "Plain",
            NewTask {
                due: Some(recur::date_text(recur::shift_days(
                    today_local(Zone::System),
                    -2,
                ))),
                recur: Some("FREQ=DAILY".into()),
                body: "Template body.".into(),
                ..NewTask::default()
            },
        );
        let report = terminate_report(&cfg, &plain.id, Terminal::Finish, None, None).unwrap();
        assert_eq!(report.task.status, "open");
        assert!(report.next_due.is_some());
        // The body is byte-identical: a recurring finish changes frontmatter only.
        assert_eq!(get(&cfg, &plain.id).unwrap().body, "Template body.");
    }

    #[test]
    fn none_selects_the_absence_of_a_relation() {
        let (_d, cfg) = vault();
        let parent = new_task(
            &cfg,
            "Parent",
            NewTask {
                section: Some("Backlog".into()),
                ..NewTask::default()
            },
        );
        let child = new_task(
            &cfg,
            "Child",
            NewTask {
                parent: Some(parent.id.clone()),
                section: Some("Backlog".into()),
                ..NewTask::default()
            },
        );
        let loose = new_task(&cfg, "Loose", NewTask::default());
        let f = Filter::unbounded();
        let ids = |q: TaskQuery| view_ids(&list_with(&cfg, &f, Availability::Any, &q).unwrap());

        let no_parent = TaskQuery {
            parent: Sel::None,
            ..TaskQuery::default()
        };
        assert!(ids(no_parent.clone()).contains(&loose.id));
        assert!(!ids(no_parent.clone()).contains(&child.id));

        let no_section = TaskQuery {
            section: Sel::None,
            ..TaskQuery::default()
        };
        assert_eq!(ids(no_section), [loose.id.as_str()]);

        // The section predicate composes with the parent predicate (product R12 scenario).
        let top_of_backlog = TaskQuery {
            parent: Sel::None,
            section: Sel::Is("Backlog".into()),
            ..TaskQuery::default()
        };
        assert_eq!(ids(top_of_backlog), [parent.id.as_str()]);

        // A task that gains the relation stops matching.
        update(
            &cfg,
            &loose.id,
            UpdateTask {
                parent: Some(parent.id.clone()),
                ..UpdateTask::default()
            },
        )
        .unwrap();
        assert!(!ids(no_parent).contains(&loose.id));
    }

    #[test]
    fn due_filters_never_hide_an_undated_blocker_from_readiness() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(
            &cfg,
            "B",
            NewTask {
                due: Some(recur::date_text(recur::shift_days(
                    today_local(Zone::System),
                    -1,
                ))),
                blocked_by: vec![a.id.clone()],
                ..NewTask::default()
            },
        );
        let overdue = TaskQuery {
            due: DueFilter {
                overdue: true,
                ..DueFilter::default()
            },
            ..TaskQuery::default()
        };
        let f = Filter::unbounded();
        assert!(list_with(&cfg, &f, Availability::Ready, &overdue)
            .unwrap()
            .is_empty());
        assert_eq!(
            view_ids(&list_with(&cfg, &f, Availability::Blocked, &overdue).unwrap()),
            [b.id.as_str()]
        );
    }

    #[test]
    fn due_filters_compare_calendar_days() {
        let (_d, cfg) = vault();
        let today = today_local(Zone::System);
        let mk = |title: &str, due: Option<NaiveDate>| {
            new_task(
                &cfg,
                title,
                NewTask {
                    due: due.map(recur::date_text),
                    ..NewTask::default()
                },
            )
            .id
        };
        let past = mk("past", Some(recur::shift_days(today, -3)));
        let now = mk("today", Some(today));
        let later = mk("later", Some(recur::shift_days(today, 5)));
        let none = mk("none", None);
        let done = mk("done-past", Some(recur::shift_days(today, -1)));
        terminate(&cfg, &done, Terminal::Finish, None, None).unwrap();
        let f = Filter {
            sort: SortKey::Due,
            ..Filter::unbounded()
        };
        let ids = |d: DueFilter| {
            let q = TaskQuery {
                due: d,
                ..TaskQuery::default()
            };
            view_ids(&list_with(&cfg, &f, Availability::Any, &q).unwrap())
        };
        assert_eq!(
            ids(DueFilter {
                overdue: true,
                ..DueFilter::default()
            }),
            [past.as_str()]
        );
        assert_eq!(
            ids(DueFilter {
                has_due: true,
                ..DueFilter::default()
            }),
            [past.clone(), done.clone(), now.clone(), later.clone()]
        );
        assert_eq!(
            ids(DueFilter {
                before: Some(today),
                ..DueFilter::default()
            }),
            [past.clone(), done.clone()]
        );
        assert_eq!(
            ids(DueFilter {
                after: Some(today),
                ..DueFilter::default()
            }),
            [later.as_str()]
        );
        // Sort by due puts undated last.
        assert_eq!(
            view_ids(&list(&cfg, &f, Availability::Any).unwrap()),
            [past, done, now, later, none]
        );
    }

    #[test]
    fn duplicate_titles_are_slug_normalised_and_task_only() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "Japan Visa", NewTask::default());
        assert_eq!(
            find_duplicate_title(&cfg, "japan  visa").as_deref(),
            Some(t.id.as_str())
        );
        assert_eq!(find_duplicate_title(&cfg, "Something else"), None);
        // The scan covers done/ too.
        terminate(&cfg, &t.id, Terminal::Finish, None, None).unwrap();
        assert_eq!(
            find_duplicate_title(&cfg, "Japan Visa").as_deref(),
            Some(t.id.as_str())
        );
    }

    #[test]
    fn a_corrupt_sibling_never_blocks_a_different_id() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let dir = open_dir(&cfg);
        std::fs::write(dir.join("t-BAD.md"), "---\n: : :\n---\nbroken\n").unwrap();
        assert!(claim(&cfg, &t.id, "alice", false).is_ok());
        assert!(terminate(&cfg, &t.id, Terminal::Finish, None, None).is_ok());
        assert_eq!(
            list(&cfg, &Filter::unbounded(), Availability::Any)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn not_found_carries_near_miss_candidates() {
        let (_d, cfg) = vault();
        let t = new_task(&cfg, "T", NewTask::default());
        let err = get(&cfg, "t-ZZZZ").unwrap_err();
        assert_eq!(err.code(), 3);
        assert!(err.candidates().contains(&t.id), "{:?}", err.candidates());
    }

    #[test]
    fn strict_claim_on_a_blocked_task_is_exit_five_and_writes_nothing() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(
            &cfg,
            "B",
            NewTask {
                blocked_by: vec![a.id.clone()],
                ..NewTask::default()
            },
        );
        let path = resolve(&cfg, &b.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let err = claim(&cfg, &b.id, "alice", true).unwrap_err();
        assert_eq!(err.code(), 5);
        assert_eq!(
            err.to_string(),
            format!("task {} is blocked by {}", b.id, a.id)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        let (task, unsatisfied) = claim(&cfg, &b.id, "alice", false).unwrap();
        assert_eq!(task.status, "claimed");
        assert_eq!(unsatisfied, [a.id]);
    }

    #[test]
    fn finishing_a_blocker_reports_the_newly_ready_dependents() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(
            &cfg,
            "B",
            NewTask {
                blocked_by: vec![a.id.clone()],
                ..NewTask::default()
            },
        );
        let (_, unblocked) = terminate(&cfg, &a.id, Terminal::Finish, None, None).unwrap();
        assert_eq!(unblocked, [b.id]);
    }

    #[test]
    fn a_cycle_is_refused_before_any_write() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(
            &cfg,
            "B",
            NewTask {
                blocked_by: vec![a.id.clone()],
                ..NewTask::default()
            },
        );
        let path = resolve(&cfg, &a.id).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let o = UpdateTask {
            blocked_by: Some(vec![b.id]),
            ..UpdateTask::default()
        };
        let err = update(&cfg, &a.id, o).unwrap_err();
        assert_eq!(err.code(), 2);
        assert!(err.to_string().starts_with("dependency cycle: "), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn create_and_update_mirror_the_edges_they_write() {
        let (_d, cfg) = vault();
        let a = new_task(&cfg, "A", NewTask::default());
        let b = new_task(
            &cfg,
            "B",
            NewTask {
                blocked_by: vec![a.id.clone()],
                ..NewTask::default()
            },
        );
        assert_eq!(get(&cfg, &a.id).unwrap().item.blocks, [b.id.clone()][..]);

        // A replace retracts the mirror it dropped.
        let o = UpdateTask {
            blocked_by: Some(vec![]),
            ..UpdateTask::default()
        };
        update(&cfg, &b.id, o).unwrap();
        assert!(get(&cfg, &a.id).unwrap().item.blocks.is_empty());
        assert!(deps::readiness(&rows(&cfg), &b.id).ready);
    }

    #[test]
    fn a_disabled_tasks_space_is_a_validation_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config_for(dir.path());
        cfg.spaces = crate::spaces::Spaces::resolve(
            dir.path(),
            &[(Space::Tasks, crate::spaces::SpaceSetting::Disabled)],
        )
        .unwrap();
        let err = create(&cfg, "T", NewTask::default()).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "space 'tasks' is disabled in [spaces]");
    }
}
