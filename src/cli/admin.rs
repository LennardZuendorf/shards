//! `init`, `status`, `reindex`, `config`, `completions` and local daemon management.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json};

use crate::cli::out;
use crate::cli::{CompletionsArgs, ConfigSub, DaemonSub, InitArgs, ReindexArgs, StatusArgs};
use crate::config::{self, Config, InitOptions};
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};
use crate::spaces::{expand_user, Space};
use crate::timefmt::Zone;

/// The notice `status` prints when the config still carries a `[daemon]` table.
pub const DAEMON_TABLE_NOTICE: &str =
    "config: legacy [daemon] settings are ignored; see 'shards daemon --help'";
/// The notice `reindex` prints when `indexed` is missing or fails.
pub const REINDEX_NOTICE: &str = "search index unavailable (indexed binary missing or failed)";
/// The notice `reindex --space` prints: the flag still parses but no longer narrows anything.
pub const REINDEX_SPACE_NOTICE: &str =
    "reindex: the indexed collection is vault-wide; --space no longer narrows it";

/// `~/.shards/vault` — what `init` writes when `--path` is absent.
fn default_vault_path() -> PathBuf {
    config::home_path("vault")
}

/// Trimmed CSV, empties dropped, duplicates dropped — the one CSV split every flag uses.
fn parse_csv(value: Option<&str>) -> Vec<String> {
    crate::domain::select::parse_csv(value.unwrap_or(""))
}

// --------------------------------------------------------------------------------------------
// init
// --------------------------------------------------------------------------------------------

/// `shards init` — write the config file and create `vault_path`.
pub fn init(ctx: &mut Ctx, args: InitArgs) -> Result<()> {
    let cfg_path = config::resolve_config_path(ctx.g.config.as_deref());
    // Refuse first: on this branch the file is never opened for writing.
    if cfg_path.is_file() && !args.force {
        return Err(ShardsError::Validation(format!(
            "config already exists at {} — pass --force to overwrite",
            cfg_path.display()
        )));
    }
    // Validate `--engine` before touching the filesystem.
    crate::search::Engine::parse(&args.engine)?;

    let vault_path = match args.path.as_deref() {
        Some(raw) => expand_user(raw),
        None => default_vault_path(),
    };
    let agent = args
        .agent
        .filter(|a| !a.is_empty())
        .or_else(|| config::env_var(config::ENV_AGENT))
        .unwrap_or_else(|| "agent".to_string());

    let opts = InitOptions {
        vault_path: vault_path.clone(),
        agent: agent.clone(),
        collections: parse_csv(args.collections.as_deref()),
        search_collection: args.search_collection.filter(|c| !c.is_empty()),
        hybrid: !args.no_hybrid,
        threshold: args.threshold,
        engine: args.engine,
        spaces: !args.no_spaces,
        obsidian: args.obsidian,
    };

    let first_time = !cfg_path.is_file();
    std::fs::create_dir_all(&vault_path)?;
    crate::storage::atomic_write(&cfg_path, &config::render_config_toml(&opts))?;

    // Class L with a twist: `--json` wins, `--quiet` prints nothing at all.
    if ctx.g.json {
        let mut payload = Map::new();
        payload.insert(
            "path".to_string(),
            Json::String(cfg_path.display().to_string()),
        );
        payload.insert(
            "vault_path".to_string(),
            Json::String(vault_path.display().to_string()),
        );
        payload.insert("agent".to_string(), Json::String(agent));
        out::line(out::json_line(&Json::Object(payload)).trim_end());
    } else if !ctx.g.quiet {
        if let Some(style) = ctx.mark().filter(|_| first_time) {
            for row in super::mark::lines(super::mark::LARGE, style) {
                out::line(row.trim_end());
            }
            out::line("");
        }
        out::line(&format!("wrote config to {}", cfg_path.display()));
    }
    Ok(())
}

// --------------------------------------------------------------------------------------------
// status
// --------------------------------------------------------------------------------------------

/// Whether the raw config file still declares a `[daemon]` table.
fn config_has_daemon_table(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    text.parse::<toml::Table>()
        .map(|t| t.contains_key("daemon"))
        .unwrap_or(false)
}

fn as_i64(value: Option<&Json>) -> Option<i64> {
    value.and_then(Json::as_i64)
}

fn scalar_text(value: &Json) -> String {
    match value {
        Json::String(s) => s.clone(),
        Json::Null => String::new(),
        Json::Array(items) => items
            .iter()
            .map(scalar_text)
            .collect::<Vec<String>>()
            .join(", "),
        other => other.to_string(),
    }
}

/// `label: k=v k=v` over the keys that are present; `None` when none of them are.
fn count_line(label: &str, value: &Json, keys: &[&str]) -> Option<String> {
    let obj = value.as_object()?;
    let parts: Vec<String> = keys
        .iter()
        .filter_map(|k| {
            obj.get(*k).map(|v| {
                let text = match v {
                    Json::Array(items) => items.len().to_string(),
                    other => scalar_text(other),
                };
                format!("{k}={text}")
            })
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(format!("{label}: {}", parts.join(" ")))
}

fn liveness_line(label: &str, value: &Json) -> String {
    let running = value
        .get("running")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let pid = as_i64(value.get("pid"));
    match (running, pid) {
        (true, Some(pid)) => format!("{label}: running (pid {pid})"),
        (true, None) => format!("{label}: running"),
        _ => format!("{label}: stopped"),
    }
}

/// The human `status` block: one line per group the payload actually carries.
pub fn status_block(report: &Json) -> String {
    let mut lines: Vec<String> = Vec::new();
    let Some(obj) = report.as_object() else {
        return String::new();
    };

    if let Some(vault) = obj.get("vault") {
        let path = vault.get("path").and_then(Json::as_str).unwrap_or("");
        let exists = vault.get("exists").and_then(Json::as_bool).unwrap_or(true);
        let suffix = if exists { "" } else { " (does not exist)" };
        lines.push(format!("vault: {path}{suffix}"));
    }
    if let Some(notes) = obj.get("notes") {
        lines.push(format!("notes: {} (shards-native)", scalar_text(notes)));
    }
    if let Some(count) = obj.get("notes_foreign").and_then(Json::as_u64) {
        if count > 0 {
            lines.push(format!(
                "foreign markdown: {count} (visible to search, not to lenses)"
            ));
        }
    }
    if let Some(line) = obj
        .get("tasks")
        .and_then(|t| count_line("tasks", t, &crate::model::task::TASK_STATUSES))
    {
        lines.push(line);
    }
    if let Some(freshness) = obj.get("freshness") {
        let age = freshness.get("age_seconds").and_then(Json::as_f64);
        lines.push(match age {
            Some(age) => format!("freshness: {age:.1}s ago"),
            None => {
                let foreign = obj.get("notes_foreign").and_then(Json::as_u64).unwrap_or(0);
                if foreign > 0 {
                    format!("freshness: (no shards-native files; {foreign} foreign markdown)")
                } else {
                    "freshness: (no vault files)".to_string()
                }
            }
        });
    }
    if let Some(dangling) = obj.get("dangling_links") {
        let listed: Vec<String> = dangling
            .as_array()
            .map(|items| items.iter().map(scalar_text).collect())
            .unwrap_or_default();
        let total = as_i64(obj.get("dangling_links_total"))
            .unwrap_or_else(|| i64::try_from(listed.len()).unwrap_or(i64::MAX));
        let detail = if listed.is_empty() {
            String::new()
        } else {
            format!(" ({})", listed.join(", "))
        };
        lines.push(format!("dangling links: {total}{detail}"));
    }
    if let Some(locks) = obj.get("stale_locks") {
        let count = locks.as_array().map_or(0, Vec::len);
        lines.push(format!("stale locks: {count}"));
    }
    // Only when there is something to see: a healthy fleet's block stays byte-identical, and
    // the line that appears is the one that names the work a peer may take over.
    if let Some(claims) = obj.get("stale_claims").and_then(Json::as_array) {
        if !claims.is_empty() {
            let listed: Vec<String> = claims.iter().map(scalar_text).collect();
            lines.push(format!(
                "stale claims: {} ({}; takeover with task claim --takeover)",
                listed.len(),
                listed.join(", ")
            ));
        }
    }
    // Only when the vault actually has one: a healthy vault's block stays byte-identical and
    // the line names both files, because the operator has to choose which copy is the keeper.
    if let Some(duplicates) = obj.get("duplicate_ids").and_then(Json::as_array) {
        if !duplicates.is_empty() {
            let listed: Vec<String> = duplicates
                .iter()
                .map(|entry| {
                    let id = entry.get("id").and_then(Json::as_str).unwrap_or("");
                    let paths = entry
                        .get("paths")
                        .and_then(Json::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(Json::as_str)
                                .collect::<Vec<_>>()
                                .join(" + ")
                        })
                        .unwrap_or_default();
                    format!("{id} ({paths})")
                })
                .collect();
            lines.push(format!(
                "duplicate ids: {} ({}; keep one copy)",
                listed.len(),
                listed.join("; ")
            ));
        }
    }
    if let Some(daemon) = obj.get("daemon") {
        lines.push(liveness_line("daemon", daemon));
    }
    if let Some(agents) = obj.get("agents").and_then(Json::as_object) {
        if agents.is_empty() {
            lines.push("agents: (none)".to_string());
        } else {
            lines.push("agents:".to_string());
            let mut names: Vec<&String> = agents.keys().collect();
            names.sort();
            for name in names {
                let row = agents.get(name).cloned().unwrap_or(Json::Null);
                let open = as_i64(row.get("owns_open")).unwrap_or(0);
                let claimed = as_i64(row.get("claimed")).unwrap_or(0);
                let stale = as_i64(row.get("stale_claims")).unwrap_or(0);
                let mut line = format!("  {name}: open={open} claimed={claimed} stale={stale}");
                // Note counts ride at the end of the row, and only when nonzero: an agent
                // that owns or claims no note renders exactly as it did before the census
                // widened (the `notes_foreign` shape rule).
                let notes_owned = as_i64(row.get("notes_owned")).unwrap_or(0);
                let notes_claimed = as_i64(row.get("notes_claimed")).unwrap_or(0);
                if notes_owned > 0 || notes_claimed > 0 {
                    line.push_str(&format!(
                        " notes_owned={notes_owned} notes_claimed={notes_claimed}"
                    ));
                }
                lines.push(line);
            }
        }
    }
    for (key, fields) in [
        ("memories", &["total", "expired", "superseded"][..]),
        ("scratch", &["files", "agents"][..]),
        ("assets", &["count", "bytes", "orphan_blobs"][..]),
        (
            "deps",
            &["blocked", "ready", "cycles", "dangling_blockers"][..],
        ),
    ] {
        if let Some(line) = obj.get(key).and_then(|v| count_line(key, v, fields)) {
            lines.push(line);
        }
    }
    if let Some(spaces) = obj.get("spaces").and_then(Json::as_object) {
        lines.push("spaces:".to_string());
        for (name, value) in spaces {
            let path = value.get("path").and_then(Json::as_str).unwrap_or("");
            let exists = value.get("exists").and_then(Json::as_bool).unwrap_or(true);
            let suffix = if exists { "" } else { " (does not exist)" };
            lines.push(format!("  {name}: {path}{suffix}"));
        }
    }
    if let Some(watcher) = obj.get("watcher") {
        lines.push(liveness_line("watcher", watcher));
    }
    lines.join("\n")
}

/// `shards status` — the read-only vault report. Exit 0 even with a missing vault.
pub fn status(ctx: &mut Ctx, _args: StatusArgs) -> Result<()> {
    let cfg_path = config::resolve_config_path(ctx.g.config.as_deref());
    let cfg = ctx.cfg()?;
    let report = crate::domain::lenses::status_report(cfg);
    if config_has_daemon_table(&cfg_path) {
        out::notice(ctx, DAEMON_TABLE_NOTICE);
    }
    out::detail(ctx, report, super::presentation::DetailFormat::Status);
    Ok(())
}

// --------------------------------------------------------------------------------------------
// reindex
// --------------------------------------------------------------------------------------------

/// Parse a `--space` CSV into space roots, rejecting unknown names.
fn space_roots(cfg: &Config, csv: Option<&str>) -> Result<Vec<PathBuf>> {
    let names = parse_csv(csv);
    if names.is_empty() {
        return Ok(vec![cfg.vault().to_path_buf()]);
    }
    let mut roots: Vec<PathBuf> = Vec::new();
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

/// `shards reindex` — hand the vault to `indexed`. Always exit 0.
///
/// `--space` is still parsed and validated, but the collection is vault-wide (one base path),
/// so it no longer narrows what is indexed; `search --space` filters at query time instead.
pub fn reindex(ctx: &mut Ctx, args: ReindexArgs) -> Result<()> {
    let cfg = ctx.cfg()?;
    space_roots(cfg, args.space.as_deref())?;
    // No collection configured: a silent no-op, not even a notice.
    if cfg.search.collection.is_none() {
        return Ok(());
    }
    if args.space.is_some() {
        out::notice(ctx, REINDEX_SPACE_NOTICE);
    }
    // `search::reindex` is infallible by design, so `.is_err()` was statically false and
    // this notice never fired: an operator got no signal at all that the rebuild failed.
    // Read the outcome the rebuild actually produced.
    if crate::search::reindex_status(cfg).degraded() {
        out::notice(ctx, REINDEX_NOTICE);
    }
    Ok(())
}

// --------------------------------------------------------------------------------------------
// config
// --------------------------------------------------------------------------------------------

fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn toml_scalar(value: &Json) -> Option<String> {
    match value {
        Json::Null | Json::Object(_) => None,
        Json::String(s) => Some(toml_string(s)),
        Json::Bool(b) => Some(b.to_string()),
        Json::Number(n) => Some(n.to_string()),
        Json::Array(items) => {
            let rendered: Vec<String> = items.iter().filter_map(toml_scalar).collect();
            Some(format!("[{}]", rendered.join(", ")))
        }
    }
}

/// Render the effective-config object as TOML: bare keys first, then one table per object.
pub fn render_effective_toml(value: &Json) -> String {
    let mut lines: Vec<String> = Vec::new();
    let Some(obj) = value.as_object() else {
        return String::new();
    };
    for (key, item) in obj {
        if let Some(rendered) = toml_scalar(item) {
            lines.push(format!("{key} = {rendered}"));
        }
    }
    for (key, item) in obj {
        let Some(table) = item.as_object() else {
            continue;
        };
        lines.push(String::new());
        lines.push(format!("[{key}]"));
        for (name, entry) in table {
            if let Some(rendered) = toml_scalar(entry) {
                lines.push(format!("{name} = {rendered}"));
            }
        }
    }
    lines.join("\n")
}

/// The effective config: env overlay applied, every space resolved, the sandbox listed.
pub fn effective_config(cfg: &Config, cfg_path: &Path) -> Json {
    let mut root = Map::new();
    root.insert(
        "config_path".to_string(),
        Json::String(cfg_path.display().to_string()),
    );
    root.insert(
        "sandbox".to_string(),
        Json::Array(
            cfg.spaces
                .sandbox()
                .iter()
                .map(|p| Json::String(p.display().to_string()))
                .collect(),
        ),
    );

    let mut core = Map::new();
    core.insert(
        "vault_path".to_string(),
        Json::String(cfg.vault().display().to_string()),
    );
    core.insert(
        "agent".to_string(),
        cfg.agent()
            .map_or(Json::Null, |a| Json::String(a.to_string())),
    );
    core.insert(
        "me".to_string(),
        cfg.core.me.clone().map_or(Json::Null, Json::String),
    );
    core.insert(
        "idle_timeout_s".to_string(),
        Json::from(cfg.core.idle_timeout_s),
    );
    core.insert(
        "timezone".to_string(),
        match cfg.core.timezone {
            Zone::System => Json::Null,
            Zone::Named(zone) => Json::from(zone.name()),
        },
    );
    root.insert("core".to_string(), Json::Object(core));

    let mut spaces = Map::new();
    for space in Space::ALL {
        let value = cfg.spaces.root(space).map_or(Json::Bool(false), |path| {
            Json::String(path.display().to_string())
        });
        spaces.insert(space.name().to_string(), value);
    }
    root.insert("spaces".to_string(), Json::Object(spaces));

    let mut search = Map::new();
    search.insert(
        "collection".to_string(),
        cfg.search
            .collection
            .as_deref()
            .map_or(Json::Null, |c| Json::String(c.to_string())),
    );
    search.insert("hybrid".to_string(), Json::Bool(cfg.search.hybrid));
    search.insert("threshold".to_string(), Json::from(cfg.search.threshold));
    search.insert(
        "threshold_explicit".to_string(),
        Json::Bool(cfg.search.threshold_explicit),
    );
    search.insert(
        "engine".to_string(),
        Json::String(cfg.search.engine.clone()),
    );
    search.insert(
        "spaces".to_string(),
        Json::Array(
            cfg.search
                .spaces
                .iter()
                .map(|s| Json::String(s.clone()))
                .collect(),
        ),
    );
    root.insert("search".to_string(), Json::Object(search));

    let mut tasks = Map::new();
    tasks.insert(
        "collections".to_string(),
        Json::Array(
            cfg.tasks
                .collections
                .iter()
                .map(|c| Json::String(c.clone()))
                .collect(),
        ),
    );
    tasks.insert("strict".to_string(), Json::Bool(cfg.tasks.strict));
    root.insert("tasks".to_string(), Json::Object(tasks));

    let mut agents = Map::new();
    agents.insert(
        "dir".to_string(),
        match &cfg.agents_dir {
            Some(dir) => Json::String(dir.display().to_string()),
            None => Json::Bool(false),
        },
    );
    root.insert("agents".to_string(), Json::Object(agents));

    // Only when the config has a `[todoist]` table, like the reader. Nothing here is a secret:
    // `token_env` is a variable name, never the token.
    if let Some(todoist) = &cfg.todoist {
        let mut table = Map::new();
        table.insert(
            "token_env".to_string(),
            Json::String(todoist.token_env.clone()),
        );
        table.insert(
            "projects".to_string(),
            Json::Array(
                todoist
                    .projects
                    .iter()
                    .map(|p| Json::String(p.clone()))
                    .collect(),
            ),
        );
        table.insert(
            "base_url".to_string(),
            Json::String(todoist.base_url.clone()),
        );
        table.insert(
            "interval_secs".to_string(),
            Json::from(todoist.interval_secs),
        );
        table.insert("background".to_string(), Json::Bool(todoist.background));
        root.insert("todoist".to_string(), Json::Object(table));
    }

    // Only when linked or named, so an unlinked vault shows what it always did.
    if cfg.sync.hub.is_some() || cfg.sync.device.is_some() {
        let mut table = Map::new();
        table.insert("hub".to_string(), Json::from(cfg.sync.hub.clone()));
        table.insert("device".to_string(), Json::from(cfg.sync.device.clone()));
        if cfg.sync.forwarding {
            table.insert("forwarding".to_string(), Json::Bool(true));
        }
        if cfg.sync.memories {
            table.insert("memories".to_string(), Json::Bool(true));
        }
        root.insert("sync".to_string(), Json::Object(table));
    }

    Json::Object(root)
}

/// Look one dotted key up in the effective-config object.
fn lookup(value: &Json, key: &str) -> Option<Json> {
    let mut current = value;
    for segment in key.split('.') {
        current = current.as_object()?.get(segment)?;
    }
    Some(current.clone())
}

/// `raw` read as a TOML fragment, when it is one.
fn toml_fragment(raw: &str) -> Option<toml_edit::Value> {
    let doc = format!("x = {raw}")
        .parse::<toml_edit::DocumentMut>()
        .ok()?;
    doc.get("x").and_then(toml_edit::Item::as_value).cloned()
}

/// The truthy and falsy spellings `config set` accepts for a boolean key.
fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// A TOML *string* fragment unwrapped, else the raw argument stored verbatim.
fn quoted_or_raw(raw: &str) -> toml_edit::Value {
    toml_fragment(raw)
        .filter(toml_edit::Value::is_str)
        .unwrap_or_else(|| toml_edit::Value::from(raw))
}

fn wrong_type(key: &str, want: &str, raw: &str) -> ShardsError {
    ShardsError::Validation(format!("config set {key}: expected {want}, got '{raw}'"))
}

/// Parse a `config set` value **as the type its reader accepts**.
///
/// The kind comes from [`config::value_kind`], beside the readers themselves, so the writer
/// can never emit a TOML type `load_config` then discards — which used to exit 0 while the
/// setting stayed off.
fn parse_set_value(key: &str, kind: config::ValueKind, raw: &str) -> Result<toml_edit::Value> {
    use config::ValueKind;
    match kind {
        // A quoted TOML string unwraps; everything else is stored verbatim, so an agent
        // named `true` or `0x1F` stays a string instead of becoming a bool or an integer.
        ValueKind::Str => Ok(quoted_or_raw(raw)),
        ValueKind::Bool => parse_bool(raw)
            .map(toml_edit::Value::from)
            .ok_or_else(|| wrong_type(key, "a boolean (true/false)", raw)),
        ValueKind::Float => raw
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(toml_edit::Value::from)
            .ok_or_else(|| wrong_type(key, "a finite number", raw)),
        ValueKind::UInt => raw
            .trim()
            .parse::<u64>()
            .ok()
            .and_then(|n| i64::try_from(n).ok())
            .map(toml_edit::Value::from)
            .ok_or_else(|| wrong_type(key, "a non-negative integer", raw)),
        ValueKind::Strings => {
            // A TOML array wins when it is one; otherwise the CSV every other flag speaks.
            if let Some(found) = toml_fragment(raw) {
                if let Some(array) = found.as_array() {
                    if array.iter().all(toml_edit::Value::is_str) {
                        return Ok(found.clone());
                    }
                    return Err(wrong_type(key, "an array of strings", raw));
                }
            }
            let mut array = toml_edit::Array::new();
            for item in parse_csv(Some(raw)) {
                array.push(item);
            }
            Ok(toml_edit::Value::Array(array))
        }
        // `false` disables the space; `true` means the default folder; anything else is a path.
        ValueKind::SpacePath => match raw.trim() {
            "false" => Ok(toml_edit::Value::from(false)),
            "true" => Ok(toml_edit::Value::from(true)),
            other => Ok(quoted_or_raw(other)),
        },
    }
}

/// `shards config path|show|get|set`.
pub fn config(ctx: &mut Ctx, sub: ConfigSub) -> Result<()> {
    let cfg_path = config::resolve_config_path(ctx.g.config.as_deref());
    match sub {
        // `config path` answers without a config file; every other form needs one.
        ConfigSub::Path => {
            let text = cfg_path.display().to_string();
            let payload = serde_json::json!({ "path": text.clone() });
            out::object(ctx, &payload, |_| text.clone());
            Ok(())
        }
        ConfigSub::Show { json } => {
            ctx.coalesce(json, false, None);
            let cfg = ctx.cfg()?;
            let payload = effective_config(cfg, &cfg_path);
            out::object(ctx, &payload, render_effective_toml);
            Ok(())
        }
        ConfigSub::Get { key } => {
            let cfg = ctx.cfg()?;
            let payload = effective_config(cfg, &cfg_path);
            let Some(found) = lookup(&payload, &key) else {
                return Err(ShardsError::Validation(format!(
                    "unknown config key: '{key}'"
                )));
            };
            out::object(ctx, &found, scalar_text);
            Ok(())
        }
        ConfigSub::Set { key, value } => set_key(ctx, &cfg_path, &key, &value),
    }
}

/// `config set KEY VALUE` — an in-place `toml_edit` write; comments and ordering survive.
fn set_key(ctx: &mut Ctx, cfg_path: &Path, key: &str, value: &str) -> Result<()> {
    let parsed = validated_setting(key, value)?;
    let _guard = lock_config(cfg_path)?;
    // Setting one key does not require `init` first: seed the default config `init` starts
    // from (same agent and default spaces), then apply the key over it. `init` stays the
    // vault-attaching verb (it creates the vault directory); a seed writes the file only.
    let seed = if cfg_path.exists() {
        ctx.cfg()?;
        None
    } else {
        Some(config::render_config_toml(&InitOptions {
            vault_path: ctx.g.vault.clone().unwrap_or_else(default_vault_path),
            agent: config::env_var(config::ENV_AGENT).unwrap_or_else(|| "agent".to_string()),
            ..InitOptions::default()
        }))
    };
    let (rendered, rebind) = apply_config_value(
        cfg_path,
        key,
        parsed,
        ctx.config_revision.as_deref(),
        ctx.g.vault.as_deref(),
        seed.as_deref(),
    )?;
    let mut fields = vec![("value", Json::String(rendered))];
    if rebind && ctx.config_revision.is_some() {
        fields.push(("rebind_required", Json::Bool(true)));
    }
    out::mutation_named(ctx, key, "set", &fields);
    Ok(())
}

fn validated_setting(key: &str, value: &str) -> Result<toml_edit::Value> {
    // Everything that can be rejected is rejected before the seed: a failing `config set` must
    // not leave a config file behind, or the documented `init --path … --obsidian` recipe
    // refuses to run afterwards with "config already exists".
    let segments: Vec<&str> = key.split('.').filter(|s| !s.is_empty()).collect();
    let (Some(_), Some(_), 2) = (segments.first(), segments.get(1), segments.len()) else {
        return Err(ShardsError::Validation(format!(
            "config set expects a dotted key like core.agent, got '{key}'"
        )));
    };
    // A key no reader consumes is a silent no-op, so it is an error, exactly as `config get`
    // treats one.
    let Some(kind) = config::value_kind(key) else {
        return Err(ShardsError::Validation(format!(
            "unknown config key: '{key}'"
        )));
    };
    parse_set_value(key, kind, value)
}

/// Apply an existing setting through the same format-preserving writer used by the CLI.
pub fn write_config_setting(
    cfg_path: &Path,
    key: &str,
    value: &str,
    expected: Option<&str>,
    vault: Option<&Path>,
) -> Result<(String, bool)> {
    let _guard = lock_config(cfg_path)?;
    apply_config_value(
        cfg_path,
        key,
        validated_setting(key, value)?,
        expected,
        vault,
        None,
    )
}

/// Apply a group of settings only to the same config that authorized the operation.
pub(crate) fn edit_config(
    cfg_path: &Path,
    revision: &str,
    edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>,
) -> Result<()> {
    let _guard = lock_config(cfg_path)?;
    let text = std::fs::read_to_string(cfg_path)?;
    check_config_revision(&text, revision)?;
    let mut doc = parse_config_document(cfg_path, &text)?;
    edit(&mut doc)?;
    let replacement = doc.to_string();
    if replacement != text
        && !crate::storage::atomic::replace_unchanged(cfg_path, &replacement, Some(&text))?
    {
        return Err(config_edit_conflict());
    }
    Ok(())
}

pub(crate) fn config_edit_conflict() -> ShardsError {
    ShardsError::kinded(
        "conflict",
        "configuration changed during edit; reload and retry",
    )
}

fn check_config_revision(text: &str, revision: &str) -> Result<()> {
    if revision != crate::ids::sha256_hex(text.as_bytes()) {
        return Err(config_edit_conflict());
    }
    Ok(())
}

fn parse_config_document(cfg_path: &Path, text: &str) -> Result<toml_edit::DocumentMut> {
    text.parse().map_err(|e| {
        ShardsError::Validation(format!("invalid config at {}: {e}", cfg_path.display()))
    })
}

/// Add `names` to a restricted `[tasks].collections`, keeping the file as it is. An empty or
/// absent roster stays open. Returns the names that were missing; `write` false only reports.
pub(crate) fn add_to_roster(cfg_path: &Path, names: &[&str], write: bool) -> Result<Vec<String>> {
    let _guard = write.then(|| lock_config(cfg_path)).transpose()?;
    let text = std::fs::read_to_string(cfg_path)?;
    let mut doc = parse_config_document(cfg_path, &text)?;
    let missing = update_roster(&mut doc, names);
    if write && !missing.is_empty() {
        crate::storage::atomic_write(&crate::storage::realpath(cfg_path), &doc.to_string())?;
    }
    Ok(missing)
}

pub(crate) fn update_roster(doc: &mut toml_edit::DocumentMut, names: &[&str]) -> Vec<String> {
    let Some(roster) = doc
        .get_mut("tasks")
        .and_then(|tasks| tasks.get_mut("collections"))
        .and_then(toml_edit::Item::as_array_mut)
        .filter(|roster| roster.iter().any(|entry| entry.as_str().is_some()))
    else {
        return Vec::new();
    };
    let missing: Vec<String> = names
        .iter()
        .filter(|name| !roster.iter().any(|v| v.as_str() == Some(name)))
        .map(ToString::to_string)
        .collect();
    for name in &missing {
        roster.push(name.as_str());
    }
    missing
}

fn lock_config(path: &Path) -> Result<crate::storage::lock::LockGuard> {
    let mut name = path.as_os_str().to_os_string();
    name.push(".shards.lock");
    crate::storage::lock::hold(Path::new(&name))
}

fn apply_config_value(
    cfg_path: &Path,
    key: &str,
    parsed: toml_edit::Value,
    expected: Option<&str>,
    vault: Option<&Path>,
    seed: Option<&str>,
) -> Result<(String, bool)> {
    let (table, leaf) = key
        .split_once('.')
        .ok_or_else(|| ShardsError::validation("expected dotted key"))?;
    let text = match seed {
        Some(seed) => seed.to_owned(),
        None => std::fs::read_to_string(cfg_path)?,
    };
    if let Some(revision) = expected {
        check_config_revision(&text, revision)?;
    }
    let mut doc = parse_config_document(cfg_path, &text)?;
    let rendered = parsed.to_string().trim().to_string();
    let entry = doc
        .entry(table)
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()));
    let Some(target) = entry.as_table_like_mut() else {
        return Err(ShardsError::Validation(format!(
            "[{table}] is not a table in {}",
            cfg_path.display()
        )));
    };
    target.insert(leaf, toml_edit::Item::Value(parsed));
    let replacement = doc.to_string();
    let candidate = replacement
        .parse::<toml::Table>()
        .map_err(|e| ShardsError::validation(e.to_string()))?;
    config::from_table(
        &candidate,
        if key == "core.vault_path" {
            None
        } else {
            vault
        },
    )?;
    let conflict_on_disk = match std::fs::read(cfg_path) {
        Ok(actual) => seed.is_some() || actual != text.as_bytes(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => seed.is_none(),
        Err(error) => return Err(error.into()),
    };
    if conflict_on_disk {
        return Err(config_edit_conflict());
    }
    let changed = seed.is_some() || replacement != text;
    if changed {
        crate::storage::atomic_write(cfg_path, &replacement)?;
    }
    Ok((
        rendered,
        changed
            && (key.starts_with("spaces.")
                || matches!(key, "core.vault_path" | "tasks.collections")),
    ))
}

// --------------------------------------------------------------------------------------------
// completions
// --------------------------------------------------------------------------------------------

/// `shards completions <SHELL>` — the script on stdout, exit 0.
pub fn completions(_ctx: &mut Ctx, args: CompletionsArgs) -> Result<()> {
    let mut command = <crate::cli::Cli as clap::CommandFactory>::command();
    let mut buffer: Vec<u8> = Vec::new();
    clap_complete::generate(args.shell, &mut command, "shards", &mut buffer);
    out::line(String::from_utf8_lossy(&buffer).trim_end());
    Ok(())
}

// --------------------------------------------------------------------------------------------
// local daemon management
// --------------------------------------------------------------------------------------------

/// Manage only this vault's authenticated daemon, independently of any watch process.
pub fn daemon(ctx: &mut Ctx, sub: DaemonSub) -> Result<()> {
    use crate::core_spawn::{ensure_core, pin_daemon, running_daemon, stop_daemon, CoreSpawnError};

    let config = config::resolve_config_path(ctx.g.config.as_deref());
    let vault = if !matches!(sub, DaemonSub::Start) {
        match ctx.g.vault.as_deref() {
            Some(vault) => crate::storage::realpath(vault),
            None => ctx.cfg()?.vault().to_path_buf(),
        }
    } else {
        ctx.cfg()?.vault().to_path_buf()
    };
    let fail = |error: CoreSpawnError| ShardsError::CoreUnavailable(error.to_string());
    let (payload, human) = match sub {
        DaemonSub::Start => {
            let daemon = ensure_core(&vault, Some(&config)).map_err(fail)?;
            pin_daemon(&daemon).map_err(fail)?;
            let pid = daemon.pid();
            let state = if daemon.spawned() {
                "started"
            } else {
                "already running"
            };
            (
                serde_json::json!({"running":true,"started":daemon.spawned(),"pid":pid}),
                format!("daemon {state} (pid {pid})"),
            )
        }
        DaemonSub::Stop => match running_daemon(&vault, &config).map_err(fail)? {
            Some(daemon) => {
                stop_daemon(&daemon, &config).map_err(fail)?;
                let pid = daemon.pid();
                (
                    serde_json::json!({"running":false,"stopped":true,"pid":pid}),
                    format!("daemon stopped (pid {pid})"),
                )
            }
            None => (
                serde_json::json!({"running":false,"stopped":false}),
                "daemon not running".to_string(),
            ),
        },
        DaemonSub::Status => {
            let daemon = running_daemon(&vault, &config).map_err(fail)?;
            let pid = daemon.as_ref().map(|d| d.pid());
            let client = crate::core_client::CoreClient::new(&vault)
                .map_err(|e| ShardsError::CoreUnavailable(e.to_string()))?;
            let socket = client.endpoint().display().to_string();
            let state = pid.map_or_else(
                || "stopped".to_string(),
                |pid| format!("running (pid {pid})"),
            );
            (
                serde_json::json!({"running":pid.is_some(),"pid":pid,"socket":socket}),
                format!("{state} — socket {socket}"),
            )
        }
    };
    out::object(ctx, &payload, |_| human.clone());
    Ok(())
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

    #[test]
    fn csv_is_trimmed_and_compacted() {
        assert_eq!(parse_csv(Some(" a , b ,, c ")), ["a", "b", "c"]);
        assert!(parse_csv(None).is_empty());
        assert!(parse_csv(Some("  ")).is_empty());
    }

    #[test]
    fn the_status_block_only_prints_the_groups_it_has() {
        let report = serde_json::json!({
            "notes": 2,
            "tasks": {"open": 1, "claimed": 0, "done": 0, "cancelled": 0},
            "vault": {"path": "/v", "exists": false},
            "agents": {},
        });
        let block = status_block(&report);
        assert_eq!(
            block,
            "vault: /v (does not exist)\nnotes: 2 (shards-native)\n\
             tasks: open=1 claimed=0 done=0 cancelled=0\nagents: (none)"
        );
        assert!(!block.contains("freshness"));
    }

    #[test]
    fn the_status_block_renders_every_documented_group() {
        let report = serde_json::json!({
            "notes": 1,
            "tasks": {"open": 0, "claimed": 1, "done": 0, "cancelled": 0},
            "tasks_total": 1,
            "freshness": {"mtime": 1.0, "age_seconds": 0.25},
            "dangling_links": ["Ghost"],
            "stale_locks": ["/v/tasks/.locks/t-x.lock"],
            "vault": {"path": "/v", "exists": true},
            "daemon": {"running": false, "pid": null},
            "agents": {"bob": {"owns_open": 0, "claimed": 1, "stale_claims": 0,
                               "notes_owned": 0, "notes_claimed": 0},
                       "alice": {"owns_open": 2, "claimed": 0, "stale_claims": 0,
                                 "notes_owned": 2, "notes_claimed": 1}},
            "dangling_links_total": 3,
            "memories": {"total": 4, "expired": 1, "superseded": 0},
            "scratch": {"files": 2, "agents": 1},
            "assets": {"count": 1, "bytes": 10, "orphan_blobs": 0},
            "deps": {"blocked": 1, "ready": 2, "cycles": [["t-a", "t-b"]], "dangling_blockers": 0},
            "spaces": {"notes": {"path": "/v/notes", "exists": true}},
            "watcher": {"running": true, "pid": 42},
        });
        let block = status_block(&report);
        let lines: Vec<&str> = block.lines().collect();
        assert_eq!(lines[0], "vault: /v");
        assert_eq!(lines[1], "notes: 1 (shards-native)");
        assert_eq!(lines[2], "tasks: open=0 claimed=1 done=0 cancelled=0");
        assert_eq!(lines[3], "freshness: 0.2s ago");
        assert_eq!(lines[4], "dangling links: 3 (Ghost)");
        assert_eq!(lines[5], "stale locks: 1");
        assert_eq!(lines[6], "daemon: stopped");
        assert_eq!(lines[7], "agents:");
        assert_eq!(
            lines[8],
            "  alice: open=2 claimed=0 stale=0 notes_owned=2 notes_claimed=1"
        );
        // A zero-note agent keeps the pre-change line byte for byte.
        assert_eq!(lines[9], "  bob: open=0 claimed=1 stale=0");
        assert_eq!(lines[10], "memories: total=4 expired=1 superseded=0");
        assert_eq!(lines[11], "scratch: files=2 agents=1");
        assert_eq!(lines[12], "assets: count=1 bytes=10 orphan_blobs=0");
        assert_eq!(
            lines[13],
            "deps: blocked=1 ready=2 cycles=1 dangling_blockers=0"
        );
        assert_eq!(lines[14], "spaces:");
        assert_eq!(lines[15], "  notes: /v/notes");
        assert_eq!(lines[16], "watcher: running (pid 42)");
    }

    #[test]
    fn a_missing_vault_and_no_files_read_as_documented() {
        let report = serde_json::json!({
            "freshness": {"mtime": null, "age_seconds": null},
            "vault": {"path": "/gone", "exists": false},
            "dangling_links": [],
            "stale_locks": [],
        });
        let block = status_block(&report);
        assert!(block.contains("vault: /gone (does not exist)"));
        assert!(block.contains("freshness: (no vault files)"));
        assert!(block.contains("dangling links: 0"));
        assert!(!block.contains("dangling links: 0 ("));
    }

    #[test]
    fn foreign_markdown_is_labelled_and_freshness_says_which_half_is_missing() {
        let report = serde_json::json!({
            "notes": 0,
            "notes_foreign": 490,
            "freshness": {"mtime": null, "age_seconds": null},
        });
        let block = status_block(&report);
        assert!(block.contains("notes: 0 (shards-native)"));
        assert!(block.contains("foreign markdown: 490 (visible to search, not to lenses)"));
        assert!(block.contains("freshness: (no shards-native files; 490 foreign markdown)"));
        // zero foreign files: no foreign line, and the old freshness label stands
        let report = serde_json::json!({
            "notes": 0,
            "notes_foreign": 0,
            "freshness": {"mtime": null, "age_seconds": null},
        });
        let block = status_block(&report);
        assert!(block.contains("freshness: (no vault files)"));
        assert!(!block.contains("foreign markdown"));
    }

    #[test]
    fn an_empty_report_renders_an_empty_block() {
        assert_eq!(status_block(&serde_json::json!({})), "");
        assert_eq!(status_block(&Json::Null), "");
    }

    #[test]
    fn the_effective_config_carries_spaces_and_the_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let payload = effective_config(&cfg, Path::new("/tmp/config.toml"));
        let keys: Vec<&str> = payload
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "config_path",
                "sandbox",
                "core",
                "spaces",
                "search",
                "tasks",
                "agents"
            ]
        );
        assert_eq!(payload["core"]["agent"], Json::String("test-agent".into()));
        assert!(payload["spaces"]["notes"]
            .as_str()
            .unwrap()
            .ends_with("notes"));
        assert_eq!(payload["sandbox"].as_array().unwrap().len(), 5);
        assert_eq!(payload["search"]["collection"], Json::Null);
        assert_eq!(payload["search"]["threshold_explicit"], Json::Bool(false));
    }

    #[test]
    fn the_effective_toml_puts_bare_keys_before_tables() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let text = render_effective_toml(&effective_config(&cfg, Path::new("/c.toml")));
        let first_table = text.find("[core]").unwrap();
        assert!(text.find("config_path = ").unwrap() < first_table);
        assert!(text.find("sandbox = [").unwrap() < first_table);
        // Null scalars are omitted, never rendered as `null`.
        assert!(!text.contains("null"));
        let parsed: toml::Table = text.parse().unwrap();
        assert!(parsed.contains_key("search"));
        assert!(parsed.contains_key("tasks"));
    }

    #[test]
    fn a_disabled_space_renders_as_false() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "[core]\nvault_path = \"{}\"\n[spaces]\nscratch = false\n",
            dir.path().display()
        );
        let table: toml::Table = text.parse().unwrap();
        let cfg = config::from_table(&table, None).unwrap();
        let payload = effective_config(&cfg, Path::new("/c.toml"));
        assert_eq!(payload["spaces"]["scratch"], Json::Bool(false));
        assert!(render_effective_toml(&payload).contains("scratch = false"));
    }

    #[test]
    fn dotted_lookup_walks_the_object() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let payload = effective_config(&cfg, Path::new("/c.toml"));
        assert_eq!(
            lookup(&payload, "core.agent"),
            Some(Json::String("test-agent".into()))
        );
        assert_eq!(lookup(&payload, "search.hybrid"), Some(Json::Bool(true)));
        assert!(lookup(&payload, "sandbox").is_some());
        assert!(lookup(&payload, "core.nope").is_none());
        assert!(lookup(&payload, "nope").is_none());
    }

    #[test]
    fn set_values_parse_as_the_type_their_reader_accepts() {
        use crate::config::ValueKind;
        let parse = parse_set_value;

        // A string key never re-parses as another TOML type: these all used to become a
        // bool / an integer / an array that `table_str` then dropped on the floor.
        for raw in ["true", "0", "7", "bob", "0x1F", "[1]"] {
            assert_eq!(
                parse("core.agent", ValueKind::Str, raw).unwrap().as_str(),
                Some(raw),
                "core.agent = {raw}"
            );
        }
        // A quoted TOML string still unwraps, and a bare path stays a path.
        assert_eq!(
            parse("core.agent", ValueKind::Str, "\"quoted\"")
                .unwrap()
                .as_str(),
            Some("quoted")
        );
        assert_eq!(
            parse("core.vault_path", ValueKind::Str, "/tmp/vault")
                .unwrap()
                .as_str(),
            Some("/tmp/vault")
        );

        // Booleans take every spelling an operator types, and nothing else.
        for (raw, want) in [
            ("true", true),
            ("1", true),
            ("yes", true),
            ("on", true),
            ("false", false),
            ("0", false),
            ("no", false),
            ("off", false),
        ] {
            assert_eq!(
                parse("tasks.strict", ValueKind::Bool, raw)
                    .unwrap()
                    .as_bool(),
                Some(want),
                "tasks.strict = {raw}"
            );
        }
        let err = parse("tasks.strict", ValueKind::Bool, "maybe").unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(
            err.to_string(),
            "config set tasks.strict: expected a boolean (true/false), got 'maybe'"
        );

        // Floats widen an integer and refuse a non-finite score floor.
        assert_eq!(
            parse("search.threshold", ValueKind::Float, "0.4")
                .unwrap()
                .as_float(),
            Some(0.4)
        );
        assert_eq!(
            parse("search.threshold", ValueKind::Float, "1")
                .unwrap()
                .as_float(),
            Some(1.0)
        );
        for raw in ["nan", "inf", "high"] {
            assert_eq!(
                parse("search.threshold", ValueKind::Float, raw)
                    .unwrap_err()
                    .code(),
                2,
                "search.threshold = {raw}"
            );
        }

        // A roster takes the CSV `shards init --collections` documents, and a TOML array.
        let strings = |raw: &str| -> Vec<String> {
            parse("tasks.collections", ValueKind::Strings, raw)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(strings("alice,bob"), ["alice", "bob"]);
        assert_eq!(strings(" alice , bob ,, alice "), ["alice", "bob"]);
        assert_eq!(strings("[\"a\", \"b\"]"), ["a", "b"]);
        assert!(strings("").is_empty());
        assert_eq!(
            parse("tasks.collections", ValueKind::Strings, "[1, 2]")
                .unwrap_err()
                .code(),
            2
        );

        // A space takes a path or `false`; `true` means the default folder.
        assert_eq!(
            parse("spaces.notes", ValueKind::SpacePath, "false")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        assert_eq!(
            parse("spaces.notes", ValueKind::SpacePath, ".")
                .unwrap()
                .as_str(),
            Some(".")
        );
    }

    #[test]
    fn space_roots_default_to_the_vault_and_reject_nonsense() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        assert_eq!(
            space_roots(&cfg, None).unwrap(),
            vec![cfg.vault().to_path_buf()]
        );
        let roots = space_roots(&cfg, Some("notes, tasks , notes")).unwrap();
        assert_eq!(roots.len(), 2);
        let err = space_roots(&cfg, Some("nope")).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(
            err.to_string(),
            "unknown space: 'nope' (use notes, tasks, memories, scratch, assets)"
        );
    }

    #[test]
    fn a_disabled_space_is_a_validation_error_for_reindex() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "[core]\nvault_path = \"{}\"\n[spaces]\nscratch = false\n",
            dir.path().display()
        );
        let table: toml::Table = text.parse().unwrap();
        let cfg = config::from_table(&table, None).unwrap();
        let err = space_roots(&cfg, Some("scratch")).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "space 'scratch' is disabled in [spaces]");
    }

    #[test]
    fn a_daemon_table_is_detected_in_the_raw_file() {
        let dir = tempfile::tempdir().unwrap();
        let with = dir.path().join("with.toml");
        std::fs::write(
            &with,
            "[core]\nvault_path = \"/v\"\n[daemon]\nsocket = \"x\"\n",
        )
        .unwrap();
        assert!(config_has_daemon_table(&with));
        let without = dir.path().join("without.toml");
        std::fs::write(&without, "[core]\nvault_path = \"/v\"\n").unwrap();
        assert!(!config_has_daemon_table(&without));
        assert!(!config_has_daemon_table(&dir.path().join("missing.toml")));
    }

    #[test]
    fn the_notice_strings_are_the_documented_ones() {
        assert_eq!(
            DAEMON_TABLE_NOTICE,
            "config: legacy [daemon] settings are ignored; see 'shards daemon --help'"
        );
        assert_eq!(
            REINDEX_NOTICE,
            "search index unavailable (indexed binary missing or failed)"
        );
    }
}
