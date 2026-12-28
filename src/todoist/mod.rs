//! Todoist sync, slice 1: a read-only pull into the tasks space.
//!
//! One pull reads every project, maps every task onto the vault's fields, and either
//! creates, updates, or refuses to touch it. Nothing is ever sent to Todoist. A task is matched by
//! `todoist_id`, so a second pull is an update — or a no-op — never a duplicate.
//!
//! Two safety rules define the slice:
//!
//! - A task whose vault state no longer matches the digest the last pull wrote is **divergent**.
//!   It is reported and left untouched; local work is never overwritten by a pull.
//! - Anything Todoist holds that the vault cannot represent is named in the per-task field
//!   report. That list is the input to the write-back slice, so it is printed, not dropped.

pub(crate) mod base;
pub mod client;
pub mod linkstate;
pub(crate) mod merge;
pub mod model;
#[cfg(not(target_family = "wasm"))]
pub mod overview;
pub mod schedule;
#[cfg(not(target_family = "wasm"))]
pub mod secret;
pub mod status;
pub mod store;
pub mod sync;
#[cfg(not(target_family = "wasm"))]
pub mod tick;
mod transport;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::Duration as ChronoDuration;
use serde_json::{json, Map, Value as Json};

use crate::config::{Config, TodoistConfig};
use crate::error::{Result, ShardsError};
use crate::timefmt::{iso_z, now_utc, Zone};
use client::Client;
use model::{Project, Section, TaskIn};
use store::Applied;

/// The envelope `kind` of "no token is stored anywhere".
pub const KIND_NO_TOKEN: &str = "todoist_no_token";
/// The envelope `kind` of "the config has no `[todoist]` section".
pub const KIND_NOT_CONFIGURED: &str = "todoist_not_configured";

pub use sync::{sync, sync_with, SyncOptions, SyncOutcome, SyncReport};
pub use transport::{Exchange, ExchangeReply};

/// How far back the completed-task fetch reaches. Todoist allows "up to 3 months" for
/// `GET /api/v1/tasks/completed/by_completion_date` (`research.md`); 90 days stays inside that.
/// A linked task that left the active list and is not in this window is either deleted or was
/// completed longer ago than a sync gap this wide; see `sync::removals`.
pub const COMPLETED_WINDOW_DAYS: i64 = 90;

/// One Todoist project as `shards todoist projects` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    /// Whether the project is on the `[todoist].projects` push allow-list.
    pub pushed: bool,
    pub parent_id: Option<String>,
}

/// Whether `[todoist].projects` (the push allow-list) names this project.
pub fn is_pushed(cfg: &TodoistConfig, project_name: &str) -> bool {
    cfg.projects.iter().any(|name| name.trim() == project_name)
}

/// List every Todoist project and mark which ones are on the push allow-list.
pub fn projects(cfg: &Config, config_path: &Path) -> Result<Vec<ProjectRow>> {
    let (todoist, client) = connect(cfg, config_path)?;
    let projects: Vec<Project> = client.get_all("/api/v1/projects")?;
    Ok(projects
        .into_iter()
        .map(|project| ProjectRow {
            pushed: is_pushed(todoist, &project.name),
            id: project.id,
            name: project.name,
            parent_id: project.parent_id,
        })
        .collect())
}

/// The `[todoist]` section, or the one error every command gives when it is missing.
pub(crate) fn todoist_cfg(cfg: &Config) -> Result<&TodoistConfig> {
    cfg.todoist.as_ref().ok_or_else(|| {
        ShardsError::kinded(
            KIND_NOT_CONFIGURED,
            "todoist: no [todoist] section in the config (add projects = [\"…\"])",
        )
    })
}

/// The `[todoist]` section and a client holding its token.
fn connect<'a>(cfg: &'a Config, config_path: &Path) -> Result<(&'a TodoistConfig, Client)> {
    let todoist = todoist_cfg(cfg)?;
    let token = client::resolve_token(todoist, config_path, cfg.vault())?;
    Ok((todoist, Client::new(&todoist.base_url, token)))
}

/// What a pull did to one task (or would do, in a dry run).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Created,
    Updated,
    Unchanged,
    Diverged,
    Skipped,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Created => "created",
            Action::Updated => "updated",
            Action::Unchanged => "unchanged",
            Action::Diverged => "diverged",
            Action::Skipped => "skipped",
        }
    }
}

/// One task's outcome, including the properties the vault cannot represent.
#[derive(Clone, Debug)]
pub struct TaskReport {
    pub todoist_id: String,
    pub vault_id: Option<String>,
    pub title: String,
    pub action: Action,
    pub unsupported: Vec<String>,
    pub note: Option<String>,
}

impl TaskReport {
    /// A task the run left alone, with the reason.
    fn skipped(task: &TaskIn, title: String, unsupported: Vec<String>, note: String) -> TaskReport {
        TaskReport {
            todoist_id: task.id.clone(),
            vault_id: None,
            title,
            action: Action::Skipped,
            unsupported,
            note: Some(note),
        }
    }
}

/// Everything one pull has to say.
#[derive(Clone, Debug)]
pub struct Report {
    pub dry_run: bool,
    pub allow_list: Vec<String>,
    pub mirrored_projects: Vec<String>,
    pub missing_projects: Vec<String>,
    pub tasks: Vec<TaskReport>,
    pub retries: u32,
}

impl Report {
    fn count(&self, action: Action) -> usize {
        self.tasks.iter().filter(|t| t.action == action).count()
    }

    pub fn created(&self) -> usize {
        self.count(Action::Created)
    }

    pub fn updated(&self) -> usize {
        self.count(Action::Updated)
    }

    pub fn unchanged(&self) -> usize {
        self.count(Action::Unchanged)
    }

    pub fn diverged(&self) -> usize {
        self.count(Action::Diverged)
    }

    pub fn skipped(&self) -> usize {
        self.count(Action::Skipped)
    }

    /// Writes this pull performed (or would perform): creates plus updates.
    pub fn changes(&self) -> usize {
        self.created() + self.updated()
    }

    /// The machine-readable payload. Counts are explicit so a caller never has to derive them.
    pub fn to_json(&self) -> Json {
        let mut projects = Map::new();
        projects.insert("allow_list".into(), json!(self.allow_list));
        projects.insert("mirrored".into(), json!(self.mirrored_projects));
        projects.insert("missing".into(), json!(self.missing_projects));

        let mut counts = Map::new();
        counts.insert("created".into(), json!(self.created()));
        counts.insert("updated".into(), json!(self.updated()));
        counts.insert("unchanged".into(), json!(self.unchanged()));
        counts.insert("diverged".into(), json!(self.diverged()));
        counts.insert("skipped".into(), json!(self.skipped()));
        counts.insert("changes".into(), json!(self.changes()));

        let tasks: Vec<Json> = self
            .tasks
            .iter()
            .map(|task| {
                let mut row = Map::new();
                row.insert("todoist_id".into(), json!(task.todoist_id));
                row.insert("vault_id".into(), json!(task.vault_id));
                row.insert("title".into(), json!(task.title));
                row.insert("action".into(), json!(task.action.as_str()));
                row.insert("unsupported".into(), json!(task.unsupported));
                if let Some(note) = &task.note {
                    row.insert("note".into(), json!(note));
                }
                Json::Object(row)
            })
            .collect();

        let mut root = Map::new();
        root.insert("dry_run".into(), json!(self.dry_run));
        root.insert("projects".into(), Json::Object(projects));
        root.insert("counts".into(), Json::Object(counts));
        root.insert("retries".into(), json!(self.retries));
        root.insert("tasks".into(), Json::Array(tasks));
        Json::Object(root)
    }
}

/// Everything one run read from Todoist, shared by `pull` and `sync`.
pub(crate) struct Remote {
    pub(crate) client: Client,
    pub(crate) allow_list: Vec<String>,
    pub(crate) projects: Vec<Project>,
    pub(crate) sections: Vec<Section>,
    /// One entry per Todoist id, completed window included, in id order.
    pub(crate) tasks: Vec<TaskIn>,
}

impl Remote {
    /// Project id to name.
    pub(crate) fn project_names(&self) -> HashMap<&str, &str> {
        self.projects
            .iter()
            .map(|project| (project.id.as_str(), project.name.as_str()))
            .collect()
    }

    /// Section id to name.
    pub(crate) fn section_names(&self) -> HashMap<&str, &str> {
        self.sections
            .iter()
            .map(|section| (section.id.as_str(), section.name.as_str()))
            .collect()
    }
}

/// Map one Todoist task onto the vault's fields, resolving its section name.
pub(crate) fn desired_for(
    zone: Zone,
    task: &TaskIn,
    project_name: &str,
    section_names: &HashMap<&str, &str>,
    parent_vault: Option<&str>,
) -> model::Desired {
    let section = task
        .section_id
        .as_deref()
        .and_then(|id| section_names.get(id).copied());
    model::desired(zone, task, project_name, section, parent_vault)
}

/// Read projects, sections, active tasks and the recently completed window.
pub(crate) fn fetch(cfg: &Config, client: Client) -> Result<Remote> {
    let todoist = todoist_cfg(cfg)?;
    let allow_list: Vec<String> = todoist
        .projects
        .iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();

    let projects: Vec<Project> = client.get_all("/api/v1/projects")?;
    let sections: Vec<Section> = client.get_all("/api/v1/sections")?;
    let active: Vec<TaskIn> = client.get_all("/api/v1/tasks")?;

    // Completion state is a first-class pull field, so recently completed tasks are fetched too.
    let until = now_utc();
    let since = until - ChronoDuration::days(COMPLETED_WINDOW_DAYS);
    let completed_path = format!(
        "/api/v1/tasks/completed/by_completion_date?since={}&until={}",
        client::encode_component(&iso_z(&since)),
        client::encode_component(&iso_z(&until))
    );
    let completed: Vec<TaskIn> = client.get_all(&completed_path)?;

    // One entry per Todoist id: the completed window can repeat a task that is active again,
    // and the active row is the current state.
    let mut all: BTreeMap<String, TaskIn> = BTreeMap::new();
    for task in completed.into_iter().chain(active) {
        all.insert(task.id.clone(), task);
    }
    Ok(Remote {
        client,
        allow_list,
        projects,
        sections,
        tasks: all.into_values().collect(),
    })
}

/// A linked vault leaves Todoist to its hub: two syncs from two copies would fight.
pub(crate) fn refuse_linked(cfg: &Config) -> Result<()> {
    match cfg.sync.hub {
        Some(_) => Err(ShardsError::validation(
            "todoist: this vault is linked to a hub, which syncs with Todoist; \
             run `shards todoist sync` to ask it, or `shards sync unlink`",
        )),
        None => Ok(()),
    }
}

/// Pull every Todoist project into the vault; the allow-list only governs push. `dry_run` reads and reports only.
pub fn pull(cfg: &Config, config_path: &Path, dry_run: bool) -> Result<Report> {
    refuse_linked(cfg)?;
    let (_, client) = connect(cfg, config_path)?;
    let remote = fetch(cfg, client)?;
    let mut returned = Vec::new();
    let mut no_create = HashSet::new();
    for (row, released) in release_returned(cfg, &store::index(cfg), dry_run) {
        released?;
        no_create.insert(row.todoist_id.clone());
        returned.push(row);
    }
    let mut report = apply_pull(cfg, &remote, dry_run, false, &no_create)?;
    report.tasks.extend(returned);
    Ok(report)
}

/// Turn every task that came back after a delete into a normal local task.
///
/// Such a file still names an item whose link already ended: a mark and no base. A restore, an
/// undo or a sync merge brought it back after the item was closed or deleted. Until the link is
/// gone nothing could sync it, or the next run would delete it again. A delete that has not been
/// synced yet still has its base, so undoing it keeps the link.
pub(crate) fn release_returned(
    cfg: &Config,
    files: &[store::VaultTask],
    dry_run: bool,
) -> Vec<(TaskReport, Result<()>)> {
    let vault = cfg.vault();
    let mut out = Vec::new();
    for file in files {
        let Some(todoist_id) = file.task.todoist_id.as_deref() else {
            continue;
        };
        // An id or a base that cannot be read is left to the merge, which reports it.
        if !matches!(base::load(vault, todoist_id), Ok(None))
            || !matches!(base::tombstone_of(vault, todoist_id), Ok(Some(_)))
        {
            continue;
        }
        // The mark lands first: a crash between the two writes repeats both.
        let released = if dry_run {
            Ok(())
        } else {
            base::mark_returned(vault, todoist_id).and_then(|()| store::unlink(cfg, &file.id))
        };
        let note = format!(
            "{todoist_id}: {} came back after a delete; {} its Todoist link, kept as a local task",
            file.id,
            if dry_run { "would drop" } else { "dropped" }
        );
        out.push((
            TaskReport {
                todoist_id: todoist_id.to_string(),
                vault_id: Some(file.id.clone()),
                title: store::display_title(&file.task.title),
                action: Action::Skipped,
                unsupported: Vec::new(),
                note: Some(note),
            },
            released,
        ));
    }
    out
}

/// Create (and, unless `create_only`, update) vault tasks from one fetch.
///
/// `create_only` leaves every already-linked task to the caller: `sync` merges those three-way.
/// `no_create` holds Todoist ids this pull leaves alone: a linked task whose file is missing or
/// unreadable is the caller's to resolve, not a new task, and so is one that just came back.
pub(crate) fn apply_pull(
    cfg: &Config,
    remote: &Remote,
    dry_run: bool,
    create_only: bool,
    no_create: &HashSet<String>,
) -> Result<Report> {
    let Remote {
        client,
        allow_list,
        projects,
        tasks,
        ..
    } = remote;
    let allow_list = allow_list.clone();

    let project_names = remote.project_names();
    let section_names = remote.section_names();
    let mirrored: Vec<String> = projects
        .iter()
        .map(|project| project.name.clone())
        .collect();
    let missing_projects: Vec<String> = allow_list
        .iter()
        .filter(|name| !projects.iter().any(|project| &project.name == *name))
        .cloned()
        .collect();
    let mirrored_ids: HashSet<&str> = project_names.keys().copied().collect();

    let depths = depths(tasks, &mirrored_ids);

    let vault = store::index(cfg);
    let mut vault_ids: HashMap<String, String> = HashMap::new();
    let mut reports: Vec<TaskReport> = Vec::new();

    for task in ordered(tasks, &depths) {
        let Some(&project_name) = project_names.get(task.project_id.as_str()) else {
            reports.push(TaskReport::skipped(
                task,
                store::display_title(&task.content),
                Vec::new(),
                format!("project {} is not in the mirror", task.project_id),
            ));
            continue;
        };

        let mut note: Option<String> = None;
        let mut parent_vault: Option<String> = None;
        if let Some(parent) = task.parent_id.as_deref() {
            if !depths.contains_key(parent) || depths.get(&task.id).copied().flatten().is_none() {
                note = Some(format!("parent {parent} is not part of the mirrored set"));
            } else if let Some(vault_id) = vault_ids.get(parent) {
                parent_vault = Some(vault_id.clone());
            } else if dry_run {
                parent_vault = Some("<created-in-this-run>".to_string());
            } else {
                note = Some(format!("parent {parent} was not mirrored in this pull"));
            }
        }

        let desired = desired_for(
            cfg.zone(),
            task,
            project_name,
            &section_names,
            parent_vault.as_deref(),
        );

        let mut unsupported = desired.unsupported.clone();
        if let Some(section_id) = task.section_id.as_deref() {
            if !section_names.contains_key(section_id) {
                unsupported.push("section".to_string());
            }
        }
        unsupported.sort();
        unsupported.dedup();

        if let Some(note) = note {
            reports.push(TaskReport::skipped(
                task,
                store::display_title(&desired.snapshot.title),
                unsupported,
                note,
            ));
            continue;
        }

        let existing = store::find(&vault, &task.id);
        if existing.len() > 1 {
            reports.push(TaskReport::skipped(
                task,
                store::display_title(&desired.snapshot.title),
                unsupported,
                "more than one vault task carries this todoist_id".to_string(),
            ));
            continue;
        }

        if no_create.contains(&task.id) {
            continue;
        }

        match existing.first() {
            None => {
                if let Some(stone) = base::tombstone_of(cfg.vault(), &task.id)? {
                    let complete = sync::is_complete(task);
                    // Active with the stamp the delete saw: Todoist has said nothing new, so the
                    // delete stands. Only a pull-only project leaves an active task here (an
                    // allow-listed one was closed in Todoist).
                    let unchanged = !complete
                        && stone.remote_updated.is_some()
                        && stone.remote_updated == sync::updated_at(task);
                    if stone.returned || complete || unchanged {
                        let note = if stone.returned {
                            "came back here as a local task; not imported again"
                        } else if complete {
                            "deleted here earlier; not re-created (reopen it in Todoist to bring it back)"
                        } else {
                            "deleted here; pull-only project, not closed in Todoist; ignored until reopened"
                        };
                        reports.push(TaskReport::skipped(
                            task,
                            store::display_title(&desired.snapshot.title),
                            unsupported,
                            note.to_string(),
                        ));
                        continue;
                    }
                    // Active again: Todoist reopened or changed it, so it is a new task here.
                    if !dry_run {
                        base::clear_tombstone(cfg.vault(), &task.id)?;
                    }
                }
                let vault_id = if dry_run {
                    None
                } else {
                    Some(store::create(cfg, &desired)?)
                };
                if let Some(id) = &vault_id {
                    vault_ids.insert(task.id.clone(), id.clone());
                } else {
                    vault_ids.insert(task.id.clone(), "<created-in-this-run>".to_string());
                }
                reports.push(TaskReport {
                    todoist_id: task.id.clone(),
                    vault_id,
                    title: store::display_title(&desired.snapshot.title),
                    action: Action::Created,
                    unsupported,
                    note: None,
                });
            }
            Some(vault_task) => {
                vault_ids.insert(task.id.clone(), vault_task.id.clone());
                if create_only {
                    continue;
                }
                let action = if !store::is_local_baseline(vault_task) {
                    Action::Diverged
                } else if store::local_snapshot(vault_task).digest() == desired.digest() {
                    Action::Unchanged
                } else if dry_run {
                    Action::Updated
                } else {
                    match store::apply(cfg, vault_task, &desired)? {
                        Applied::Updated => Action::Updated,
                        Applied::Unchanged => Action::Unchanged,
                        Applied::Diverged => Action::Diverged,
                    }
                };
                reports.push(TaskReport {
                    todoist_id: task.id.clone(),
                    vault_id: Some(vault_task.id.clone()),
                    title: if action == Action::Diverged {
                        store::display_title(&vault_task.task.title)
                    } else {
                        store::display_title(&desired.snapshot.title)
                    },
                    action,
                    unsupported,
                    note: None,
                });
            }
        }
    }

    Ok(Report {
        dry_run,
        allow_list,
        mirrored_projects: mirrored,
        missing_projects,
        tasks: reports,
        retries: client.retries(),
    })
}

/// Whether every ancestor link in one task's chain resolves inside the mirrored set.
///
/// `None` means the task or one of its ancestors has no mirrored parent (or the chain loops);
/// such a task is skipped rather than guessed into a dependency edge.
fn depth_of(
    id: &str,
    by_id: &BTreeMap<String, TaskIn>,
    visiting: &mut HashSet<String>,
    memo: &mut BTreeMap<String, Option<usize>>,
) -> Option<usize> {
    if let Some(known) = memo.get(id) {
        return *known;
    }
    if !visiting.insert(id.to_string()) {
        return None;
    }
    let parent = by_id.get(id).and_then(|task| task.parent_id.as_deref());
    let depth = match parent {
        None => Some(0),
        Some(parent) => match by_id.get(parent) {
            Some(_) => depth_of(parent, by_id, visiting, memo).map(|d| d + 1),
            None => None,
        },
    };
    visiting.remove(id);
    memo.insert(id.to_string(), depth);
    depth
}

/// Depth for every task in the mirrored set; tasks rooted outside it are absent (and skipped).
fn depths(tasks: &[TaskIn], mirrored_ids: &HashSet<&str>) -> BTreeMap<String, Option<usize>> {
    let by_id: BTreeMap<String, TaskIn> = tasks
        .iter()
        .filter(|task| mirrored_ids.contains(task.project_id.as_str()))
        .map(|task| (task.id.clone(), task.clone()))
        .collect();
    let mut memo = BTreeMap::new();
    let mut visiting = HashSet::new();
    for id in by_id.keys() {
        depth_of(id, &by_id, &mut visiting, &mut memo);
    }
    memo
}

/// Parents first, then children; unresolved tasks last.
fn ordered<'a>(tasks: &'a [TaskIn], depths: &BTreeMap<String, Option<usize>>) -> Vec<&'a TaskIn> {
    let mut rows: Vec<(Option<usize>, &TaskIn)> = tasks
        .iter()
        .map(|task| (depths.get(&task.id).copied().flatten(), task))
        .collect();
    rows.sort_by_key(|(depth, task)| (*depth, task.id.clone()));
    rows.into_iter().map(|(_, task)| task).collect()
}

/// A dry-run description used in human output.
pub fn planned_verb(action: Action, dry_run: bool) -> &'static str {
    match (action, dry_run) {
        (Action::Created, true) => "would create",
        (Action::Updated, true) => "would update",
        (Action::Created, false) => "created",
        (Action::Updated, false) => "updated",
        (Action::Unchanged, _) => "unchanged",
        (Action::Diverged, _) => "diverged",
        (Action::Skipped, _) => "skipped",
    }
}
