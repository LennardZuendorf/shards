//! `sync`: pull, then three-way merge every linked task, push the allow-listed local changes.
//!
//! Per linked task the base snapshot (what the last sync agreed on) decides which side changed
//! each field. Todoist wins a same-field conflict after the local file is copied to
//! `tasks/.conflicts/`. A push that fails leaves the base untouched, so the next run retries; one
//! task's failure never aborts the run. A no-op run writes nothing: not a task file, not a base.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use chrono::NaiveDateTime;
use serde_json::{json, Map, Value as Json};

use super::base::{self, Base};
use super::client::Client;
use super::merge::{self, Field, Merge};
use super::model::{Desired, Project, Section, Snapshot, TaskIn};
use super::status::{self, Counts, Source, SyncLock};
use super::store::{self, Applied, VaultTask};
use super::transport::Exchange;
use super::{
    apply_pull, desired_for, fetch, is_pushed, release_returned, todoist_cfg, Action, Remote,
    Report, TaskReport,
};
use crate::config::{Config, TodoistConfig};
use crate::domain::tasks::{self, Terminal};
use crate::error::Result;
use crate::model::task::is_terminal;
use crate::timefmt::{iso_seconds_z, Zone};

/// The most local-delete closes one run sends to Todoist. The rest wait for the next run, so a
/// bad scan can never close a whole project at once.
const MAX_LOCAL_CLOSES: usize = 10;

/// Everything one sync has to say.
#[derive(Clone, Debug)]
pub struct SyncReport {
    pub dry_run: bool,
    /// The pull half: creations, plus one row per linked task the merge looked at.
    pub pulled: Report,
    /// Tasks pushed to Todoist (or that would be, in a dry run).
    pub pushed: u32,
    pub conflicts: u32,
    /// `(todoist id, reason)` for every task whose push or write failed.
    pub failed: Vec<(String, String)>,
    /// Anything a person should look at that is not a failure.
    pub notes: Vec<String>,
    /// Links that ended this run: a file trashed, closed or left alone, a remote task closed.
    pub removed: Vec<Removal>,
    /// Task files that could not be read as a task. Nothing is closed, deleted or created
    /// on their account; a person repairs them.
    pub unreadable: Vec<String>,
}

/// What one run did about a task that is gone from one side.
#[derive(Clone, Debug)]
pub struct Removal {
    pub todoist_id: String,
    pub vault_id: Option<String>,
    /// `trashed` (deleted in Todoist), `closed` (completed beyond the window, closed locally),
    /// `closed_remote` (deleted locally, closed in Todoist), `unlinked` (nothing to send) or
    /// `kept` (absent from the lists but still open in Todoist). A dry run prefixes `would_`
    /// to the first three.
    pub action: String,
    /// Where the trashed file went.
    pub path: Option<String>,
}

impl Removal {
    fn new(todoist_id: &str, vault_id: Option<String>, action: &str) -> Removal {
        Removal {
            todoist_id: todoist_id.to_string(),
            vault_id,
            action: action.to_string(),
            path: None,
        }
    }
}

impl SyncReport {
    /// Record a task whose push or write failed.
    fn fail(&mut self, id: &str, error: impl std::fmt::Display) {
        self.failed.push((id.to_string(), error.to_string()));
    }

    pub fn to_json(&self) -> Json {
        let failed: Vec<Json> = self
            .failed
            .iter()
            .map(|(id, error)| json!({ "todoist_id": id, "error": error }))
            .collect();
        let mut root = Map::new();
        root.insert("dry_run".into(), json!(self.dry_run));
        root.insert("pushed".into(), json!(self.pushed));
        root.insert("conflicts".into(), json!(self.conflicts));
        root.insert("failed".into(), Json::Array(failed));
        root.insert("notes".into(), json!(self.notes));
        let removed: Vec<Json> = self
            .removed
            .iter()
            .map(|r| {
                json!({
                    "todoist_id": r.todoist_id,
                    "vault_id": r.vault_id,
                    "action": r.action,
                    "path": r.path,
                })
            })
            .collect();
        root.insert("removed".into(), Json::Array(removed));
        root.insert("unreadable".into(), json!(self.unreadable));
        root.insert("pulled".into(), self.pulled.to_json());
        Json::Object(root)
    }
}

/// The Todoist API priority for a vault label (4 is urgent; see `research.md`).
fn priority_number(label: &str) -> Option<u8> {
    match label {
        "urgent" => Some(4),
        "high" => Some(3),
        "normal" => Some(2),
        "low" => Some(1),
        _ => None,
    }
}

/// A local wall-clock `YYYY-MM-DDTHH:MM` as the UTC instant Todoist's `due_datetime` takes.
fn due_datetime(zone: Zone, local: &str) -> Option<String> {
    let naive = NaiveDateTime::parse_from_str(local, "%Y-%m-%dT%H:%M").ok()?;
    Some(iso_seconds_z(&zone.instant(&naive)?))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateAct {
    Close,
    Reopen,
}

/// What a merge needs sent to Todoist, and the fields it cannot send.
struct Plan {
    body: Map<String, Json>,
    /// `POST /tasks/<id>/move` bodies, in order. One destination field per call.
    moves: Vec<Json>,
    state: Option<StateAct>,
    /// Fields whose local change stays local: not sendable, or the project is not allow-listed.
    held: Vec<Field>,
    /// `unsupported push: <field>` lines for the report.
    unsupported: Vec<String>,
}

impl Plan {
    fn is_empty(&self) -> bool {
        self.body.is_empty() && self.moves.is_empty() && self.state.is_none()
    }
}

/// What the plan needs to turn vault names back into Todoist ids.
struct Ids<'a> {
    /// The zone a timed `due` is a wall clock in.
    zone: Zone,
    projects: &'a [Project],
    sections: &'a [Section],
    vault: &'a [VaultTask],
}

impl Ids<'_> {
    /// The id of the one project with this name; none (or several) is unresolved.
    fn project(&self, name: &str) -> Option<&str> {
        let mut found = self.projects.iter().filter(|p| p.name == name);
        match (found.next(), found.next()) {
            (Some(project), None) => Some(project.id.as_str()),
            _ => None,
        }
    }

    /// The id of the one section with this name inside the project.
    fn section(&self, project_id: &str, name: &str) -> Option<&str> {
        let mut found = self
            .sections
            .iter()
            .filter(|s| s.name == name && s.project_id.as_deref() == Some(project_id));
        match (found.next(), found.next()) {
            (Some(section), None) => Some(section.id.as_str()),
            _ => None,
        }
    }

    /// The Todoist id of a vault task, when it is linked.
    fn parent(&self, vault_id: &str) -> Option<&str> {
        self.vault
            .iter()
            .find(|v| v.id == vault_id)
            .and_then(|v| v.task.todoist_id.as_deref())
    }
}

/// Map the merge's push fields onto Todoist write calls.
///
/// `update` cannot move a task, so a project, section or parent change goes through
/// `POST /tasks/<id>/move` (`research.md`), one destination field per call: project first, then
/// section, then parent. A cleared section or parent moves the task to its project root. A name
/// that resolves to no Todoist id is held and reported, never guessed.
fn plan(m: &Merge, allowed: bool, recurring: bool, ids: &Ids) -> Plan {
    let mut out = Plan {
        body: Map::new(),
        moves: Vec::new(),
        state: None,
        held: Vec::new(),
        unsupported: Vec::new(),
    };
    let r = &m.result;
    let pushing = |field: Field| allowed && m.push.contains(&field);
    for &field in &m.push {
        if !allowed {
            out.held.push(field);
            continue;
        }
        let hold = |out: &mut Plan, why: &str| {
            out.held.push(field);
            out.unsupported
                .push(format!("unsupported push: {} ({why})", field.name()));
        };
        match field {
            Field::Title => {
                out.body.insert("content".into(), json!(r.title));
            }
            Field::Body => {
                out.body.insert("description".into(), json!(r.body));
            }
            Field::Tags => {
                out.body.insert("labels".into(), json!(r.tags));
            }
            Field::Priority => match priority_number(&r.priority) {
                Some(n) => {
                    out.body.insert("priority".into(), json!(n));
                }
                None => hold(&mut out, "unknown priority"),
            },
            Field::Due if recurring => hold(&mut out, "Todoist owns a recurring due"),
            Field::Due if r.due.is_empty() => hold(&mut out, "clearing a due is not verified"),
            Field::Due => {
                if r.due.contains('T') {
                    match due_datetime(ids.zone, &r.due) {
                        Some(value) => {
                            out.body.insert("due_datetime".into(), json!(value));
                        }
                        None => hold(&mut out, "unreadable due"),
                    }
                } else {
                    out.body.insert("due_date".into(), json!(r.due));
                }
            }
            Field::Deadline => {
                let value = if r.deadline.is_empty() {
                    Json::Null
                } else {
                    json!(r.deadline)
                };
                out.body.insert("deadline_date".into(), value);
            }
            Field::State => match r.state.as_str() {
                "done" => out.state = Some(StateAct::Close),
                "open" => out.state = Some(StateAct::Reopen),
                _ => hold(&mut out, "no Todoist equivalent"),
            },
            Field::Project | Field::Section | Field::Parent => {}
        }
    }

    // Moves. The project id is needed by a project change and by any change that clears
    // the section or parent (a move to the project root).
    let clears = (pushing(Field::Section) && r.section.is_empty())
        || (pushing(Field::Parent) && r.parent.is_empty());
    let mut project_id: Option<&str> = None;
    if pushing(Field::Project) || clears {
        project_id = ids.project(&r.project);
        match project_id {
            Some(id) => {
                out.moves.push(json!({ "project_id": id }));
            }
            None => {
                let why = format!("no Todoist project named `{}`", r.project);
                for field in [Field::Project, Field::Section, Field::Parent] {
                    let needs = match field {
                        Field::Project => true,
                        Field::Section => r.section.is_empty(),
                        _ => r.parent.is_empty(),
                    };
                    if pushing(field) && needs {
                        out.held.push(field);
                        out.unsupported
                            .push(format!("unsupported push: {} ({why})", field.name()));
                    }
                }
            }
        }
    }
    if pushing(Field::Section) && !r.section.is_empty() {
        let found = project_id
            .or_else(|| ids.project(&r.project))
            .and_then(|pid| ids.section(pid, &r.section));
        match found {
            Some(id) => out.moves.push(json!({ "section_id": id })),
            None => {
                out.held.push(Field::Section);
                out.unsupported.push(format!(
                    "unsupported push: section (no Todoist section named `{}` in `{}`)",
                    r.section, r.project
                ));
            }
        }
    }
    if pushing(Field::Parent) && !r.parent.is_empty() {
        match ids.parent(&r.parent) {
            Some(id) => out.moves.push(json!({ "parent_id": id })),
            None => {
                out.held.push(Field::Parent);
                out.unsupported.push(format!(
                    "unsupported push: parent (no Todoist task linked to `{}`)",
                    r.parent
                ));
            }
        }
    }
    out
}

/// Everything one sync run shares.
struct Run<'a> {
    cfg: &'a Config,
    remote: &'a Remote,
    todoist: &'a TodoistConfig,
    dry_run: bool,
    ids: Ids<'a>,
    /// Todoist project id to name.
    projects: HashMap<&'a str, &'a str>,
}

impl Run<'_> {
    /// Whether the project is on the push allow-list.
    fn pushes(&self, project_id: &str) -> bool {
        self.projects
            .get(project_id)
            .is_some_and(|project| is_pushed(self.todoist, project))
    }
}

/// How one `sync` call runs.
#[derive(Clone, Copy, Debug)]
pub struct SyncOptions {
    /// Merge and report; post and write nothing, take no lock and write no status.
    pub dry_run: bool,
    /// Who is syncing, recorded in the status file.
    pub source: Source,
    /// Whether `sync` writes the run's outcome itself. A one-shot caller leaves this on; the
    /// background tick turns it off and writes the outcome with `next_due` in one status update.
    pub record_outcome: bool,
}

impl SyncOptions {
    pub fn new(source: Source, dry_run: bool) -> SyncOptions {
        SyncOptions {
            dry_run,
            source,
            record_outcome: true,
        }
    }

    /// The caller writes the outcome: the background tick, which must publish it together with
    /// `next_due` so no reader sees a sync that has no next one scheduled.
    pub fn deferring_outcome(mut self) -> SyncOptions {
        self.record_outcome = false;
        self
    }
}

/// What a `sync` call came to.
#[derive(Clone, Debug)]
pub enum SyncOutcome {
    /// The sync ran.
    Done(Box<SyncReport>),
    /// Another sync (watch, CLI or the app) holds the lock. Nothing was read, sent or written.
    Busy,
}

impl SyncReport {
    /// The counts the status file keeps.
    pub fn counts(&self) -> Counts {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Counts {
            pulled: count(self.pulled.changes()),
            pushed: self.pushed,
            conflicts: self.conflicts,
            failed: count(self.failed.len()),
        }
    }
}

/// Pull, merge and push.
///
/// A dry run merges and reports; it posts and writes nothing, and takes no lock. A real run holds
/// `.shards/todoist/sync.lock` (`Busy` when another sync holds it) and records `running`, then
/// `idle` or `error`, in `.shards/todoist/status.json`. A run-level failure happens before any
/// write, so it leaves every file and base as it was. A caller that schedules syncs
/// ([`SyncOptions::deferring_outcome`]) records the outcome itself, so it can publish it and
/// `next_due` in one update.
pub fn sync(cfg: &Config, config_path: &Path, options: SyncOptions) -> Result<SyncOutcome> {
    // The error every command gives for a missing token, naming where it was looked for.
    let connect = || super::connect(cfg, config_path).map(|(_, client)| client);
    sync_connected(cfg, config_path, options, connect)
}

/// [`sync`] over the caller's `exchange`, which holds the credential: no token is resolved or
/// read. Locks, status and report are the same.
pub fn sync_with(
    cfg: &Config,
    config_path: &Path,
    options: SyncOptions,
    exchange: Box<dyn Exchange>,
) -> Result<SyncOutcome> {
    let connect = || Ok(Client::with_exchange(exchange));
    sync_connected(cfg, config_path, options, connect)
}

/// The one sync. `connect` makes the client, only once the run may start.
fn sync_connected(
    cfg: &Config,
    config_path: &Path,
    options: SyncOptions,
    connect: impl FnOnce() -> Result<Client>,
) -> Result<SyncOutcome> {
    // A missing [todoist] section is a config error: no lock, no status.
    todoist_cfg(cfg)?;
    super::refuse_linked(cfg)?;
    if options.dry_run {
        let report = run(cfg, connect()?, true, None)?;
        return Ok(SyncOutcome::Done(Box::new(report)));
    }
    let vault = cfg.vault();
    let Some(lock) = SyncLock::acquire(vault)? else {
        return Ok(SyncOutcome::Busy);
    };
    // `sync setup` may have linked the vault since `cfg` was loaded; it holds this lock while
    // it does, so the file is read again under it.
    if config_path.is_file() {
        super::refuse_linked(&crate::config::load_config(Some(config_path), Some(vault))?)?;
    }
    // The status is advisory: a sync never fails because it could not be written.
    let client = match connect() {
        Ok(client) => client,
        Err(error) => {
            if options.record_outcome {
                let _ = status::record_no_token(vault, options.source, None);
            }
            return Err(error);
        }
    };
    let _ = status::record_running(vault, options.source);
    match run(cfg, client, false, Some(&lock)) {
        Ok(report) => {
            if options.record_outcome {
                let _ = status::record_ok(vault, options.source, report.counts(), None);
            }
            Ok(SyncOutcome::Done(Box::new(report)))
        }
        Err(error) => {
            if options.record_outcome {
                let _ = status::record_error(vault, options.source, &error.to_string(), None);
            }
            Err(error)
        }
    }
}

/// One merge pass. `lock` is refreshed per task so a long run is never reclaimed as stale.
fn run(cfg: &Config, client: Client, dry_run: bool, lock: Option<&SyncLock>) -> Result<SyncReport> {
    let remote = fetch(cfg, client)?;
    let todoist = todoist_cfg(cfg)?;
    let vault_dir = cfg.vault();

    // A base with no readable file is either a local delete or a file that cannot be read.
    // Neither may become a new task, and only a clean absence may close anything in Todoist.
    let (before, unreadable) = store::scan(cfg);
    let mut no_create: HashSet<String> = HashSet::new();
    let mut local_deleted: Vec<String> = Vec::new();
    let mut held_notes: Vec<String> = Vec::new();
    let linked = base::ids(vault_dir)?;
    // No task folder and nothing readable in it, while links exist: the folder is missing,
    // unmounted or not synced yet, and every link would look deleted. Process no deletions.
    let folder_gone = !linked.is_empty()
        && before.is_empty()
        && unreadable.is_empty()
        && !tasks::folders_present(cfg);
    if folder_gone {
        held_notes.push(format!(
            "tasks folder missing or empty while {} links exist; local deletions not processed",
            linked.len()
        ));
    }
    for id in linked {
        if !store::find(&before, &id).is_empty() {
            continue;
        }
        no_create.insert(id.clone());
        if folder_gone {
            continue;
        }
        if unreadable
            .iter()
            .any(|path| store::may_hold_link(path, &id))
        {
            held_notes.push(format!(
                "todoist {id}: its task file is missing or unreadable; nothing closed, deleted or created"
            ));
        } else {
            local_deleted.push(id);
        }
    }

    // Before anything reads a link: these files no longer have one.
    let mut returned = Vec::new();
    let mut return_failures = Vec::new();
    for (row, released) in release_returned(cfg, &before, dry_run) {
        no_create.insert(row.todoist_id.clone());
        if let Err(error) = released {
            return_failures.push((row.todoist_id.clone(), error.to_string()));
        } else {
            held_notes.extend(row.note.clone());
        }
        returned.push(row);
    }

    // Creations only: every already-linked task is merged three-way below.
    let mut pulled = apply_pull(cfg, &remote, dry_run, true, &no_create)?;

    // A task created a moment ago already has its row. The merge loop still visits it to save
    // its first base, but must not add a second row.
    let created: HashSet<String> = pulled
        .tasks
        .iter()
        .filter(|row| row.action == Action::Created)
        .map(|row| row.todoist_id.clone())
        .collect();
    let mut vault = store::index(cfg);
    // A dry run (or a failed unlink) leaves the link in the file; nothing below may act on it.
    vault.retain(|file| {
        let link = file.task.todoist_id.as_deref();
        !returned
            .iter()
            .any(|row| link == Some(row.todoist_id.as_str()))
    });
    let section_names = remote.section_names();
    let run = Run {
        cfg,
        remote: &remote,
        todoist,
        dry_run,
        ids: Ids {
            zone: cfg.zone(),
            projects: &remote.projects,
            sections: &remote.sections,
            vault: &vault,
        },
        projects: remote.project_names(),
    };
    let mut report = SyncReport {
        dry_run,
        pulled: pulled.clone(),
        pushed: 0,
        conflicts: 0,
        failed: return_failures,
        notes: held_notes,
        removed: Vec::new(),
        unreadable: unreadable
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
    };
    let mut rows: Vec<TaskReport> = Vec::new();

    for task in &remote.tasks {
        if let Some(lock) = lock {
            lock.refresh();
        }
        let linked = store::find(&vault, &task.id);
        let [file] = linked.as_slice() else {
            continue;
        };
        let Some(&project) = run.projects.get(task.project_id.as_str()) else {
            continue;
        };
        let parent_vault = task.parent_id.as_deref().and_then(|parent| {
            store::find(&vault, parent)
                .first()
                .map(|found| found.id.clone())
        });
        let mut desired = desired_for(
            cfg.zone(),
            task,
            project,
            &section_names,
            parent_vault.as_deref(),
        );
        let local = store::local_snapshot(file);
        if task.parent_id.is_some() && parent_vault.is_none() {
            // The parent is not in the vault: Todoist's parent is unknown here, so leave it alone.
            desired.snapshot.parent = local.parent.clone();
        }
        let link = Link::new(task, file, &local, is_pushed(todoist, project));
        match one(&run, &link, desired) {
            Ok(done) => {
                report.pushed += u32::from(done.pushed);
                report.conflicts += u32::from(done.conflict);
                report.notes.extend(done.notes);
                if !created.contains(&task.id) {
                    rows.push(done.row);
                }
            }
            Err(error) => report.fail(&task.id, error),
        }
    }

    removals(&run, &local_deleted, &mut report)?;

    pulled.tasks.extend(rows);
    pulled.tasks.extend(returned);
    pulled.retries = remote.client.retries();
    report.pulled = pulled;
    Ok(report)
}

/// Whether a task fetched by id is complete.
pub(crate) fn is_complete(task: &TaskIn) -> bool {
    task.is_completed
        || task.completed_at.is_some()
        || task.extra.get("checked").and_then(Json::as_bool) == Some(true)
}

/// Todoist's `updated_at` for a fetched task.
pub(crate) fn updated_at(task: &TaskIn) -> Option<String> {
    task.extra
        .get("updated_at")
        .and_then(Json::as_str)
        .map(str::to_string)
}

/// The `would_` form of an action in a dry run.
fn act(dry_run: bool, action: &str) -> String {
    if dry_run {
        format!("would_{action}")
    } else {
        action.to_string()
    }
}

/// Whether the by-id answer positively says the task is deleted (see [`removals`]).
fn positively_deleted(looked: Option<&TaskIn>, in_window: bool) -> bool {
    match looked {
        None => !in_window,
        Some(task) => task.extra.get("is_deleted").and_then(Json::as_bool) == Some(true),
    }
}

/// Resolve every link that lost one side.
///
/// A task is trashed only when Todoist positively says it is deleted: `is_deleted`, or HTTP 404
/// from `GET /api/v1/tasks/<id>` while the id is also absent from the whole completed window
/// ([`super::COMPLETED_WINDOW_DAYS`]). The by-id endpoint is documented for active tasks only,
/// so a 404 alone does not exclude a completion. A completed answer is a completion. Any other
/// answer, including an error, changes nothing. A delete moves the file
/// to the Trash and never unlinks. A local delete closes the remote task only when no task file
/// could be it (`local_deleted` is already filtered) and the project is allow-listed.
fn removals(run: &Run, local_deleted: &[String], report: &mut SyncReport) -> Result<()> {
    let Run {
        cfg,
        remote,
        dry_run,
        ..
    } = *run;
    let vault_dir = cfg.vault();
    let known: HashSet<&str> = remote.tasks.iter().map(|task| task.id.as_str()).collect();

    // 1. Linked files whose Todoist task is in neither list. Terminal files have nothing left
    //    to lose or learn, so they are not asked about again.
    for local in run.ids.vault {
        let Some(todoist_id) = local.task.todoist_id.as_deref() else {
            continue;
        };
        if known.contains(todoist_id) || is_terminal(&local.task.status) {
            continue;
        }
        let looked = match remote.client.get_task(todoist_id) {
            Ok(looked) => looked,
            Err(error) => {
                report.fail(todoist_id, error);
                continue;
            }
        };
        let deleted = positively_deleted(looked.as_ref(), known.contains(todoist_id));
        let mut removal = Removal::new(todoist_id, Some(local.id.clone()), "");
        if deleted {
            removal.action = act(dry_run, "trashed");
            if !dry_run {
                // The mark lands before the file and the base go. A restore or a sync merge can
                // bring the file back, and only the mark says the link has ended.
                let trashed = base::tombstone(vault_dir, todoist_id, None)
                    .and_then(|()| trash_task(cfg, &local.id));
                match trashed {
                    Ok(location) => {
                        // The file is already in the Trash; a base that will not go is a
                        // failure for this task only, and the next run unlinks it.
                        if let Err(error) = base::remove(vault_dir, todoist_id) {
                            report.fail(todoist_id, error);
                            continue;
                        }
                        removal.path = Some(location);
                    }
                    Err(error) => {
                        report.fail(todoist_id, error);
                        continue;
                    }
                }
            }
        } else if looked.as_ref().is_some_and(is_complete) {
            if local.task.recur.is_some() {
                removal.action = "kept".to_string();
                report.notes.push(format!(
                    "{todoist_id}: completed in Todoist but recurring here; left open"
                ));
            } else {
                removal.action = act(dry_run, "closed");
                if !dry_run {
                    if let Err(error) =
                        tasks::terminate(cfg, &local.id, Terminal::Finish, None, cfg.agent())
                    {
                        report.fail(todoist_id, error);
                        continue;
                    }
                }
            }
        } else {
            removal.action = "kept".to_string();
            report.notes.push(format!(
                "{todoist_id}: in neither task list but still open in Todoist; left alone"
            ));
        }
        report.removed.push(removal);
    }

    // 2. Links whose local file was deleted cleanly.
    let mut closes = 0usize;
    let mut pending = 0usize;
    for todoist_id in local_deleted {
        // The first scan may have walked past a file that was moving (`open/` to `done/`). The
        // id of a missing file is unknown, so the check is a fresh scan, right before acting.
        let (again, unreadable_again) = store::scan(cfg);
        if !store::find(&again, todoist_id).is_empty()
            || unreadable_again
                .iter()
                .any(|path| store::may_hold_link(path, todoist_id))
        {
            report.notes.push(format!(
                "todoist {todoist_id}: its task file reappeared during sync; nothing closed, retried next run"
            ));
            continue;
        }
        let remote_task = remote.tasks.iter().find(|task| &task.id == todoist_id);
        let mut removal = Removal::new(todoist_id, None, "unlinked");
        if let Some(task) = remote_task.filter(|task| !is_complete(task)) {
            if task.due.as_ref().is_some_and(|due| due.is_recurring) {
                // A close advances a recurring task, which would clear the tombstone and bring
                // it back. Leave it open; only a later Todoist change clears the marker.
                report.notes.push(format!(
                    "{todoist_id}: recurring task deleted locally; left open in Todoist, ignored until its next change"
                ));
            } else if run.pushes(&task.project_id) {
                if closes >= MAX_LOCAL_CLOSES {
                    pending += 1;
                    continue;
                }
                closes += 1;
                if !dry_run {
                    if let Err(error) = remote.client.close_task(todoist_id) {
                        report.fail(todoist_id, error);
                        continue;
                    }
                }
                removal.action = act(dry_run, "closed_remote");
            } else {
                report.notes.push(format!(
                    "{todoist_id}: deleted here, but its project is not allow-listed; not closed in Todoist"
                ));
            }
        }
        if !dry_run {
            // The marker lands before the base goes: a crash between them retries the delete.
            let stamp = remote_task.and_then(updated_at);
            let ended = base::tombstone(vault_dir, todoist_id, stamp.as_deref())
                .and_then(|()| base::remove(vault_dir, todoist_id));
            if let Err(error) = ended {
                report.fail(todoist_id, error);
                continue;
            }
        }
        report.removed.push(removal);
    }
    if pending > 0 {
        report.notes.push(format!(
            "local deletions: cap reached, {pending} pending; they are processed next run"
        ));
    }
    Ok(())
}

/// Move one task file to the Trash under its entity lock; returns where it went.
fn trash_task(cfg: &Config, id: &str) -> Result<String> {
    let _guard = tasks::lock_entity(cfg, id)?;
    let path = tasks::resolve(cfg, id)?;
    let placed = cfg.trash_file(&path)?;
    Ok(placed.location().display().to_string())
}

/// One linked task: the Todoist task, its file, and what each side holds.
struct Link<'a> {
    task: &'a TaskIn,
    file: &'a VaultTask,
    local: &'a Snapshot,
    /// Whether the task's project is on the push allow-list.
    allowed: bool,
    /// Todoist's recurrence rule string, when the task recurs.
    recur: Option<String>,
    remote_updated: Option<String>,
}

impl<'a> Link<'a> {
    fn new(task: &'a TaskIn, file: &'a VaultTask, local: &'a Snapshot, allowed: bool) -> Link<'a> {
        Link {
            task,
            file,
            local,
            allowed,
            recur: task
                .due
                .as_ref()
                .filter(|due| due.is_recurring)
                .and_then(|due| due.string.clone()),
            remote_updated: updated_at(task),
        }
    }

    /// The one report row for this task.
    fn row(&self, action: Action, note: Option<String>, unsupported: Vec<String>) -> TaskReport {
        TaskReport {
            todoist_id: self.task.id.clone(),
            vault_id: Some(self.file.id.clone()),
            title: store::display_title(&self.local.title),
            action,
            unsupported,
            note,
        }
    }
}

/// One task's result.
struct Synced {
    row: TaskReport,
    pushed: bool,
    conflict: bool,
    notes: Vec<String>,
}

impl Synced {
    /// A task left alone this run; the note is also surfaced in the run's notes.
    fn skipped(link: &Link, note: String) -> Synced {
        Synced {
            row: link.row(Action::Skipped, Some(note.clone()), Vec::new()),
            pushed: false,
            conflict: false,
            notes: vec![note],
        }
    }
}

/// The base to merge against: the stored one, or the local file when it still matches the last
/// pull. `None` when neither exists and the file moved: a push would be a guess.
fn resolve_base(stored: Option<&Base>, link: &Link) -> Option<Base> {
    match stored {
        Some(base) => Some(base.clone()),
        None if store::is_local_baseline(link.file) => Some(Base {
            snapshot: link.local.clone(),
            recur: link.recur.clone(),
            remote_updated: link.remote_updated.clone(),
        }),
        None => None,
    }
}

/// Whether the file still says what the scan read (an earlier push may have taken a while).
enum Push {
    Sent,
    FileMoved,
}

/// Send the plan to Todoist, then record exactly what went out in the base.
fn push(run: &Run, link: &Link, base: &Base, m: &Merge, plan: &Plan) -> Result<Push> {
    let id = &link.task.id;
    let client = &run.remote.client;
    let still = store::current_snapshot(run.cfg, &link.file.id)?;
    if still.as_ref().map(Snapshot::digest) != Some(link.local.digest()) {
        return Ok(Push::FileMoved);
    }
    if !plan.body.is_empty() {
        client.update_task(id, &Json::Object(plan.body.clone()))?;
    }
    for destination in &plan.moves {
        client.move_task(id, destination)?;
    }
    // Close and reopen are not idempotent for a recurring task, so they go last.
    match plan.state {
        Some(StateAct::Close) => client.close_task(id)?,
        Some(StateAct::Reopen) => client.reopen_task(id)?,
        None => {}
    }
    // The sends are done. Record exactly what went out before touching the file, so a failed
    // or diverged local write cannot make the next run send the same close (or edit) again.
    // Only the pushed fields move: Todoist's own changes still reach the file on the next run.
    let mut sent = base.snapshot.clone();
    for &field in m.push.iter().filter(|field| !plan.held.contains(field)) {
        field.copy(&mut sent, &m.result);
    }
    base::save(
        run.cfg.vault(),
        id,
        &Base {
            snapshot: sent,
            recur: base.recur.clone(),
            remote_updated: base.remote_updated.clone(),
        },
    )?;
    Ok(Push::Sent)
}

/// What the next sync should treat as agreed: the merge result, except the fields whose local
/// change did not go out, which stay different from the local side and so are offered again.
fn next_base(link: &Link, base: &Base, m: &Merge, plan: &Plan) -> Base {
    let mut next = m.result.clone();
    for &field in &plan.held {
        field.copy(&mut next, &base.snapshot);
    }
    Base {
        snapshot: next,
        recur: link.recur.clone(),
        remote_updated: link.remote_updated.clone(),
    }
}

/// Write the merge result onto the file and save the next base. Returns the row's action and
/// any notes.
fn write_back(
    run: &Run,
    link: &Link,
    desired: Desired,
    m: &Merge,
    next: &Base,
    stored: Option<&Base>,
) -> Result<(Action, Vec<String>)> {
    let wants_write = *link.local != m.result
        || link.file.task.todoist_digest.as_deref() != Some(m.result.digest().as_str());
    let mut action = if wants_write {
        Action::Updated
    } else {
        Action::Unchanged
    };
    let mut notes = Vec::new();
    if run.dry_run {
        return Ok((action, notes));
    }
    if wants_write {
        let merged = Desired {
            snapshot: m.result.clone(),
            ..desired
        };
        match store::apply_merged(run.cfg, link.file, link.local, &merged, m.conflict)? {
            Applied::Updated => {}
            Applied::Unchanged => action = Action::Unchanged,
            Applied::Diverged => {
                notes.push(format!(
                    "{}: the file changed during the sync; nothing written, the next sync retries",
                    link.task.id
                ));
                return Ok((Action::Skipped, notes));
            }
        }
    }
    let changed = stored.is_none_or(|old| old.snapshot != next.snapshot || old.recur != next.recur);
    if changed {
        base::save(run.cfg.vault(), &link.task.id, next)?;
    }
    Ok((action, notes))
}

fn one(run: &Run, link: &Link, desired: Desired) -> Result<Synced> {
    let stored = base::load(run.cfg.vault(), &link.task.id)?;
    let Some(base) = resolve_base(stored.as_ref(), link) else {
        return Ok(Synced::skipped(
            link,
            format!(
                "{}: no base snapshot and local edits since the last pull; nothing synced",
                link.task.id
            ),
        ));
    };

    // A cleared priority has no Todoist value to send: for the merge it is "no change". The
    // write below puts the agreed priority back, so the file converges after one run.
    let mut merge_local = link.local.clone();
    if merge_local.priority.is_empty() {
        merge_local.priority = base.snapshot.priority.clone();
    }
    let m = merge::merge(&base.snapshot, &merge_local, &desired.snapshot);
    let plan = plan(&m, link.allowed, link.recur.is_some(), &run.ids);
    let pushed = !plan.is_empty();

    if pushed && !run.dry_run {
        if let Push::FileMoved = push(run, link, &base, &m, &plan)? {
            return Ok(Synced::skipped(
                link,
                format!(
                    "{}: changed during sync, retried next run; nothing sent",
                    link.task.id
                ),
            ));
        }
    }

    let next = next_base(link, &base, &m, &plan);
    let (action, notes) = write_back(run, link, desired, &m, &next, stored.as_ref())?;

    let unsupported: Vec<String> = plan
        .unsupported
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let conflicting: Vec<&str> = m
        .fields
        .iter()
        .filter(|(_, outcome)| *outcome == merge::FieldOutcome::Conflict)
        .map(|(field, _)| field.name())
        .collect();
    let note = m.conflict.then(|| {
        format!(
            "{} changed on both sides: Todoist kept, local copy in .conflicts/",
            conflicting.join(", ")
        )
    });
    Ok(Synced {
        row: link.row(action, note, unsupported),
        pushed,
        conflict: m.conflict,
        notes,
    })
}
