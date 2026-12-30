//! Tool dispatch: the 43 names, wired to the same domain seams the CLI calls.
//!
//! Every tool builds a `Ctx` (never a tty, always machine mode) around a freshly loaded
//! config, so a config that appears after startup is picked up on the next call and a missing
//! one is a per-call `config_missing` envelope rather than a dead server. Nothing here
//! re-implements domain logic; the tools are adapters over `domain::*` and `search::*`.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json};

use crate::config::{load_config, Config};
use crate::ctx::CallCtx;
use crate::ctx::Ctx;
use crate::domain::claim_session::ClaimSession;
use crate::domain::deps;
use crate::domain::memories::{self, ListMemoryOpts, NewMemory, RecallOpts, UpdateMemory};
use crate::domain::notes::{self, NewNote, UpdateNote};
use crate::domain::recur::parse_filter_date;
use crate::domain::scratch as scratch_domain;
use crate::domain::tasks::{
    self, Availability, DueFilter, NewTask, Sel, TaskQuery, Terminal, UpdateTask,
};
use crate::domain::{activity, assets, context, lenses};
use crate::domain::{AppendOpts, Filter, SortKey};
use crate::error::{Result, ShardsError};
use crate::fm::View;
use crate::globals::GlobalOpts;
use crate::mcp::{errors, guide, instructions, schema, ToolProfile};
use crate::model::asset::ASSET_FIELDS;
use crate::model::memory::MEMORY_FIELDS;
use crate::model::note::NOTE_FIELDS;
use crate::model::scratch::SCRATCH_FIELDS;
use crate::model::task::{Task, TASK_FIELDS};
use crate::render::entry;
use crate::search::{self, Engine, SearchFilter};
use crate::spaces::Space;
use std::sync::{Arc, Mutex};

/// How many memories `session-start` picks.
const SESSION_MEMORY_CAP: usize = 5;
/// The activity window `session-start` reads.
const SESSION_ACTIVITY_LIMIT: i64 = 20;
/// The sort keys `note list` accepts.
const NOTE_SORTS: [SortKey; 3] = [SortKey::Updated, SortKey::Created, SortKey::Title];
/// The sort keys `memory list` accepts.
const MEMORY_SORTS: [SortKey; 4] = [
    SortKey::Updated,
    SortKey::Created,
    SortKey::Title,
    SortKey::Importance,
];
/// The sort keys `asset list` accepts.
const ASSET_SORTS: [SortKey; 4] = [
    SortKey::Updated,
    SortKey::Created,
    SortKey::Title,
    SortKey::Bytes,
];
/// The `graph` directions.
const DIRECTIONS: [&str; 3] = ["out", "in", "both"];

/// A tool's return value plus whether it needs the list wrapper.
#[derive(Debug)]
pub struct Outcome {
    pub value: Json,
    pub list: bool,
}

fn object(value: Json) -> Outcome {
    Outcome { value, list: false }
}

fn rows(values: Vec<Json>) -> Outcome {
    Outcome {
        value: Json::Array(values),
        list: true,
    }
}

/// The bootstrap guide is embedded in the binary and also works before a vault exists.
pub(super) fn guide_outcome(arguments: &Json, client: Option<&str>) -> Result<Outcome> {
    let topic = Args::new(arguments).str("topic")?;
    Ok(object(guide::guide(
        topic.as_deref(),
        client.unwrap_or_default(),
        crate::VERSION,
    )))
}

// ---------------------------------------------------------------------------------------
// argument access
// ---------------------------------------------------------------------------------------

/// A tool call's arguments, typed on read.
struct Args<'a> {
    raw: &'a Json,
}

/// Canonical graph arguments shared by the local dispatcher and the unified hub.
pub struct GraphQuery {
    pub seed_id: String,
    pub depth: i64,
    pub direction: String,
}

impl GraphQuery {
    pub fn parse(arguments: &Json, graph: bool) -> Result<Self> {
        let args = Args::new(arguments);
        let direction = if graph {
            args.str_or("direction", "out")?
        } else {
            "out".into()
        };
        if !DIRECTIONS.contains(&direction.as_str()) {
            return Err(ShardsError::Validation(format!(
                "invalid direction: '{direction}' (use out, in, both)"
            )));
        }
        Ok(Self {
            seed_id: args.req_str("seed_id")?,
            depth: args.int_or("depth", 1)?,
            direction,
        })
    }
}

/// The MCP boundary's copy of `GlobalOpts::normalize`'s rule: a blank `owner` is absent.
///
/// The CLI drops a blank `--owner` where the flags enter, so `--owner ""` and
/// `--owner "   "` both mean "no filter" (`product-cli.md`: an empty `--owner` reads as
/// absent, never as an identity). Without the same rule here, `shards_note_list
/// {"owner": ""}` filtered on the empty string and answered `[]` where the CLI answered every
/// row — one flag, two answers. Applied once to the argument map, so every tool that reads
/// `owner` inherits it and none can drift.
fn identity_normalized(arguments: &Json) -> Json {
    let mut normalized = arguments.clone();
    if let Some(map) = normalized.as_object_mut() {
        let blank =
            matches!(map.get("owner"), Some(Json::String(owner)) if owner.trim().is_empty());
        if blank {
            map.insert("owner".to_string(), Json::Null);
        }
    }
    normalized
}

impl<'a> Args<'a> {
    fn new(raw: &'a Json) -> Args<'a> {
        Args { raw }
    }

    /// The value at `key`, treating an absent key and an explicit `null` alike.
    fn get(&self, key: &str) -> Option<&Json> {
        match self.raw.get(key) {
            None | Some(Json::Null) => None,
            Some(value) => Some(value),
        }
    }

    fn str(&self, key: &str) -> Result<Option<String>> {
        match self.get(key) {
            None => Ok(None),
            Some(Json::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(errors::wrong_type(key, "a string")),
        }
    }

    fn req_str(&self, key: &str) -> Result<String> {
        self.str(key)?.ok_or_else(|| errors::missing(key))
    }

    fn str_or(&self, key: &str, default: &str) -> Result<String> {
        Ok(self.str(key)?.unwrap_or_else(|| default.to_string()))
    }

    fn flag(&self, key: &str) -> Result<bool> {
        match self.get(key) {
            None => Ok(false),
            Some(Json::Bool(b)) => Ok(*b),
            Some(_) => Err(errors::wrong_type(key, "a boolean")),
        }
    }

    fn int(&self, key: &str) -> Result<Option<i64>> {
        match self.get(key) {
            None => Ok(None),
            Some(value) => value
                .as_i64()
                .map(Some)
                .ok_or_else(|| errors::wrong_type(key, "an integer")),
        }
    }

    fn int_or(&self, key: &str, default: i64) -> Result<i64> {
        Ok(self.int(key)?.unwrap_or(default))
    }

    fn num(&self, key: &str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(value) => value
                .as_f64()
                .map(Some)
                .ok_or_else(|| errors::wrong_type(key, "a number")),
        }
    }

    fn list(&self, key: &str) -> Result<Option<Vec<String>>> {
        match self.get(key) {
            None => Ok(None),
            Some(Json::Array(items)) => {
                let mut out: Vec<String> = Vec::new();
                for item in items {
                    match item {
                        Json::String(s) => out.push(s.clone()),
                        _ => return Err(errors::wrong_type(key, "an array of strings")),
                    }
                }
                Ok(Some(out))
            }
            Some(_) => Err(errors::wrong_type(key, "an array of strings")),
        }
    }

    /// A number, or the empty string to clear: `None` keeps, `Some(None)` clears.
    fn num_or_clear(&self, key: &str) -> Result<Option<Option<f64>>> {
        match self.get(key) {
            None => Ok(None),
            Some(Json::String(s)) if s.trim().is_empty() => Ok(Some(None)),
            Some(Json::String(s)) => tasks::parse_order(s).map(Some),
            Some(value) => value
                .as_f64()
                .map(|n| Some(Some(n)))
                .ok_or_else(|| errors::wrong_type(key, "a number or an empty string")),
        }
    }

    fn list_or_empty(&self, key: &str) -> Result<Vec<String>> {
        Ok(self.list(key)?.unwrap_or_default())
    }

    fn req_list(&self, key: &str) -> Result<Vec<String>> {
        let values = self.list(key)?.ok_or_else(|| errors::missing(key))?;
        if values.is_empty() {
            return Err(ShardsError::Validation(format!(
                "parameter '{key}' must name at least one id"
            )));
        }
        Ok(values)
    }
}

// ---------------------------------------------------------------------------------------
// the server
// ---------------------------------------------------------------------------------------

fn insert_desktop_readiness(
    map: &mut serde_json::Map<String, Json>,
    fields: &tasks::DesktopTaskReadiness,
) {
    map.insert(
        "effective_blockers".into(),
        serde_json::json!(fields.effective),
    );
    map.insert(
        "blocked_by_unsatisfied".into(),
        serde_json::json!(fields.unsatisfied),
    );
    map.insert("ready".into(), serde_json::json!(fields.ready));
    map.insert(
        "available_ready".into(),
        serde_json::json!(fields.available_ready),
    );
}

/// The stdio server's state: where the config lives, the tool profile it mounts, and the
/// instructions built once.
pub struct Server {
    config_flag: Option<PathBuf>,
    vault_flag: Option<PathBuf>,
    profile: ToolProfile,
    instructions: String,
    bound_config: Option<Config>,
    desktop_reads: bool,
    /// `clientInfo.name` from `initialize`: the default harness for a session-owned claim.
    client_name: Mutex<Option<String>>,
}

impl Server {
    /// Build the server. A config that will not load is not fatal: the instructions degrade
    /// and every tool call reports `config_missing` in its own envelope.
    pub fn new(config_flag: Option<PathBuf>, vault_flag: Option<PathBuf>) -> Server {
        Server::with_profile(config_flag, vault_flag, ToolProfile::All)
    }

    /// Build the server with a mounted tool profile; `shards mcp --tools memory` asks for this.
    pub fn with_profile(
        config_flag: Option<PathBuf>,
        vault_flag: Option<PathBuf>,
        profile: ToolProfile,
    ) -> Server {
        let loaded = load_config(config_flag.as_deref(), vault_flag.as_deref()).ok();
        let instructions = instructions::build(loaded.as_ref());
        Server {
            config_flag,
            vault_flag,
            profile,
            instructions,
            bound_config: None,
            desktop_reads: false,
            client_name: Mutex::new(None),
        }
    }

    /// One daemon request, with configuration and MCP session defaults isolated from other callers.
    pub fn for_daemon_request(
        cfg: Config,
        profile: ToolProfile,
        client_name: Option<String>,
    ) -> Server {
        Server {
            config_flag: None,
            vault_flag: None,
            profile,
            instructions: instructions::build(Some(&cfg)),
            bound_config: Some(cfg),
            desktop_reads: false,
            client_name: Mutex::new(client_name),
        }
    }

    /// Enable desktop-only derived task fields on the existing local read routes.
    pub fn with_desktop_reads(mut self) -> Self {
        self.desktop_reads = true;
        self
    }

    /// Record the MCP client's self-reported name from `initialize`.
    pub fn set_client_name(&self, name: Option<String>) {
        if let Ok(mut slot) = self.client_name.lock() {
            *slot = name;
        }
    }

    fn default_harness(&self) -> Option<String> {
        let name = self.client_name.lock().ok()?.clone()?;
        Some(crate::domain::claim_session::harness_from_client(&name))
    }

    /// The claim identity the call's `harness`, `session` and `label` arguments name, if any.
    fn claim_identity(&self, a: &Args, with_label: bool) -> Result<Option<ClaimSession>> {
        let harness = a.str("harness")?;
        let session = a.str("session")?;
        let label = if with_label { a.str("label")? } else { None };
        let default = if session.is_some() && harness.is_none() {
            self.default_harness()
        } else {
            None
        };
        ClaimSession::from_args(
            harness.as_deref(),
            session.as_deref(),
            label.as_deref(),
            default.as_deref(),
        )
    }

    /// The tool profile this server mounts.
    pub fn profile(&self) -> ToolProfile {
        self.profile
    }

    /// The instructions block sent with `initialize`.
    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    /// A per-call context: machine mode, never a tty, acting as `owner` when one was passed.
    fn ctx(&self, owner: Option<String>) -> Result<Ctx> {
        let config = match &self.bound_config {
            Some(cfg) => cfg.clone(),
            None => load_config(self.config_flag.as_deref(), self.vault_flag.as_deref())?,
        };
        let globals = GlobalOpts {
            json: true,
            quiet: false,
            owner,
            mine: false,
            config: self.config_flag.clone(),
            vault: self.vault_flag.clone(),
        };
        Ok(Ctx::with_config(globals, config, false))
    }

    /// Dispatch one `tools/call`.
    pub fn call(&self, name: &str, arguments: &Json) -> Result<Outcome> {
        // A tool outside the mounted profile is unknown here, exactly like an unregistered one.
        if schema::find(name).is_none() || !self.profile.mounts(name) {
            return Err(errors::unknown_tool(name));
        }
        // The guide reads no vault: it answers even when no config can be loaded.
        if name == "shards_guide" {
            return self.dispatch(name, arguments);
        }
        let cfg = match &self.bound_config {
            Some(cfg) => cfg.clone(),
            None => load_config(self.config_flag.as_deref(), self.vault_flag.as_deref())?,
        };
        self.call_with(cfg, name, arguments)
    }

    /// Execute local callers with explicit configuration through the shared dispatcher.
    pub fn call_with(&self, cfg: Config, name: &str, arguments: &Json) -> Result<Outcome> {
        self.call_in(
            &CallCtx {
                cfg: Arc::new(cfg),
                principal: None,
            },
            name,
            arguments,
        )
    }

    /// Execute one immutable principal against the same domain dispatcher as local MCP.
    pub fn call_in(&self, ctx: &CallCtx, name: &str, arguments: &Json) -> Result<Outcome> {
        if schema::find(name).is_none() || !self.profile.mounts(name) {
            return Err(errors::unknown_tool(name));
        }
        if (self.profile == ToolProfile::Readonly
            && name == "shards_task_next"
            && arguments.get("claim").is_some_and(|v| v != false))
            || (self.profile == ToolProfile::Agent
                && name == "shards_memory_new"
                && arguments.get("supersedes").is_some())
        {
            return Err(errors::unknown_tool(name));
        }
        let mut cfg = (*ctx.cfg).clone();
        if let Some(spaces) = profile_spaces(self.profile) {
            cfg.spaces.restrict_profile(spaces);
        }
        cfg.spaces.set_principal(ctx.principal.clone());
        let mut arguments = identity_normalized(arguments);
        if let Some(principal) = &ctx.principal {
            principal
                .authorize(&cfg, name, &arguments)
                .map_err(super::remote::safe_error)?;
            cfg.core.agent = Some(principal.actor().to_string());
            if matches!(name, "shards_task_claim" | "shards_task_next") {
                if let Some(map) = arguments.as_object_mut() {
                    map.insert("strict".into(), Json::Bool(true));
                }
            }
            // Health reports only the remote execution route, never local configuration.
            if name == "shards_health" {
                return Ok(object(serde_json::json!({"mode":"builtin"})));
            }
        }
        let bound = Server {
            config_flag: None,
            vault_flag: None,
            profile: self.profile,
            instructions: String::new(),
            bound_config: Some(cfg.clone()),
            desktop_reads: self.desktop_reads && ctx.principal.is_none(),
            // A remote caller gets no client-name default: its identity is its token.
            client_name: Mutex::new(if ctx.principal.is_none() {
                self.client_name.lock().ok().and_then(|g| g.clone())
            } else {
                None
            }),
        };
        let result = bound.dispatch(name, &arguments);
        if ctx.principal.is_none() && !cfg.spaces.profile_restricted() {
            return result;
        }
        result
            .map(|mut result| {
                super::remote::redact(&cfg, name, &mut result.value);
                result
            })
            .map_err(|error| {
                if ctx.principal.is_some() {
                    super::remote::safe_error(error)
                } else {
                    error
                }
            })
    }

    fn dispatch(&self, name: &str, arguments: &Json) -> Result<Outcome> {
        if schema::find(name).is_none() {
            return Err(errors::unknown_tool(name));
        }
        let a = Args::new(arguments);
        match name {
            "shards_note_get" => self.note_get(&a),
            "shards_note_list" => self.note_list(&a),
            "shards_task_get" => self.task_get(&a),
            "shards_task_list" => self.task_list(&a),
            "shards_search" => self.search(&a),
            "shards_health" => self.health(),
            "shards_recent_activity" => self.recent_activity(&a),
            "shards_build_context" => self.build_context(&a),
            "shards_graph" => self.graph(&a),
            "shards_project" => self.project(&a),
            "shards_session_start" => self.session_start(&a),
            "shards_note_new" => self.note_new(&a),
            "shards_note_append" => self.note_append(&a),
            "shards_task_new" => self.task_new(&a),
            "shards_task_append" => self.task_append(&a),
            "shards_note_update" => self.note_update(&a),
            "shards_note_adopt" => self.note_adopt(&a),
            "shards_note_claim" => self.note_claim(&a),
            "shards_note_release" => self.note_release(&a),
            "shards_task_claim" => self.task_claim(&a),
            "shards_task_release" => self.task_release(&a),
            "shards_task_finish" => self.terminate(&a, Terminal::Finish),
            "shards_task_update" => self.task_update(&a),
            "shards_task_cancel" => self.terminate(&a, Terminal::Cancel),
            "shards_memory_new" => self.memory_new(&a),
            "shards_memory_append" => self.memory_append(&a),
            "shards_memory_update" => self.memory_update(&a),
            "shards_memory_supersede" => self.memory_supersede(&a),
            "shards_memory_forget" => self.memory_forget(&a),
            "shards_memory_get" => self.memory_get(&a),
            "shards_memory_list" => self.memory_list(&a),
            "shards_memory_recall" => self.memory_recall(&a),
            "shards_scratch_set" => self.scratch_set(&a),
            "shards_scratch_append" => self.scratch_append(&a),
            "shards_scratch_get" => self.scratch_get(&a),
            "shards_scratch_list" => self.scratch_list(&a),
            "shards_asset_get" => self.asset_get(&a),
            "shards_asset_list" => self.asset_list(&a),
            "shards_asset_attach" => self.asset_attach(&a),
            "shards_task_block" => self.task_block(&a),
            "shards_task_unblock" => self.task_unblock(&a),
            "shards_task_next" => self.task_next(&a),
            "shards_guide" => self.guide(&a),
            other => Err(errors::unknown_tool(other)),
        }
    }

    // -----------------------------------------------------------------------------------
    // notes
    // -----------------------------------------------------------------------------------

    fn note_get(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let view = notes::get(ctx.cfg()?, &a.req_str("id")?)?;
        Ok(object(entry(
            &view.item.meta,
            NOTE_FIELDS.fields(),
            Some(&view.body),
            Some(&view.path),
        )))
    }

    fn note_list(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let filter = Filter {
            tags: a.list("tags")?,
            any_tag: a.flag("any_tag")?,
            owner: a.str("owner")?,
            mine: false,
            me: cfg.agent().map(str::to_string),
            cutoff: cutoff(a, "since")?,
            stale_cutoff: None,
            sort: SortKey::parse(&a.str_or("sort", "updated")?, &NOTE_SORTS)?,
            limit: Some(a.int_or("limit", 20)?),
            extra: Vec::new(),
        }
        .with_extra("type", a.str("note_type")?.as_deref());
        let views = notes::list(cfg, &filter, false)?;
        Ok(rows(
            views
                .iter()
                .map(|v| entry(&v.item.meta, NOTE_FIELDS.fields(), None, Some(&v.path)))
                .collect(),
        ))
    }

    fn note_new(&self, a: &Args) -> Result<Outcome> {
        let owner = a.str("owner")?;
        let ctx = self.ctx(owner.clone())?;
        let cfg = ctx.cfg()?;
        let title = a.req_str("title")?;
        // The advisory names the *prior* id, so it is computed before the create.
        let duplicate = notes::find_duplicate_title(cfg, &title);
        let note = notes::create(
            cfg,
            &title,
            NewNote {
                note_type: a.str_or("note_type", "note")?,
                tags: a.list_or_empty("tags")?,
                owner,
                body: a.str_or("body", "")?,
            },
        )?;
        Ok(object(with_warnings(
            entry(&note.meta, NOTE_FIELDS.fields(), None, None),
            duplicate_warning(duplicate.as_deref()),
        )))
    }

    fn note_append(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let opts = AppendOpts {
            section: a.str("section")?,
            timestamp: a.flag("timestamp")?,
            actor: ctx.actor().map(str::to_string),
        };
        let note = notes::append(ctx.cfg()?, &a.req_str("target")?, &a.req_str("text")?, opts)?;
        Ok(object(entry(&note.meta, NOTE_FIELDS.fields(), None, None)))
    }

    fn note_update(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let note = notes::update(
            ctx.cfg()?,
            &a.req_str("target")?,
            UpdateNote {
                tags: a.str("tags")?,
                new_type: a.str("new_type")?,
                title: None,
                owner: None,
            },
        )?;
        Ok(object(entry(&note.meta, NOTE_FIELDS.fields(), None, None)))
    }

    /// Adopt foreign Markdown files in place, one atomic transaction each. `owner` here is the
    /// area to stamp into the file (never the acting identity), exactly as the CLI treats it.
    fn note_adopt(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let owner = a.str("owner")?;
        let targets: Vec<PathBuf> = a
            .req_list("paths")?
            .into_iter()
            .map(PathBuf::from)
            .collect();
        if cfg.spaces.principal().is_some() {
            let (adopted, partial) = notes::adopt_remote(cfg, &targets, owner.as_deref())?;
            let root = cfg.root(Space::Notes)?;
            let entries: Vec<_> = adopted
                .iter()
                .map(|one| {
                    let path = one.path.strip_prefix(root).unwrap_or(Path::new(""));
                    serde_json::json!({"id": one.id, "path": path})
                })
                .collect();
            return if partial {
                Ok(object(serde_json::json!({
                    "partial": true,
                    "failed_index": entries.len(),
                    "committed": entries
                })))
            } else {
                Ok(rows(entries))
            };
        }
        let adopted = notes::adopt(cfg, &targets, owner.as_deref())?;
        Ok(rows(
            adopted
                .iter()
                .map(|one| {
                    let mut row = Map::new();
                    row.insert("id".to_string(), Json::String(one.id.clone()));
                    row.insert("path".to_string(), Json::String(vault_rel(cfg, &one.path)));
                    Json::Object(row)
                })
                .collect(),
        ))
    }

    /// Claim a note atomically: a test-and-set on `claimed_by` alone.
    fn note_claim(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(a.str("claimer")?)?;
        let who = ctx.actor().map(str::to_string).ok_or_else(|| {
            ShardsError::Validation(
                "no agent identity: pass claimer or set [core].agent".to_string(),
            )
        })?;
        let note = notes::claim(ctx.cfg()?, &a.req_str("target")?, &who)?;
        Ok(object(entry(&note.meta, NOTE_FIELDS.fields(), None, None)))
    }

    /// Release a note claim; `force` breaks another holder's live claim.
    fn note_release(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(a.str("owner")?)?;
        let who = ctx.actor().map(str::to_string).ok_or_else(|| {
            ShardsError::Validation("no agent identity: pass owner or set [core].agent".to_string())
        })?;
        let note = notes::release(ctx.cfg()?, &a.req_str("target")?, &who, a.flag("force")?)?;
        Ok(object(entry(&note.meta, NOTE_FIELDS.fields(), None, None)))
    }

    // -----------------------------------------------------------------------------------
    // tasks
    // -----------------------------------------------------------------------------------

    fn task_get(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let id = a.req_str("id")?;
        let view = tasks::get(cfg, &id)?;
        let graph_rows = tasks::graph_rows(cfg);
        let projection = self
            .desktop_reads
            .then(|| tasks::desktop_task_readiness(cfg.zone(), &graph_rows, &id))
            .flatten();
        let ready = projection.as_ref().map_or_else(
            || deps::readiness(&graph_rows, &id).ready,
            |fields| fields.ready,
        );
        let mut payload = entry(
            &view.item.meta,
            TASK_FIELDS.fields(),
            Some(&view.body),
            Some(&view.path),
        );
        if let Some(map) = payload.as_object_mut() {
            map.insert("ready".to_string(), Json::Bool(ready));
            if let Some(fields) = projection.as_ref() {
                insert_desktop_readiness(map, fields);
            }
            // The token a checked body write passes back (`task get --json` reports the same
            // key): the hash of exactly the description this reply carries.
            map.insert(
                "body_sha256".to_string(),
                Json::String(tasks::body_sha256(&view.body)),
            );
        }
        Ok(object(payload))
    }

    fn task_list(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let (ready, blocked, available) =
            (a.flag("ready")?, a.flag("blocked")?, a.flag("available")?);
        let availability = if ready {
            Availability::Ready
        } else if blocked {
            Availability::Blocked
        } else if available {
            Availability::Available
        } else {
            Availability::Any
        };
        let sort_name = match a.str("sort")? {
            Some(value) => value,
            None if available || ready => "priority".to_string(),
            None => "updated".to_string(),
        };
        // A negative limit is the engine's "no cap".
        let limit = if a.flag("all")? {
            -1
        } else {
            a.int_or("limit", 20)?
        };
        let statuses = match a.str("status")? {
            Some(value) => tasks::parse_status_csv(&value)?,
            None => None,
        };
        let filter = Filter {
            tags: a.list("tags")?,
            any_tag: a.flag("any_tag")?,
            owner: a.str("owner")?,
            mine: a.flag("mine")?,
            me: cfg.agent().map(str::to_string),
            cutoff: cutoff(a, "since")?,
            stale_cutoff: cutoff(a, "stale")?,
            sort: SortKey::parse(&sort_name, &tasks::TASK_SORT_KEYS)?,
            // A status union is a membership set the shared filter cannot express, so it and
            // the limit are both applied after the select.
            limit: if statuses.is_some() {
                None
            } else {
                Some(limit)
            },
            extra: Vec::new(),
        }
        .with_extra("project", a.str("project")?.as_deref());
        // `parent: "none"` / `section: "none"` select the absence of the relation — a
        // predicate, not a match on the word — so they travel in the task query.
        let query = TaskQuery {
            due: DueFilter {
                before: a
                    .str("due_before")?
                    .map(|v| parse_filter_date("due_before", &v))
                    .transpose()?,
                after: a
                    .str("due_after")?
                    .map(|v| parse_filter_date("due_after", &v))
                    .transpose()?,
                overdue: a.flag("overdue")?,
                has_due: a.flag("has_due")?,
            },
            parent: Sel::parse(a.str("parent")?.as_deref()),
            section: Sel::parse(a.str("section")?.as_deref()),
        };

        let (views, _, projection) =
            tasks::list_with_projection(cfg, &filter, availability, &query, self.desktop_reads)?;
        let views: Vec<View<Task>> = match &statuses {
            Some(wanted) => {
                let mut kept: Vec<View<Task>> = views
                    .into_iter()
                    .filter(|v| wanted.iter().any(|s| s == &v.item.status))
                    .collect();
                if limit >= 0 {
                    kept.truncate(usize::try_from(limit).unwrap_or(0));
                }
                kept
            }
            None => views,
        };
        Ok(rows(
            views
                .iter()
                .map(|v| {
                    let mut entry = entry(&v.item.meta, TASK_FIELDS.fields(), None, Some(&v.path));
                    if let Some(fields) = projection.as_ref().and_then(|p| p.get(&v.item.id)) {
                        if let Some(map) = entry.as_object_mut() {
                            insert_desktop_readiness(map, fields);
                        }
                    }
                    // The same conditional marker the CLI carries: a stale claim is the fleet's
                    // stuck signal, and `takeover` is what clears it.
                    if tasks::claim_is_recoverable(&v.item) {
                        if let Some(map) = entry.as_object_mut() {
                            map.insert("claim_recoverable".to_string(), Json::Bool(true));
                        }
                    }
                    entry
                })
                .collect(),
        ))
    }

    fn task_new(&self, a: &Args) -> Result<Outcome> {
        let owner = a.str("owner")?;
        let ctx = self.ctx(owner.clone())?;
        let cfg = ctx.cfg()?;
        let title = a.req_str("title")?;
        let duplicate = tasks::find_duplicate_title(cfg, &title);
        let task = tasks::create(
            cfg,
            &title,
            NewTask {
                priority: a.str("priority")?,
                tags: a.list_or_empty("tags")?,
                owner,
                body: a.str_or("body", "")?,
                project: a.str("project")?,
                blocks: a.list_or_empty("blocks")?,
                blocked_by: a.list_or_empty("blocked_by")?,
                due: a.str("due")?,
                deadline: a.str("deadline")?,
                recur: a.str("recur")?,
                recur_from: a.str("recur_from")?,
                parent: a.str("parent")?,
                section: a.str("section")?,
                order: a.num("order")?,
            },
        )?;
        Ok(object(with_warnings(
            entry(&task.meta, TASK_FIELDS.fields(), None, None),
            duplicate_warning(duplicate.as_deref()),
        )))
    }

    fn task_append(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let opts = AppendOpts {
            section: a.str("section")?,
            timestamp: a.flag("timestamp")?,
            actor: ctx.actor().map(str::to_string),
        };
        let task = tasks::append(
            ctx.cfg()?,
            &a.req_str("task_id")?,
            &a.req_str("text")?,
            opts,
        )?;
        Ok(object(entry(&task.meta, TASK_FIELDS.fields(), None, None)))
    }

    fn task_update(&self, a: &Args) -> Result<Outcome> {
        // `owner` here reassigns accountability; it is not the acting identity.
        let ctx = self.ctx(None)?;
        let task = tasks::update(
            ctx.cfg()?,
            &a.req_str("task_id")?,
            UpdateTask {
                priority: a.str("priority")?,
                tags: a.str("tags")?,
                title: a.str("title")?,
                project: a.str("project")?,
                owner: a.str("owner")?,
                blocks: a.list("blocks")?,
                blocked_by: a.list("blocked_by")?,
                status: a.str("status")?,
                due: a.str("due")?,
                deadline: a.str("deadline")?,
                recur: a.str("recur")?,
                recur_from: a.str("recur_from")?,
                parent: a.str("parent")?,
                section: a.str("section")?,
                order: a.num_or_clear("order")?,
            },
        )?;
        Ok(object(entry(&task.meta, TASK_FIELDS.fields(), None, None)))
    }

    fn task_claim(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(a.str("claimer")?)?;
        let cfg = ctx.cfg()?;
        let id = a.req_str("task_id")?;
        let who = ctx.actor().map(str::to_string).ok_or_else(|| {
            ShardsError::Validation(
                "no agent identity: pass claimer or set [core].agent".to_string(),
            )
        })?;
        let strict = a.flag("strict")? || cfg.tasks.strict;
        let takeover = a.flag("takeover")?;
        let session = self.claim_identity(a, true)?;
        let (task, unsatisfied, tentative) =
            tasks::claim_session_confirmed(cfg, &id, &who, strict, takeover, session.as_ref())?;
        let mut payload = entry(&task.meta, TASK_FIELDS.fields(), None, None);
        if !unsatisfied.is_empty() {
            if let Some(map) = payload.as_object_mut() {
                map.insert("blocked_by_unsatisfied".to_string(), strings(&unsatisfied));
            }
        }
        if tentative {
            mark_tentative(&mut payload);
        }
        Ok(object(payload))
    }

    fn task_release(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(a.str("owner")?)?;
        let who = ctx.actor().map(str::to_string).ok_or_else(|| {
            ShardsError::Validation("no agent identity: pass owner or set [core].agent".to_string())
        })?;
        // No `force`: breaking a peer's live claim stays a human, CLI-only act. `takeover`
        // is the one override this surface carries, and only past the stale window.
        let session = self.claim_identity(a, false)?;
        let task = tasks::release_with(
            ctx.cfg()?,
            &a.req_str("task_id")?,
            &who,
            false,
            a.flag("takeover")?,
            session.as_ref(),
        )?;
        Ok(object(entry(&task.meta, TASK_FIELDS.fields(), None, None)))
    }

    fn terminate(&self, a: &Args, kind: Terminal) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let text = match kind {
            Terminal::Finish => a.str("outcome")?,
            Terminal::Cancel => a.str("reason")?,
        };
        let expected_due = match kind {
            Terminal::Finish => a.str("expected_due")?,
            Terminal::Cancel => None,
        };
        // `final` only exists on the finish tool; on a cancel the series end is the cancel.
        let final_ = match kind {
            Terminal::Finish => a.flag("final")?,
            Terminal::Cancel => false,
        };
        let actor = ctx.actor().map(str::to_string);
        let done = tasks::terminate_with(
            ctx.cfg()?,
            &a.req_str("task_id")?,
            kind,
            text.as_deref(),
            actor.as_deref(),
            expected_due.as_deref(),
            final_,
        )?;
        let mut payload = entry(&done.task.meta, TASK_FIELDS.fields(), None, None);
        if let Some(map) = payload.as_object_mut() {
            if !done.unblocked.is_empty() {
                map.insert("unblocked".to_string(), strings(&done.unblocked));
            }
            if let Some(next) = &done.next_due {
                map.insert("next_due".to_string(), Json::String(next.clone()));
            }
        }
        // The warning key appears only when there is something to say, so a plain finish
        // keeps its pre-v2 payload shape.
        let mut warnings = done.warnings;
        if done.next_due.is_some() && text.as_deref().is_some_and(|t| !t.is_empty()) {
            warnings.push(
                "outcome text is not recorded on a recurring finish; use shards_task_append"
                    .to_string(),
            );
        }
        if !warnings.is_empty() {
            payload = with_warnings(payload, warnings);
        }
        Ok(object(payload))
    }

    fn task_block(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let (task, _warnings) =
            deps::block(ctx.cfg()?, &a.req_str("task_id")?, &a.req_list("on")?)?;
        Ok(object(entry(&task.meta, TASK_FIELDS.fields(), None, None)))
    }

    fn task_unblock(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let all = a.flag("all")?;
        let on = a.list_or_empty("on")?;
        if on.is_empty() && !all {
            return Err(ShardsError::Validation(
                "pass on with task ids, or all".to_string(),
            ));
        }
        let (task, _warnings) = deps::unblock(ctx.cfg()?, &a.req_str("task_id")?, &on, all)?;
        Ok(object(entry(&task.meta, TASK_FIELDS.fields(), None, None)))
    }

    fn task_next(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let claim = a.flag("claim")?;
        let filter = Filter {
            tags: a.list("tags")?,
            any_tag: false,
            owner: None,
            mine: a.flag("mine")?,
            me: cfg.agent().map(str::to_string),
            cutoff: None,
            stale_cutoff: None,
            sort: SortKey::Priority,
            limit: None,
            extra: Vec::new(),
        }
        .with_extra("project", a.str("project")?.as_deref());
        let claimer = if claim {
            Some(ctx.actor().map(str::to_string).ok_or_else(|| {
                ShardsError::Validation(
                    "no agent identity: set [core].agent or pass --owner".to_string(),
                )
            })?)
        } else {
            None
        };
        let strict = a.flag("strict")? || cfg.tasks.strict;
        let session = if claim {
            self.claim_identity(a, true)?
        } else {
            None
        };
        let picked = deps::next_confirmed(
            cfg,
            &filter,
            claim,
            strict,
            claimer.as_deref(),
            session.as_ref(),
        )?;
        let Some((view, tentative)) = picked else {
            return Err(ShardsError::Empty(tasks::NO_READY_TASK.to_string()));
        };
        let mut payload = entry(
            &view.item.meta,
            TASK_FIELDS.fields(),
            None,
            Some(&view.path),
        );
        if tentative {
            mark_tentative(&mut payload);
        }
        Ok(object(payload))
    }

    // -----------------------------------------------------------------------------------
    // memories
    // -----------------------------------------------------------------------------------

    fn memory_new(&self, a: &Args) -> Result<Outcome> {
        let owner = a.str("owner")?;
        let ctx = self.ctx(owner.clone())?;
        let cfg = ctx.cfg()?;
        let title = a.req_str("title")?;
        let duplicate = memories::find_duplicate_title(cfg, &title);
        let expires = match a.str("expires")? {
            Some(value) => Some(memories::parse_expires(&value)?),
            None => None,
        };
        let (memory, mut warnings) = memories::create_with_warnings(
            cfg,
            &title,
            NewMemory {
                kind: a.str_or("kind", "fact")?,
                scope: a.str_or("scope", "shared")?,
                importance: a.int("importance")?,
                source: a.str("source")?,
                project: a.str("project")?,
                expires,
                supersedes: a.str("supersedes")?,
                tags: a.list_or_empty("tags")?,
                owner,
                body: a.str_or("body", "")?,
            },
        )?;
        let mut all = duplicate_warning(duplicate.as_deref());
        all.append(&mut warnings);
        Ok(object(with_warnings(
            entry(&memory.meta, MEMORY_FIELDS.fields(), None, None),
            all,
        )))
    }

    fn memory_append(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let opts = AppendOpts {
            section: a.str("section")?,
            timestamp: a.flag("timestamp")?,
            actor: ctx.actor().map(str::to_string),
        };
        let memory =
            memories::append(ctx.cfg()?, &a.req_str("target")?, &a.req_str("text")?, opts)?;
        Ok(object(entry(
            &memory.meta,
            MEMORY_FIELDS.fields(),
            None,
            None,
        )))
    }

    fn memory_update(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        // `none` clears the expiry; anything else parses as a duration or an ISO datetime.
        let expires = match a.str("expires")? {
            None => None,
            Some(value) if value.eq_ignore_ascii_case(memories::EXPIRES_NONE) => Some(None),
            Some(value) => Some(Some(memories::parse_expires(&value)?)),
        };
        let memory = memories::update(
            ctx.cfg()?,
            &a.req_str("target")?,
            UpdateMemory {
                tags: a.str("tags")?,
                title: a.str("title")?,
                kind: a.str("kind")?,
                scope: a.str("scope")?,
                importance: a.int("importance")?,
                source: a.str("source")?,
                project: a.str("project")?,
                expires,
                owner: a.str("owner")?,
            },
        )?;
        Ok(object(entry(
            &memory.meta,
            MEMORY_FIELDS.fields(),
            None,
            None,
        )))
    }

    fn memory_supersede(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let memory = memories::supersede(ctx.cfg()?, &a.req_str("target")?, &a.req_str("by")?)?;
        Ok(object(entry(
            &memory.meta,
            MEMORY_FIELDS.fields(),
            None,
            None,
        )))
    }

    fn memory_forget(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let target = a.req_str("target")?;
        if cfg.spaces.principal().is_some() {
            let id = memories::forget_remote(cfg, &target)?;
            return Ok(object(serde_json::json!({"id": id, "deleted": true})));
        }
        let (removed, placed) = memories::forget(cfg, &target)?;
        // One delete payload for the CLI and MCP both: `{id, deleted, trash}`.
        Ok(object(crate::render::deleted_payload(&removed, &placed)))
    }

    fn memory_get(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let view = memories::get(ctx.cfg()?, &a.req_str("target")?)?;
        Ok(object(entry(
            &view.item.meta,
            MEMORY_FIELDS.fields(),
            Some(&view.body),
            Some(&view.path),
        )))
    }

    fn memory_list(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let filter = Filter {
            tags: a.list("tags")?,
            any_tag: a.flag("any_tag")?,
            owner: a.str("owner")?,
            mine: a.flag("mine")?,
            me: cfg.agent().map(str::to_string),
            cutoff: cutoff(a, "since")?,
            stale_cutoff: None,
            sort: SortKey::parse(&a.str_or("sort", "updated")?, &MEMORY_SORTS)?,
            limit: Some(a.int_or("limit", 20)?),
            extra: Vec::new(),
        };
        let opts = ListMemoryOpts {
            kind: a.str("kind")?,
            scope: a.str("scope")?,
            min_importance: a.int("min_importance")?,
            include_expired: a.flag("include_expired")?,
            include_superseded: a.flag("include_superseded")?,
        };
        let views = memories::list(cfg, &filter, &opts)?;
        Ok(rows(
            views
                .iter()
                .map(|v| entry(&v.item.meta, MEMORY_FIELDS.fields(), None, Some(&v.path)))
                .collect(),
        ))
    }

    fn memory_recall(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let meta_only = a.flag("meta_only")?;
        let full = a.flag("full")?;
        let filter = Filter {
            tags: a.list("tags")?,
            any_tag: false,
            owner: a.str("owner")?,
            mine: a.flag("mine")?,
            me: cfg.agent().map(str::to_string),
            cutoff: None,
            stale_cutoff: None,
            sort: SortKey::Updated,
            limit: None,
            extra: Vec::new(),
        }
        .with_extra("kind", a.str("kind")?.as_deref());
        let opts = RecallOpts {
            limit: a.int_or("limit", 10)?,
            threshold: a.num("threshold")?,
            decay: !a.flag("no_decay")?,
            include_expired: a.flag("include_expired")?,
            min_importance: a.int("min_importance")?,
            // `project` scopes recall to one project's memories; `memories::recall` resolves
            // the seed before any search I/O, matching the CLI's own gate.
            project: a.str("project")?,
            meta_only,
            full,
        };
        let hits = memories::recall(cfg, &a.req_str("query")?, &filter, &opts)?;
        let space_key = search::emit_space_key(cfg, &[Space::Memories], false);
        Ok(rows(
            hits.iter()
                .map(|h| crate::render::hit(h, meta_only, full, space_key.then_some(h.space)))
                .collect(),
        ))
    }

    // -----------------------------------------------------------------------------------
    // scratch
    // -----------------------------------------------------------------------------------

    fn scratch_agent(&self, ctx: &Ctx, a: &Args) -> Result<String> {
        if let Some(agent) = a.str("agent")? {
            return Ok(agent);
        }
        ctx.actor().map(str::to_string).ok_or_else(|| {
            ShardsError::Validation("no agent identity: pass agent or set [core].agent".to_string())
        })
    }

    fn scratch_set(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let agent = self.scratch_agent(&ctx, a)?;
        let scratch =
            scratch_domain::set(ctx.cfg()?, &agent, &a.req_str("name")?, &a.req_str("body")?)?;
        Ok(object(entry(
            &scratch.meta,
            SCRATCH_FIELDS.fields(),
            None,
            None,
        )))
    }

    fn scratch_append(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let agent = self.scratch_agent(&ctx, a)?;
        let opts = AppendOpts {
            section: a.str("section")?,
            timestamp: a.flag("timestamp")?,
            actor: ctx.actor().map(str::to_string),
        };
        let scratch = scratch_domain::append(
            ctx.cfg()?,
            &agent,
            &a.req_str("name")?,
            &a.req_str("text")?,
            opts,
        )?;
        Ok(object(entry(
            &scratch.meta,
            SCRATCH_FIELDS.fields(),
            None,
            None,
        )))
    }

    fn scratch_get(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let agent = self.scratch_agent(&ctx, a)?;
        let view = scratch_domain::get(ctx.cfg()?, &agent, &a.req_str("name")?)?;
        Ok(object(entry(
            &view.item.meta,
            SCRATCH_FIELDS.fields(),
            Some(&view.body),
            Some(&view.path),
        )))
    }

    fn scratch_list(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let all = a.flag("all_agents")?;
        let agent = if all {
            None
        } else {
            Some(self.scratch_agent(&ctx, a)?)
        };
        let filter = Filter {
            cutoff: cutoff(a, "since")?,
            ..Filter::unbounded()
        };
        let views = scratch_domain::list(ctx.cfg()?, agent.as_deref(), all, &filter)?;
        Ok(rows(
            views
                .iter()
                .map(|v| entry(&v.item.meta, SCRATCH_FIELDS.fields(), None, Some(&v.path)))
                .collect(),
        ))
    }

    // -----------------------------------------------------------------------------------
    // assets
    // -----------------------------------------------------------------------------------

    fn asset_get(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let view = assets::get(ctx.cfg()?, &a.req_str("asset_id")?)?;
        Ok(object(entry(
            &view.item.meta,
            ASSET_FIELDS.fields(),
            Some(&view.body),
            Some(&view.path),
        )))
    }

    fn asset_list(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let filter = Filter {
            tags: a.list("tags")?,
            any_tag: a.flag("any_tag")?,
            owner: a.str("owner")?,
            mine: a.flag("mine")?,
            me: cfg.agent().map(str::to_string),
            cutoff: cutoff(a, "since")?,
            stale_cutoff: None,
            sort: SortKey::parse(&a.str_or("sort", "updated")?, &ASSET_SORTS)?,
            limit: Some(a.int_or("limit", 20)?),
            extra: Vec::new(),
        };
        let views = assets::list(cfg, &filter, a.str("media_type")?.as_deref())?;
        Ok(rows(
            views
                .iter()
                .map(|v| entry(&v.item.meta, ASSET_FIELDS.fields(), None, Some(&v.path)))
                .collect(),
        ))
    }

    fn asset_attach(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let sidecar = assets::attach(
            ctx.cfg()?,
            &a.req_str("asset_id")?,
            &a.req_str("target")?,
            a.str("section")?.as_deref(),
        )?;
        Ok(object(entry(
            &sidecar.meta,
            ASSET_FIELDS.fields(),
            None,
            None,
        )))
    }

    // -----------------------------------------------------------------------------------
    // search and the lenses
    // -----------------------------------------------------------------------------------

    fn search(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let engine = match a.str("engine")? {
            Some(value) => Engine::parse(&value)?,
            None => Engine::Auto,
        };
        let requested = a.list("spaces")?;
        let csv = requested.as_ref().map(|s| s.join(","));
        let spaces = match (csv.as_deref(), profile_spaces(self.profile)) {
            (None, Some(spaces)) => spaces
                .iter()
                .copied()
                .filter(|space| cfg.spaces.enabled(*space))
                .collect(),
            _ => search::resolve_spaces(cfg, csv.as_deref())?,
        };
        let meta_only = a.flag("meta_only")?;
        let full = a.flag("full")?;
        let filter = SearchFilter {
            spaces: spaces.clone(),
            type_filter: a.str("type_filter")?,
            tags: a.list_or_empty("tags")?,
            owner: a.str("owner")?,
            status: match a.str("status")? {
                Some(value) => crate::domain::tasks::parse_status_csv(&value)?,
                None => None,
            },
            kind: a.str("kind")?,
            // `project` scopes hits to one envelope; `search::query`/`tag_pull` resolve the
            // seed before any engine work, so a bad one is exit 3 rather than an empty page.
            project: a.str("project")?,
            limit: a.int_or("limit", 10)?,
            threshold: search::resolve_effective_threshold(a.num("threshold")?, cfg),
            engine,
            // MCP has no stderr an agent reads; the per-hit `mode` key is that channel.
            quiet: true,
        };
        let (mut hits, mode) = match a.str("query")? {
            None => (
                search::tag_pull_with_bodies(cfg, &filter, full && !meta_only)?,
                None,
            ),
            Some(query) => {
                let (hits, mode) =
                    search::query_with_bodies(cfg, &query, &filter, full && !meta_only)?;
                (hits, Some(mode))
            }
        };
        if full
            && !meta_only
            && cfg.spaces.principal().is_none()
            && !cfg.spaces.profile_restricted()
        {
            search::fill_full_bodies(&mut hits);
        }
        let space_key = search::emit_space_key(cfg, &spaces, requested.is_some());
        let payload: Vec<Json> = hits
            .iter()
            .map(|h| {
                let mut value =
                    crate::render::hit(h, meta_only, full, space_key.then_some(h.space));
                // `mode` is observed from the branch that answered, never predicted, and it
                // is appended after every other key.
                if let (Some(mode), Some(map)) = (mode, value.as_object_mut()) {
                    map.insert("mode".to_string(), Json::String(mode.name().to_string()));
                }
                value
            })
            .collect();
        Ok(rows(payload))
    }

    fn guide(&self, a: &Args) -> Result<Outcome> {
        let client = self.client_name.lock().ok().and_then(|slot| slot.clone());
        guide_outcome(a.raw, client.as_deref())
    }

    fn health(&self) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        Ok(object(search::health(ctx.cfg()?)))
    }

    fn recent_activity(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let values = activity::recent_activity_in(
            ctx.cfg()?,
            a.str("since")?.as_deref(),
            a.str("owner")?.as_deref(),
            a.flag("mine")?,
            a.int_or("limit", SESSION_ACTIVITY_LIMIT)?,
            profile_spaces(self.profile).unwrap_or(&activity::DEFAULT_SPACES),
        )?;
        Ok(rows(values))
    }

    fn build_context(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let query = GraphQuery::parse(a.raw, false)?;
        let values = context::build_context_in(
            ctx.cfg()?,
            &query.seed_id,
            query.depth,
            profile_spaces(self.profile).unwrap_or(&context::DEFAULT_SPACES),
        )?;
        Ok(rows(values))
    }

    fn graph(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let query = GraphQuery::parse(a.raw, true)?;
        let result = context::graph_query_in(
            ctx.cfg()?,
            &query.seed_id,
            query.depth,
            &query.direction,
            profile_spaces(self.profile).unwrap_or(&context::DEFAULT_SPACES),
        )?;
        Ok(object(result.to_json()))
    }

    fn project(&self, a: &Args) -> Result<Outcome> {
        let ctx = self.ctx(None)?;
        let cfg = ctx.cfg()?;
        let project_id = a.req_str("project_id")?;
        if self.profile == ToolProfile::Knowledge {
            let mut view = lenses::project_view_in(cfg, &project_id, &[Space::Notes])?;
            if let Some(fields) = view.as_object_mut() {
                fields.remove("tasks");
                fields.remove("memories");
            }
            return Ok(object(view));
        }
        Ok(object(lenses::project_view(cfg, &project_id)?))
    }

    fn session_start(&self, a: &Args) -> Result<Outcome> {
        let owner = a.str("owner")?;
        let ctx = self.ctx(owner.clone())?;
        // The effective identity substitutes for the caller's own across every source.
        let cfg = ctx.cfg()?.with_agent(owner.as_deref());
        let me = cfg.agent().map(str::to_string);
        let team = a.flag("team")?;
        let meta_only = a.flag("meta_only")?;

        let task_filter = Filter {
            mine: true,
            me: me.clone(),
            limit: None,
            ..Filter::default()
        };
        let available = |space| {
            cfg.spaces.enabled(space)
                && cfg
                    .spaces
                    .principal()
                    .is_none_or(|principal| principal.allows(space, false))
        };
        let task_views = if available(Space::Tasks) {
            tasks::list(&cfg, &task_filter, Availability::Any)?
        } else {
            Vec::new()
        };
        let note_views = match &me {
            Some(agent) if available(Space::Notes) => notes::list(
                &cfg,
                &Filter {
                    owner: Some(agent.clone()),
                    me: me.clone(),
                    limit: None,
                    ..Filter::default()
                },
                false,
            )?,
            _ => Vec::new(),
        };
        let mentions = lenses::session_mentions(
            &cfg,
            &task_views,
            &note_views,
            me.as_deref(),
            lenses::SESSION_SINCE,
        );
        let memories = if a.flag("no_memories")? || !available(Space::Memories) {
            Vec::new()
        } else {
            memories::session_picks(&cfg, me.as_deref(), SESSION_MEMORY_CAP)
        };
        let activity = activity::recent_activity(
            &cfg,
            Some(lenses::SESSION_SINCE),
            None,
            !team,
            SESSION_ACTIVITY_LIMIT,
        )?;
        let budget = usize::try_from(a.int_or("budget", 0)?).unwrap_or(0);
        Ok(rows(lenses::session_start_entries(
            &cfg,
            &task_views,
            mentions,
            memories,
            activity,
            meta_only,
            budget,
        )))
    }
}

// ---------------------------------------------------------------------------------------
// shared helpers
// ---------------------------------------------------------------------------------------

fn profile_spaces(profile: ToolProfile) -> Option<&'static [Space]> {
    match profile {
        ToolProfile::Tasks => Some(&[Space::Tasks]),
        ToolProfile::Knowledge => Some(&[Space::Notes, Space::Assets]),
        _ => None,
    }
}

fn cutoff(a: &Args, key: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
    match a.str(key)? {
        Some(value) => Ok(Some(crate::timefmt::parse_since(&value)?)),
        None => Ok(None),
    }
}

fn strings(values: &[String]) -> Json {
    Json::Array(values.iter().map(|v| Json::String(v.clone())).collect())
}

/// A path rendered vault-relative when possible, absolute otherwise — the `note adopt`
/// CLI's own address form, so both surfaces emit identical rows.
fn vault_rel(cfg: &crate::config::Config, path: &Path) -> String {
    path.strip_prefix(cfg.vault())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

fn duplicate_warning(existing: Option<&str>) -> Vec<String> {
    match existing {
        Some(id) => vec![format!("duplicate title, also used by {id}")],
        None => Vec::new(),
    }
}

/// The claim stands, but the hub has not confirmed it.
fn mark_tentative(payload: &mut Json) {
    if let Some(map) = payload.as_object_mut() {
        map.insert("claim".to_string(), Json::String("tentative".to_string()));
    }
}

/// Append the `warnings` array a creation tool always carries, empty or not.
fn with_warnings(payload: Json, warnings: Vec<String>) -> Json {
    let mut map = match payload {
        Json::Object(map) => map,
        other => {
            let mut map = Map::new();
            map.insert("value".to_string(), other);
            map
        }
    };
    map.insert(
        "warnings".to_string(),
        Json::Array(warnings.into_iter().map(Json::String).collect()),
    );
    Json::Object(map)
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

    #[test]
    fn scoped_profiles_filter_search_context_session_and_project_data() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = crate::config::test_support::config_for(tmp.path());
        let write = |path: &str, text: &str| {
            let path = tmp.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("evidence.txt", "evidence");
        let asset = assets::add(&cfg, &tmp.path().join("evidence.txt"), Default::default())
            .unwrap()
            .asset;
        let project_links = format!("related: [t-only, {}]\n", asset.id);
        let records = [
            (
                "tasks/open/t-only.md",
                "t-only",
                "task",
                "project: n-project\nrelated: [n-project]\n",
            ),
            (
                "notes/n-project.md",
                "n-project",
                "project",
                project_links.as_str(),
            ),
            (
                "notes/n-member.md",
                "n-member",
                "note",
                "related: [n-project]\n",
            ),
        ];
        for (file, id, kind, extra) in records {
            write(file, &format!("---\nid: {id}\ntype: {kind}\ntitle: {id}\nowner: test-agent\ncreated: 2026-01-02\nupdated: 2026-01-02\n{extra}---\n\nbody\n"));
        }

        let tasks = Server::for_daemon_request(cfg.clone(), ToolProfile::Tasks, None);
        let task_search = tasks
            .call("shards_search", &serde_json::json!({"full": true}))
            .unwrap()
            .value;
        assert!(task_search.to_string().contains("t-only"));
        assert!(!task_search.to_string().contains("n-project"));
        assert!(tasks
            .call("shards_search", &serde_json::json!({"spaces": ["notes"]}))
            .is_err());
        let warm_start = tasks
            .call("shards_session_start", &serde_json::json!({}))
            .unwrap()
            .value;
        assert!(warm_start.to_string().contains("t-only"));
        assert!(!warm_start.to_string().contains("n-project"));
        assert!(tasks
            .call("shards_graph", &serde_json::json!({"seed_id": "n-project"}))
            .is_err());

        let knowledge = Server::for_daemon_request(cfg, ToolProfile::Knowledge, None);
        let note_search = knowledge
            .call("shards_search", &serde_json::json!({}))
            .unwrap()
            .value;
        assert!(note_search.to_string().contains("n-project"));
        assert!(!note_search.to_string().contains("t-only"));
        let project = knowledge
            .call(
                "shards_project",
                &serde_json::json!({"project_id": "n-project"}),
            )
            .unwrap()
            .value;
        assert!(project.to_string().contains("n-member"));
        assert!(!project.to_string().contains("t-only"));
        let graph = knowledge
            .call(
                "shards_graph",
                &serde_json::json!({"seed_id":"n-project", "direction":"both"}),
            )
            .unwrap()
            .value;
        assert!(graph.to_string().contains("n-member"));
        assert!(graph.to_string().contains(&asset.id));
        assert!(!graph.to_string().contains("t-only"));
        let activity = knowledge
            .call("shards_recent_activity", &serde_json::json!({}))
            .unwrap()
            .value;
        assert!(activity.to_string().contains(&asset.id));
        assert!(!activity.to_string().contains("t-only"));
    }

    fn args(value: Json) -> Json {
        value
    }

    #[test]
    fn a_missing_required_argument_is_a_validation_error() {
        let raw = args(serde_json::json!({}));
        let a = Args::new(&raw);
        let err = a.req_str("id").unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "missing required parameter: 'id'");
    }

    #[test]
    fn null_reads_as_absent() {
        let raw = args(serde_json::json!({"owner": null, "mine": null, "limit": null}));
        let a = Args::new(&raw);
        assert_eq!(a.str("owner").unwrap(), None);
        assert!(!a.flag("mine").unwrap());
        assert_eq!(a.int_or("limit", 20).unwrap(), 20);
    }

    #[test]
    fn wrong_types_are_rejected_by_name() {
        let raw = args(serde_json::json!({"tags": "a,b", "limit": "9", "mine": 1}));
        let a = Args::new(&raw);
        assert_eq!(
            a.list("tags").unwrap_err().to_string(),
            "parameter 'tags' must be an array of strings"
        );
        assert_eq!(
            a.int("limit").unwrap_err().to_string(),
            "parameter 'limit' must be an integer"
        );
        assert_eq!(
            a.flag("mine").unwrap_err().to_string(),
            "parameter 'mine' must be a boolean"
        );
    }

    #[test]
    fn a_list_of_non_strings_is_rejected() {
        let raw = args(serde_json::json!({"on": [1, 2]}));
        let a = Args::new(&raw);
        assert!(a.req_list("on").is_err());
        let raw = args(serde_json::json!({"on": []}));
        let a = Args::new(&raw);
        assert!(a.req_list("on").is_err());
    }

    #[test]
    fn warnings_are_always_present_and_last() {
        let payload = with_warnings(serde_json::json!({"id": "n-A"}), Vec::new());
        assert_eq!(payload["warnings"], serde_json::json!([]));
        let keys: Vec<&String> = payload.as_object().unwrap().keys().collect();
        assert_eq!(keys.last().map(|k| k.as_str()), Some("warnings"));
        let payload = with_warnings(
            serde_json::json!({"id": "n-A"}),
            duplicate_warning(Some("n-B")),
        );
        assert_eq!(
            payload["warnings"],
            serde_json::json!(["duplicate title, also used by n-B"])
        );
    }

    #[test]
    fn an_unknown_tool_is_a_validation_error() {
        let server = Server::new(Some(PathBuf::from("/definitely/not/here.toml")), None);
        let err = server
            .call("shards_note_delete", &serde_json::json!({}))
            .unwrap_err();
        assert_eq!(err.kind(), "validation");
        assert_eq!(err.to_string(), "unknown tool: 'shards_note_delete'");
    }

    #[test]
    fn a_missing_config_is_reported_per_call_not_at_startup() {
        let server = Server::new(Some(PathBuf::from("/definitely/not/here.toml")), None);
        assert!(server.instructions().contains("shards init"));
        for name in crate::mcp::TOOL_NAMES {
            if name == "shards_guide" {
                // The guide reads no vault, so it answers without a config.
                assert!(server.call(name, &serde_json::json!({})).is_ok());
                continue;
            }
            let err = server.call(name, &serde_json::json!({})).unwrap_err();
            assert_eq!(err.kind(), "config_missing", "{name}");
            assert_eq!(err.code(), 2);
        }
    }
}
