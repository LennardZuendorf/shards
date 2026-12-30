//! Config loading: file, aliases, environment overlay, and the resolved space set.

use std::path::{Path, PathBuf};

use crate::error::{Result, ShardsError};
use crate::spaces::{expand_user, Space, SpaceSetting, Spaces};
use crate::timefmt::Zone;

/// `$SHARDS_CONFIG_PATH`.
pub const ENV_CONFIG_PATH: &str = "SHARDS_CONFIG_PATH";
/// `$SHARDS_AGENT`.
pub const ENV_AGENT: &str = "SHARDS_AGENT";
/// `$SHARDS_VAULT`.
pub const ENV_VAULT: &str = "SHARDS_VAULT";
/// `$SHARDS_INDEXED_BIN`.
pub const ENV_INDEXED_BIN: &str = "SHARDS_INDEXED_BIN";
/// `$SHARDS_CORE_BIND`: overrides `[core.network].bind` and, unless the file says
/// `expose = "off"`, switches the tailnet listener on.
pub const ENV_CORE_BIND: &str = "SHARDS_CORE_BIND";
/// `$SHARDS_CORE_EXPOSE`: overrides `[core.network].expose`.
pub const ENV_CORE_EXPOSE: &str = "SHARDS_CORE_EXPOSE";
/// The default `[core.network].port`.
pub const DEFAULT_NETWORK_PORT: u16 = 7878;

/// Read a `SHARDS_*` variable. An empty value counts as unset.
pub fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// `~/.shards/<leaf>`.
pub fn home_path(leaf: &str) -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    home.join(".shards").join(leaf)
}

/// The built-in search corpus when `[search].spaces` is absent.
pub const DEFAULT_SEARCH_SPACES: [&str; 4] = ["notes", "tasks", "memories", "assets"];

/// `[core]`.
#[derive(Clone, Debug)]
pub struct CoreConfig {
    pub vault_path: PathBuf,
    pub agent: Option<String>,
    pub me: Option<String>,
    pub idle_timeout_s: u64,
    /// `[core].timezone`: the zone "today" and timed due dates are read in.
    pub timezone: Zone,
    pub network: NetworkConfig,
}

/// `[core.network]`: the resident core's opt-in tailnet listener. Off by default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkConfig {
    /// `expose = "tailnet"`, after the environment overlay.
    pub tailnet: bool,
    /// `tailscale`, or an address literal; the core's bind rule decides what it accepts.
    pub bind: String,
    /// `0` asks the OS for an ephemeral port.
    pub port: u16,
    /// An explicit token file, which must already exist. `None` means `<state-dir>/core.token`.
    pub token_file: Option<PathBuf>,
    /// Whether `scopes` lists `"write"`; `"read"` is always granted.
    pub write: bool,
    /// The principal every network call acts as. The listener does not start without one.
    pub actor: Option<String>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        NetworkConfig {
            tailnet: false,
            bind: "tailscale".to_string(),
            port: DEFAULT_NETWORK_PORT,
            token_file: None,
            write: false,
            actor: None,
        }
    }
}

/// `[search]`.
#[derive(Clone, Debug)]
pub struct SearchConfig {
    pub collection: Option<String>,
    pub hybrid: bool,
    pub threshold: f64,
    /// Whether `threshold` was physically present in the TOML.
    pub threshold_explicit: bool,
    pub engine: String,
    pub spaces: Vec<String>,
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig {
            collection: None,
            hybrid: true,
            threshold: 0.65,
            threshold_explicit: false,
            engine: "auto".to_string(),
            spaces: DEFAULT_SEARCH_SPACES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

/// `[tasks]`.
#[derive(Clone, Debug, Default)]
pub struct TasksConfig {
    pub collections: Vec<String>,
    /// The `[[members]]` ids. They widen a non-empty `collections`.
    pub members: Vec<String>,
    /// What was left out of `[[members]]`, for the surface that loaded the config to print.
    pub member_warnings: Vec<String>,
    pub strict: bool,
}

/// `[todoist]` — the token source and the push allow-list.
///
/// A pull mirrors every Todoist project. `projects` names the projects whose tasks may be
/// pushed back; an empty list means nothing is pushed. The token
/// is never stored here, only the name of the variable that holds it (environment first, then
/// a `.env` beside the config, then one in the vault root).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoistConfig {
    pub token_env: String,
    pub projects: Vec<String>,
    pub base_url: String,
    /// Seconds between background syncs in `shards watch`; `0` switches them off.
    pub interval_secs: u64,
    /// Whether `shards watch` syncs in the background at all.
    pub background: bool,
}

/// The default variable a Todoist token is read from.
pub const DEFAULT_TODOIST_TOKEN_ENV: &str = "TODOIST_API_TOKEN";
/// The default Todoist REST base URL.
pub const DEFAULT_TODOIST_BASE_URL: &str = "https://api.todoist.com";
/// The default seconds between background syncs.
pub const DEFAULT_TODOIST_INTERVAL_SECS: u64 = 300;

impl Default for TodoistConfig {
    fn default() -> Self {
        TodoistConfig {
            token_env: DEFAULT_TODOIST_TOKEN_ENV.to_string(),
            projects: Vec::new(),
            base_url: DEFAULT_TODOIST_BASE_URL.to_string(),
            interval_secs: DEFAULT_TODOIST_INTERVAL_SECS,
            background: true,
        }
    }
}

/// `[sync]`: the hub this vault's tasks sync with. The device token is never stored here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncConfig {
    /// Explicitly replicate shared and private memory Markdown to the linked hub.
    pub memories: bool,
    pub forwarding: bool,
    /// `https://…`, or `http://` to a loopback host. Set means the vault is linked.
    pub hub: Option<String>,
    /// This laptop's id. New task ids include it, so two offline laptops do not collide.
    pub device: Option<String>,
}

/// Check a hub address and drop its trailing slash. The device token is sent to it, so only
/// loopback may skip TLS.
pub fn hub_url(raw: &str) -> Result<String> {
    let url = raw.trim().trim_end_matches('/');
    let invalid = || {
        ShardsError::Validation(format!(
            "[sync].hub must be an https:// address (http:// only for localhost), got \"{url}\""
        ))
    };
    let (secure, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (None, Some(rest)) => (false, rest),
        (None, None) => return Err(invalid()),
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let odd = |c: char| c.is_whitespace() || matches!(c, '?' | '#' | '@' | '\\');
    let loopback = matches!(host, "localhost" | "127.0.0.1" | "::1");
    if host.is_empty() || url.contains(odd) || !(secure || loopback) {
        return Err(invalid());
    }
    Ok(url.to_string())
}

/// The effective configuration for one invocation.
#[derive(Clone, Debug)]
pub struct Config {
    pub core: CoreConfig,
    pub search: SearchConfig,
    pub tasks: TasksConfig,
    /// Present only when the config has a `[todoist]` table.
    pub todoist: Option<TodoistConfig>,
    pub sync: SyncConfig,
    pub spaces: Spaces,
    /// `[agents].dir`, resolved; `None` when it is `false`.
    pub agents_dir: Option<PathBuf>,
    /// Set only on snapshots admitted by a serving daemon.
    pub daemon_pid: Option<u32>,
    pub(crate) trash_policy: Option<crate::storage::trash::Policy>,
}

impl Config {
    /// The zone the vault's calendar is read in.
    pub fn zone(&self) -> Zone {
        self.core.timezone
    }

    /// The acting identity, when one is configured.
    pub fn agent(&self) -> Option<&str> {
        self.core.agent.as_deref().filter(|a| !a.is_empty())
    }

    /// The vault root.
    pub fn vault(&self) -> &Path {
        &self.core.vault_path
    }

    /// Identify the selected source and effective vault authority across launch environments.
    pub fn binding_id(&self, source: &Path) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut field = |bytes: &[u8]| {
            hash.update(bytes.len().to_be_bytes());
            hash.update(bytes);
        };
        field(source.as_os_str().as_encoded_bytes());
        field(self.vault().as_os_str().as_encoded_bytes());
        for space in Space::ALL {
            field(
                self.root(space)
                    .map_or(&[], |root| root.as_os_str().as_encoded_bytes()),
            );
        }
        for actor in &self.tasks.collections {
            field(actor.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }

    /// Move a file using the trash settings of this invocation.
    pub(crate) fn trash_file(&self, path: &Path) -> Result<crate::storage::trash::Placed> {
        match &self.trash_policy {
            Some(policy) => policy.remove(self.vault(), path),
            None => crate::storage::trash::remove(self.vault(), path),
        }
    }

    /// The same config with deletes placed as `policy` says.
    pub fn with_trash_policy(&self, policy: crate::storage::trash::Policy) -> Config {
        let mut next = self.clone();
        next.trash_policy = Some(policy);
        next
    }

    /// A copy of this config acting as another identity (`session-start --owner`).
    pub fn with_agent(&self, agent: Option<&str>) -> Config {
        let mut next = self.clone();
        if let Some(a) = agent {
            next.core.agent = Some(a.to_string());
        }
        next
    }

    /// The root of a space, or a validation error when it is disabled.
    pub fn root(&self, space: Space) -> Result<&Path> {
        self.spaces.root(space)
    }
}

/// The ids of `[[members]]`, and what was left out. A roster row never stops a command: a config
/// that loads is used, and the row or field that is wrong is named for the person to fix.
fn member_ids(table: &toml::Table) -> (Vec<String>, Vec<String>) {
    let (mut ids, mut warnings) = (Vec::<String>::new(), Vec::new());
    let Some(raw) = table.get("members") else {
        return (ids, warnings);
    };
    let Some(rows) = raw.as_array() else {
        warnings.push("[[members]] must be a list of tables; ignored".to_string());
        return (ids, warnings);
    };
    for (position, row) in (1..).zip(rows) {
        let mut warn = |what: &str| warnings.push(format!("[[members]] entry {position}: {what}"));
        let Some(row) = row.as_table() else {
            warn("must be a table; entry skipped");
            continue;
        };
        let text = |key: &str| {
            row.get(key)
                .map(|v| v.as_str().map(str::trim).unwrap_or(""))
        };
        let Some(id) = text("id").filter(|id| !id.is_empty()) else {
            warn("id is required; entry skipped");
            continue;
        };
        if ids.iter().any(|seen| seen == id) {
            warn("id is used twice; entry skipped");
            continue;
        }
        if text("kind").is_some_and(|kind| kind != "human" && kind != "agent") {
            warn("kind must be human or agent; kind ignored");
        }
        let hex = |colour: &str| {
            colour.strip_prefix('#').is_some_and(|digits| {
                digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())
            })
        };
        if text("color").is_some_and(|colour| !hex(colour)) {
            warn("color must be #RRGGBB; color ignored");
        }
        ids.push(id.to_string());
    }
    (ids, warnings)
}

/// Where the config file lives: `--config`, then `$SHARDS_CONFIG_PATH`, then `~/.shards/config.toml`.
pub fn resolve_config_path(flag: Option<&Path>) -> PathBuf {
    if let Some(p) = flag {
        return expand_user(&p.to_string_lossy());
    }
    if let Some(env) = env_var(ENV_CONFIG_PATH) {
        return expand_user(&env);
    }
    home_path("config.toml")
}

/// The value type a settable config key holds.
///
/// `config set` writes through this so the writer and the readers below
/// (`table_str` / `table_bool` / `table_strings` / the `[spaces]` match in [`from_table`])
/// cannot disagree — a key written as the wrong TOML type is silently discarded on read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// A string. The raw argument is stored verbatim, never re-parsed as TOML.
    Str,
    /// A boolean.
    Bool,
    /// A float. An integer literal is widened.
    Float,
    /// A non-negative integer.
    UInt,
    /// An array of strings. A bare CSV is split, matching every other `--tags`-shaped flag.
    Strings,
    /// A path string, or `false` to disable the space.
    SpacePath,
}

/// The type a dotted config key holds, or `None` when no reader consumes the key.
///
/// This is the whole settable surface: `shards config set` rejects anything absent from it,
/// because writing a key no reader looks at is a silent no-op.
pub fn value_kind(key: &str) -> Option<ValueKind> {
    if let Some(name) = key.strip_prefix("spaces.") {
        return Space::from_name(name).map(|_| ValueKind::SpacePath);
    }
    Some(match key {
        "agents.dir" => ValueKind::SpacePath,
        "core.vault_path" | "core.me" | "core.agent" | "core.timezone" | "search.collection"
        | "search.engine" | "sync.hub" | "sync.device" => ValueKind::Str,
        "sync.forwarding" | "sync.memories" | "search.hybrid" | "tasks.strict" => ValueKind::Bool,
        "search.threshold" => ValueKind::Float,
        "search.spaces" | "tasks.collections" | "todoist.projects" => ValueKind::Strings,
        "todoist.token_env" | "todoist.base_url" => ValueKind::Str,
        "core.idle_timeout_s" | "todoist.interval_secs" => ValueKind::UInt,
        "core.network.expose"
        | "core.network.bind"
        | "core.network.token_file"
        | "core.network.actor" => ValueKind::Str,
        "core.network.scopes" => ValueKind::Strings,
        "core.network.port" => ValueKind::UInt,
        "todoist.background" => ValueKind::Bool,
        _ => return None,
    })
}

fn table_str(table: &toml::Table, key: &str) -> Option<String> {
    table.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

fn table_strings(table: &toml::Table, key: &str) -> Option<Vec<String>> {
    let items = table.get(key)?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::to_string)
            .collect(),
    )
}

/// `[todoist].interval_secs`: a non-negative integer, or an error. A string, a float or a
/// negative number is refused rather than read as the default, so a typo never silently
/// changes how often the watcher talks to Todoist.
fn todoist_interval(raw: &toml::Table) -> Result<Option<u64>> {
    let Some(value) = raw.get("interval_secs") else {
        return Ok(None);
    };
    value
        .as_integer()
        .and_then(|n| u64::try_from(n).ok())
        .map(Some)
        .ok_or_else(|| {
            ShardsError::Validation(
                "[todoist].interval_secs must be a non-negative integer (0 = off)".to_string(),
            )
        })
}

/// `[todoist].background`: a boolean, or an error.
fn todoist_background(raw: &toml::Table) -> Result<Option<bool>> {
    let Some(value) = raw.get("background") else {
        return Ok(None);
    };
    value.as_bool().map(Some).ok_or_else(|| {
        ShardsError::Validation("[todoist].background must be true or false".to_string())
    })
}

/// `[agents].dir`: where agent folders live. A relative path may not leave the vault.
fn agents_dir(table: &toml::Table, vault: &Path) -> Result<Option<PathBuf>> {
    let raw = table
        .get("agents")
        .and_then(|v| v.as_table())
        .and_then(|t| t.get("dir"));
    let dir = match raw {
        Some(toml::Value::Boolean(false)) => return Ok(None),
        None | Some(toml::Value::Boolean(true)) => "agents",
        Some(toml::Value::String(s)) if !s.trim().is_empty() => s.trim(),
        Some(_) => {
            return Err(ShardsError::validation(
                "[agents].dir must be a path or false",
            ))
        }
    };
    let expanded = expand_user(dir);
    if expanded.is_absolute() {
        return Ok(Some(crate::storage::realpath(&expanded)));
    }
    let joined = crate::storage::realpath(&vault.join(expanded));
    if !joined.starts_with(crate::storage::realpath(vault)) {
        return Err(ShardsError::validation(format!(
            "[agents].dir escapes the vault: {}",
            joined.display()
        )));
    }
    Ok(Some(joined))
}

fn network_invalid(message: String) -> ShardsError {
    ShardsError::Validation(message)
}

fn parse_expose(value: &str, source: &str) -> Result<bool> {
    match value.trim() {
        "off" => Ok(false),
        "tailnet" => Ok(true),
        other => Err(network_invalid(format!(
            "{source} must be \"off\" or \"tailnet\", got \"{other}\""
        ))),
    }
}

/// `[core.network]` with the `$SHARDS_CORE_EXPOSE` / `$SHARDS_CORE_BIND` overlay. A wrong
/// type or an unknown value is an error, never a silent default, so a typo cannot change what
/// the core exposes.
fn network_config(core: &toml::Table) -> Result<NetworkConfig> {
    let empty = toml::Table::new();
    let raw = match core.get("network") {
        None => &empty,
        Some(value) => value
            .as_table()
            .ok_or_else(|| network_invalid("[core.network] must be a table".to_string()))?,
    };
    let text = |key: &str| -> Result<Option<String>> {
        raw.get(key)
            .map(|v| {
                v.as_str().map(|s| s.trim().to_string()).ok_or_else(|| {
                    network_invalid(format!("[core.network].{key} must be a string"))
                })
            })
            .transpose()
    };
    let defaults = NetworkConfig::default();
    let file_expose = text("expose")?
        .map(|v| parse_expose(&v, "[core.network].expose"))
        .transpose()?;
    let env_expose = env_var(ENV_CORE_EXPOSE)
        .map(|v| parse_expose(&v, ENV_CORE_EXPOSE))
        .transpose()?;
    let env_bind = env_var(ENV_CORE_BIND)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let tailnet = env_expose.or(file_expose).unwrap_or(env_bind.is_some());
    let bind = match env_bind {
        Some(bind) => bind,
        None => text("bind")?
            .filter(|b| !b.is_empty())
            .unwrap_or(defaults.bind),
    };
    let port = match raw.get("port") {
        None => defaults.port,
        Some(value) => value
            .as_integer()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| {
                network_invalid(
                    "[core.network].port must be an integer from 0 to 65535".to_string(),
                )
            })?,
    };
    let token_file = match text("token_file")?.filter(|p| !p.is_empty()) {
        None => None,
        Some(raw_path) => {
            let path = expand_user(&raw_path);
            if !path.is_absolute() {
                return Err(network_invalid(format!(
                    "[core.network].token_file must be an absolute path, got \"{raw_path}\""
                )));
            }
            Some(path)
        }
    };
    let write = match raw.get("scopes") {
        None => false,
        Some(value) => {
            let scopes = value
                .as_array()
                .and_then(|items| {
                    items
                        .iter()
                        .map(toml::Value::as_str)
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| {
                    network_invalid("[core.network].scopes must be an array of strings".to_string())
                })?;
            if let Some(unknown) = scopes.iter().find(|s| !matches!(**s, "read" | "write")) {
                return Err(network_invalid(format!(
                    "[core.network].scopes accepts \"read\" and \"write\", got \"{unknown}\""
                )));
            }
            if !scopes.contains(&"read") {
                return Err(network_invalid(
                    "[core.network].scopes must list \"read\"".to_string(),
                ));
            }
            scopes.contains(&"write")
        }
    };
    let actor = text("actor")?.filter(|a| !a.is_empty());
    Ok(NetworkConfig {
        tailnet,
        bind,
        port,
        token_file,
        write,
        actor,
    })
}

/// Read and resolve the config. Unknown tables and keys are ignored, never rejected.
pub fn load_config(flag: Option<&Path>, vault_flag: Option<&Path>) -> Result<Config> {
    let path = resolve_config_path(flag);
    if !path.is_file() {
        return Err(ShardsError::config_missing(path));
    }
    let text = std::fs::read_to_string(&path)?;
    let table: toml::Table = text.parse().map_err(|e| {
        ShardsError::Validation(format!("invalid config at {}: {e}", path.display()))
    })?;
    from_table(&table, vault_flag)
}

/// Build a `Config` from an already-parsed TOML table (the seam `shards config show` reuses).
pub fn from_table(table: &toml::Table, vault_flag: Option<&Path>) -> Result<Config> {
    let empty = toml::Table::new();
    let core = table
        .get("core")
        .and_then(|v| v.as_table())
        .unwrap_or(&empty);
    let search_raw = table
        .get("search")
        .and_then(|v| v.as_table())
        .unwrap_or(&empty);
    let tasks_raw = table
        .get("tasks")
        .and_then(|v| v.as_table())
        .unwrap_or(&empty);
    let todoist_raw = table.get("todoist").and_then(|v| v.as_table());
    let spaces_raw = table
        .get("spaces")
        .and_then(|v| v.as_table())
        .unwrap_or(&empty);

    // vault_path, with the two legacy aliases and the two overrides above the file.
    let from_file = table_str(core, "vault_path")
        .or_else(|| table_str(core, "path"))
        .or_else(|| table_str(core, "tolaria_path"));
    let from_env = env_var(ENV_VAULT);
    let raw_vault = match vault_flag {
        Some(p) => p.to_string_lossy().into_owned(),
        None => match from_env.or(from_file) {
            Some(v) => v,
            None => {
                return Err(ShardsError::Validation(
                    "[core].vault_path is required".to_string(),
                ))
            }
        },
    };
    let vault_path = crate::storage::realpath(&expand_user(&raw_vault));
    if vault_path.exists() && !vault_path.is_dir() {
        return Err(ShardsError::Validation(format!(
            "[core].vault_path is not a directory: {}",
            vault_path.display()
        )));
    }

    let me = table_str(core, "me").filter(|value| !value.trim().is_empty());
    let agent = env_var(ENV_AGENT)
        .or_else(|| me.clone())
        .or_else(|| table_str(core, "agent"));

    let defaults = SearchConfig::default();
    let idle_timeout_s = match core.get("idle_timeout_s") {
        Some(raw) => raw
            .as_integer()
            .and_then(|v| u64::try_from(v).ok())
            .ok_or_else(|| {
                ShardsError::validation("[core].idle_timeout_s must be a non-negative integer")
            })?,
        None => 300,
    };
    let timezone = match core.get("timezone") {
        Some(raw) => Zone::parse(raw.as_str().ok_or_else(|| {
            ShardsError::validation("[core].timezone must be an IANA time zone name")
        })?)?,
        None => Zone::System,
    };
    let network = network_config(core)?;
    let search = SearchConfig {
        collection: table_str(search_raw, "collection"),
        hybrid: search_raw
            .get("hybrid")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.hybrid),
        threshold: search_raw
            .get("threshold")
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
            .unwrap_or(defaults.threshold),
        threshold_explicit: search_raw.contains_key("threshold"),
        engine: table_str(search_raw, "engine").unwrap_or(defaults.engine),
        spaces: table_strings(search_raw, "spaces").unwrap_or(defaults.spaces),
    };

    let (members, member_warnings) = member_ids(table);
    let tasks = TasksConfig {
        members,
        member_warnings,
        collections: table_strings(tasks_raw, "collections").unwrap_or_default(),
        strict: tasks_raw
            .get("strict")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    };

    let todoist = todoist_raw.map(|raw| -> Result<TodoistConfig> {
        let defaults = TodoistConfig::default();
        Ok(TodoistConfig {
            token_env: table_str(raw, "token_env")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or(defaults.token_env),
            projects: table_strings(raw, "projects").unwrap_or_default(),
            base_url: table_str(raw, "base_url")
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or(defaults.base_url),
            interval_secs: todoist_interval(raw)?.unwrap_or(defaults.interval_secs),
            background: todoist_background(raw)?.unwrap_or(defaults.background),
        })
    });
    let todoist = todoist.transpose()?;

    let sync_raw = table
        .get("sync")
        .and_then(|v| v.as_table())
        .unwrap_or(&empty);
    let sync_text = |key: &str| {
        table_str(sync_raw, key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let sync = SyncConfig {
        hub: sync_text("hub").map(|url| hub_url(&url)).transpose()?,
        device: sync_text("device"),
        forwarding: sync_raw
            .get("forwarding")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        memories: sync_raw
            .get("memories")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    };

    let mut settings: Vec<(Space, SpaceSetting)> = Vec::new();
    for space in Space::ALL {
        let Some(value) = spaces_raw.get(space.name()) else {
            continue;
        };
        let setting = match value {
            toml::Value::Boolean(false) => SpaceSetting::Disabled,
            toml::Value::Boolean(true) => SpaceSetting::Default,
            toml::Value::String(s) => SpaceSetting::Path(s.clone()),
            _ => {
                return Err(ShardsError::Validation(format!(
                    "[spaces].{} must be a path or false",
                    space.name()
                )))
            }
        };
        settings.push((space, setting));
    }
    let spaces = Spaces::resolve(&vault_path, &settings)?;
    let agents_dir = agents_dir(table, &vault_path)?;

    Ok(Config {
        core: CoreConfig {
            vault_path,
            agent,
            me,
            idle_timeout_s,
            timezone,
            network,
        },
        search,
        tasks,
        todoist,
        sync,
        daemon_pid: None,
        trash_policy: None,
        spaces,
        agents_dir,
    })
}

/// What `shards init` was asked to write.
#[derive(Clone, Debug)]
pub struct InitOptions {
    pub vault_path: PathBuf,
    pub agent: String,
    pub collections: Vec<String>,
    pub search_collection: Option<String>,
    pub hybrid: bool,
    pub threshold: Option<f64>,
    pub engine: String,
    pub spaces: bool,
    pub obsidian: bool,
}

impl Default for InitOptions {
    fn default() -> Self {
        InitOptions {
            vault_path: PathBuf::from("."),
            agent: "agent".to_string(),
            collections: Vec::new(),
            search_collection: None,
            hybrid: true,
            threshold: None,
            engine: "auto".to_string(),
            spaces: true,
            obsidian: false,
        }
    }
}

fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Render the config file `shards init` writes (surface.md §8.1).
pub fn render_config_toml(opts: &InitOptions) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("[core]".to_string());
    lines.push(format!(
        "vault_path = {}",
        toml_string(&opts.vault_path.to_string_lossy())
    ));
    lines.push(format!("agent = {}", toml_string(&opts.agent)));
    if opts.spaces {
        lines.push(String::new());
        lines.push("[spaces]".to_string());
        for space in Space::ALL {
            let value = if space == Space::Notes && opts.obsidian {
                ".".to_string()
            } else {
                space.default_dir().to_string()
            };
            lines.push(format!("{} = {}", space.name(), toml_string(&value)));
        }
    }
    lines.push(String::new());
    lines.push("[search]".to_string());
    lines.push(format!("hybrid = {}", opts.hybrid));
    // A non-finite floor renders as Rust's `NaN` / `inf`, which TOML refuses, so the config
    // this very command writes would be unreadable by every later command. The CLI rejects
    // one first; this is the second lock on the same door.
    if let Some(t) = opts.threshold.filter(|t| t.is_finite()) {
        lines.push(format!("threshold = {t}"));
    }
    if let Some(c) = opts.search_collection.as_ref().filter(|c| !c.is_empty()) {
        lines.push(format!("collection = {}", toml_string(c)));
    }
    if opts.engine != "auto" {
        lines.push(format!("engine = {}", toml_string(&opts.engine)));
    }
    lines.push(String::new());
    lines.push("[tasks]".to_string());
    let roster: Vec<String> = opts.collections.iter().map(|c| toml_string(c)).collect();
    lines.push(format!("collections = [{}]", roster.join(", ")));
    lines.push(String::new());
    lines.join("\n")
}

/// What a change of `[core].vault_path` would not take along: a link to a hub or to Todoist,
/// a search index of the old folder, and spaces that live by their own path. Empty when the whole vault moves with that one key.
pub fn pinned_outside_vault(config_text: &str) -> Result<Vec<String>> {
    let table: toml::Table = config_text
        .parse()
        .map_err(|e| ShardsError::Validation(format!("invalid config: {e}")))?;
    let section = |name: &str| table.get(name).and_then(toml::Value::as_table);
    let mut pinned = Vec::new();
    if section("sync")
        .and_then(|sync| table_str(sync, "hub"))
        .is_some_and(|hub| !hub.trim().is_empty())
    {
        pinned.push("[sync] links it to a hub".to_string());
    }
    // A bare table syncs too: `background` defaults to true.
    if section("todoist").is_some_and(|todoist| {
        todoist.get("background").and_then(toml::Value::as_bool) != Some(false)
            && todoist
                .get("interval_secs")
                .and_then(toml::Value::as_integer)
                != Some(0)
    }) {
        pinned.push("[todoist] syncs it with Todoist".to_string());
    }
    if section("search")
        .and_then(|search| table_str(search, "collection"))
        .is_some_and(|collection| !collection.trim().is_empty())
    {
        pinned.push("[search].collection is an index of this folder".to_string());
    }
    for space in Space::ALL {
        let path = section("spaces").and_then(|spaces| table_str(spaces, space.name()));
        if path.is_some_and(|path| leaves_the_vault(path.trim())) {
            pinned.push(format!(
                "[spaces].{} is a full path or points outside it",
                space.name()
            ));
        }
    }
    Ok(pinned)
}

/// Whether a `[spaces]` path names a place that does not move with the vault folder.
fn leaves_the_vault(path: &str) -> bool {
    let path = expand_user(path);
    let mut depth = 0_usize;
    path.is_absolute()
        || path.components().any(|part| match part {
            std::path::Component::ParentDir => match depth.checked_sub(1) {
                Some(up) => {
                    depth = up;
                    false
                }
                None => true,
            },
            std::path::Component::Normal(_) => {
                depth += 1;
                false
            }
            _ => false,
        })
}

/// The config [`create_first_config`] wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstConfig {
    /// `[core].me`, and the id of the one `[[members]]` row.
    pub member_id: String,
    /// The exact text written, so a caller can undo only its own file.
    pub contents: String,
}

/// Longest id made from a name; it also names files (scratch, locks).
const MAX_MEMBER_ID_CHARS: usize = 64;

/// Set up a machine with no config: create the vault folder and write what `shards init` writes,
/// plus the person as `[core].me` and a human `[[members]]` row. Never replaces a config file.
pub fn create_first_config(cfg_path: &Path, vault: &Path, name: &str) -> Result<FirstConfig> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ShardsError::validation("enter your name"));
    }
    if name.chars().any(char::is_control) {
        return Err(ShardsError::validation(
            "a name cannot contain line breaks or control characters",
        ));
    }
    let vault_text = vault
        .to_str()
        .filter(|v| !v.chars().any(char::is_control))
        .ok_or_else(|| ShardsError::validation("the vault folder path has unusable characters"))?;
    let vault = expand_user(vault_text);
    if !vault.is_absolute() {
        return Err(ShardsError::validation(
            "the vault folder must be a full path",
        ));
    }
    let exists =
        || ShardsError::Validation(format!("config already exists at {}", cfg_path.display()));
    // Checked early so a refusal creates nothing; `create_new` below is what guarantees it.
    if cfg_path.symlink_metadata().is_ok() {
        return Err(exists());
    }

    // Ids follow the ASCII slug used elsewhere; the display name keeps what was typed.
    let slug: String = crate::text::slugify(name)
        .chars()
        .take(MAX_MEMBER_ID_CHARS)
        .collect();
    let slug = slug.trim_end_matches('-');
    let member_id = if slug.is_empty() { "me" } else { slug }.to_string();

    let base = render_config_toml(&InitOptions {
        vault_path: vault.clone(),
        ..InitOptions::default()
    });
    let mut doc = base
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| ShardsError::validation(e.to_string()))?;
    if let Some(core) = doc
        .get_mut("core")
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        core.insert("me", toml_edit::value(member_id.as_str()));
    }
    let mut member = toml_edit::Table::new();
    member.insert("id", toml_edit::value(member_id.as_str()));
    member.insert("name", toml_edit::value(name));
    member.insert("kind", toml_edit::value("human"));
    let mut members = toml_edit::ArrayOfTables::new();
    members.push(member);
    doc.insert("members", toml_edit::Item::ArrayOfTables(members));
    let contents = doc.to_string();

    std::fs::create_dir_all(&vault)?;
    let table = contents
        .parse::<toml::Table>()
        .map_err(|e| ShardsError::validation(e.to_string()))?;
    from_table(&table, Some(&vault))?;
    if !crate::storage::atomic::create_new(cfg_path, &contents)? {
        return Err(exists());
    }
    Ok(FirstConfig {
        member_id,
        contents,
    })
}

#[cfg(test)]
pub mod test_support {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    /// A config rooted at `vault` with the default space layout and agent `test-agent`.
    pub fn config_for(vault: &Path) -> Config {
        let spaces = Spaces::resolve(vault, &[]).expect("default spaces resolve");
        Config {
            core: CoreConfig {
                vault_path: crate::storage::realpath(vault),
                agent: Some("test-agent".to_string()),
                me: None,
                idle_timeout_s: 300,
                timezone: Zone::System,
                network: NetworkConfig::default(),
            },
            search: SearchConfig::default(),
            tasks: TasksConfig::default(),
            todoist: None,
            sync: SyncConfig::default(),
            daemon_pid: None,
            trash_policy: None,
            spaces,
            agents_dir: Some(crate::storage::realpath(vault).join("agents")),
        }
    }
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

    fn parse(text: &str) -> Result<Config> {
        let table: toml::Table = text.parse().unwrap();
        from_table(&table, None)
    }

    #[test]
    fn vault_aliases_have_a_precedence_order() {
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().display();
        let cfg = parse(&format!("[core]\npath = \"{v}\"\n")).unwrap();
        assert_eq!(cfg.vault(), crate::storage::realpath(dir.path()));
        let cfg = parse(&format!("[core]\ntolaria_path = \"{v}\"\n")).unwrap();
        assert_eq!(cfg.vault(), crate::storage::realpath(dir.path()));
        let cfg = parse(&format!(
            "[core]\nvault_path = \"{v}\"\npath = \"/nope\"\ntolaria_path = \"/nope2\"\n"
        ))
        .unwrap();
        assert_eq!(cfg.vault(), crate::storage::realpath(dir.path()));
    }

    #[test]
    fn threshold_explicitness_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().display();
        let cfg = parse(&format!("[core]\nvault_path = \"{v}\"\n")).unwrap();
        assert!(!cfg.search.threshold_explicit);
        assert!((cfg.search.threshold - 0.65).abs() < f64::EPSILON);
        let cfg = parse(&format!(
            "[core]\nvault_path = \"{v}\"\n[search]\nthreshold = 0.4\n"
        ))
        .unwrap();
        assert!(cfg.search.threshold_explicit);
        assert!((cfg.search.threshold - 0.4).abs() < f64::EPSILON);
    }

    #[test]
    fn a_hub_address_needs_tls_unless_it_is_loopback() {
        for good in [
            "https://hub.example.com/",
            "http://127.0.0.1:8787",
            "http://localhost",
            "http://[::1]:1",
        ] {
            assert_eq!(hub_url(good).unwrap(), good.trim_end_matches('/'), "{good}");
        }
        for bad in [
            "",
            "hub.example",
            "http://hub.example",
            "https://",
            "http://localhost.evil.example",
            "http://127.0.0.1@evil.example",
            "https://a b",
            "ftp://127.0.0.1",
        ] {
            assert!(hub_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_time_zone_is_an_iana_name_or_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().display();
        let with = |line: &str| parse(&format!("[core]\nvault_path = \"{v}\"\n{line}\n"));
        assert_eq!(with("").unwrap().zone(), Zone::System);
        assert_eq!(
            with("timezone = \"Europe/Berlin\"").unwrap().zone(),
            Zone::Named(chrono_tz::Europe::Berlin)
        );
        for raw in ["\"Berlin time\"", "\"\"", "1"] {
            let err = with(&format!("timezone = {raw}")).unwrap_err();
            assert_eq!(err.code(), 2, "{raw}");
            assert!(err.to_string().contains("timezone"), "{raw}: {err}");
        }
    }

    #[test]
    fn the_core_idle_timeout_is_a_non_negative_integer_or_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().display();
        let cfg = parse(&format!("[core]\nvault_path = \"{v}\"\n")).unwrap();
        assert_eq!(
            cfg.core.idle_timeout_s, 300,
            "absent leaves the core's default"
        );
        for (raw, want) in [("0", 0), ("1", 1), ("300", 300)] {
            let cfg = parse(&format!(
                "[core]\nvault_path = \"{v}\"\nidle_timeout_s = {raw}\n"
            ))
            .unwrap();
            assert_eq!(cfg.core.idle_timeout_s, want, "{raw}");
        }
        for raw in ["-1", "1.5", "\"120\"", "true"] {
            let err = parse(&format!(
                "[core]\nvault_path = \"{v}\"\nidle_timeout_s = {raw}\n"
            ))
            .unwrap_err();
            assert_eq!(err.code(), 2, "{raw}");
            assert!(err.to_string().contains("idle_timeout_s"), "{raw}: {err}");
        }
    }

    #[test]
    fn the_network_table_defaults_to_off_and_rejects_bad_values() {
        // The environment overlay is exercised by the host's service_network tests, which
        // control the daemon's environment; these cases read the file alone.
        if std::env::var_os(ENV_CORE_BIND).is_some() || std::env::var_os(ENV_CORE_EXPOSE).is_some()
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().display();
        let cfg = parse(&format!("[core]\nvault_path = \"{v}\"\n")).unwrap();
        assert_eq!(cfg.core.network, NetworkConfig::default());
        assert!(!cfg.core.network.tailnet);
        assert_eq!(cfg.core.network.bind, "tailscale");
        assert_eq!(cfg.core.network.port, 7878);

        let cfg = parse(&format!(
            "[core]\nvault_path = \"{v}\"\n[core.network]\nexpose = \"tailnet\"\n\
             bind = \"100.101.102.103\"\nport = 0\ntoken_file = \"/etc/shards/core.token\"\n\
             scopes = [\"read\", \"write\"]\nactor = \"lennard\"\n"
        ))
        .unwrap();
        assert_eq!(
            cfg.core.network,
            NetworkConfig {
                tailnet: true,
                bind: "100.101.102.103".into(),
                port: 0,
                token_file: Some(PathBuf::from("/etc/shards/core.token")),
                write: true,
                actor: Some("lennard".into()),
            }
        );
        let cfg = parse(&format!(
            "[core]\nvault_path = \"{v}\"\n[core.network]\ntoken_file = \"\"\nactor = \"\"\n"
        ))
        .unwrap();
        assert_eq!(cfg.core.network.token_file, None, "empty means the default");
        assert_eq!(cfg.core.network.actor, None);

        for (raw, needle) in [
            ("expose = \"on\"", "expose"),
            ("expose = true", "expose"),
            ("port = 70000", "port"),
            ("port = -1", "port"),
            ("port = \"7878\"", "port"),
            ("scopes = [\"admin\"]", "scopes"),
            ("scopes = [\"write\"]", "scopes"),
            ("scopes = \"read\"", "scopes"),
            ("token_file = \"relative.token\"", "token_file"),
            ("actor = 7", "actor"),
        ] {
            let err = parse(&format!(
                "[core]\nvault_path = \"{v}\"\n[core.network]\n{raw}\n"
            ))
            .unwrap_err();
            assert_eq!(err.code(), 2, "{raw}");
            assert!(err.to_string().contains(needle), "{raw}: {err}");
        }
        assert_eq!(value_kind("core.network.expose"), Some(ValueKind::Str));
        assert_eq!(value_kind("core.network.scopes"), Some(ValueKind::Strings));
        assert_eq!(value_kind("core.network.port"), Some(ValueKind::UInt));
    }

    #[test]
    fn unknown_tables_and_keys_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = parse(&format!(
            "[core]\nvault_path = \"{}\"\nfuture = 1\n[daemon]\nsocket = \"x\"\n",
            dir.path().display()
        ))
        .unwrap();
        assert_eq!(cfg.vault(), crate::storage::realpath(dir.path()));
    }

    #[test]
    fn a_non_directory_vault_is_a_validation_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not-a-dir");
        std::fs::write(&file, "x").unwrap();
        let err = parse(&format!("[core]\nvault_path = \"{}\"\n", file.display())).unwrap_err();
        assert_eq!(err.code(), 2);
        assert!(err
            .to_string()
            .starts_with("[core].vault_path is not a directory: "));
    }

    #[test]
    fn missing_config_reports_the_three_line_text() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.toml");
        let err = load_config(Some(&missing), None).unwrap_err();
        assert_eq!(err.code(), 2);
        assert!(err.to_string().starts_with("shards: no config found at "));
        assert_eq!(err.to_string().lines().count(), 3);
    }

    #[test]
    fn spaces_table_disables_and_redirects() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = parse(&format!(
            "[core]\nvault_path = \"{}\"\n[spaces]\nnotes = \".\"\nscratch = false\n",
            dir.path().display()
        ))
        .unwrap();
        assert_eq!(
            cfg.root(Space::Notes).unwrap(),
            crate::storage::realpath(dir.path())
        );
        assert!(!cfg.spaces.enabled(Space::Scratch));
    }

    #[test]
    fn members_widen_collections_and_never_switch_validation_on() {
        let dir = tempfile::tempdir().unwrap();
        let with = |collections: &str| {
            let text = format!(
                "[core]\nvault_path = \"{}\"\n[tasks]\ncollections = {collections}\n\
                 [[members]]\nid = \"flights-agent\"\nkind = \"agent\"\n",
                dir.path().display()
            );
            from_table(&text.parse().unwrap(), None).unwrap()
        };
        let owner = |cfg: &Config, name| crate::domain::owner::validate_owner(cfg, Some(name));
        let listed = with("[\"alice\"]");
        owner(&listed, "flights-agent").unwrap();
        owner(&listed, "alice").unwrap();
        assert!(owner(&listed, "ghost").is_err());
        owner(&with("[]"), "ghost").unwrap();
    }

    #[test]
    fn a_member_edit_does_not_ask_for_a_rebind() {
        let dir = tempfile::tempdir().unwrap();
        let binding = |member: &str| {
            let text = format!(
                "[core]\nvault_path = \"{}\"\n[tasks]\ncollections = [\"a\"]\n\
                 [[members]]\nid = \"{member}\"\n",
                dir.path().display()
            );
            let cfg = from_table(&text.parse().unwrap(), None).unwrap();
            cfg.binding_id(Path::new("/config.toml"))
        };
        assert_eq!(binding("b"), binding("c"));
    }

    #[test]
    fn a_bad_member_entry_or_field_is_skipped_with_its_position() {
        let dir = tempfile::tempdir().unwrap();
        let load = |members: &str| {
            let text = format!(
                "[core]\nvault_path = \"{}\"\n{members}\n",
                dir.path().display()
            );
            from_table(&text.parse().unwrap(), None).unwrap().tasks
        };
        let second =
            |entry: &str| load(&format!("[[members]]\nid = \"a\"\n[[members]]\n{entry}\n"));
        for (entry, ids, warning) in [
            (
                "id = \"b\"\nkind = \"robot\"",
                &["a", "b"][..],
                "kind must be human or agent; kind ignored",
            ),
            (
                "id = \"b\"\ncolor = \"#fff\"",
                &["a", "b"],
                "color must be #RRGGBB; color ignored",
            ),
            (
                "id = \"b\"\ncolor = \"red\"",
                &["a", "b"],
                "color must be #RRGGBB; color ignored",
            ),
            ("id = \" \"", &["a"], "id is required; entry skipped"),
            ("name = \"B\"", &["a"], "id is required; entry skipped"),
            ("id = \"a\"", &["a"], "id is used twice; entry skipped"),
        ] {
            let tasks = second(entry);
            assert_eq!(tasks.members, ids, "{entry}");
            assert_eq!(
                tasks.member_warnings,
                [format!("[[members]] entry 2: {warning}")],
                "{entry}"
            );
        }
        let table = load("[members]\nid = \"a\"");
        assert!(table.members.is_empty());
        assert_eq!(
            table.member_warnings,
            ["[[members]] must be a list of tables; ignored"]
        );
    }

    #[test]
    fn the_first_config_round_trips_the_person_and_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("home/config.toml");
        let vault = dir.path().join("new/vault");
        let made = create_first_config(&cfg_path, &vault, "  Ada Lovelace ").unwrap();
        assert_eq!(made.member_id, "ada-lovelace");
        assert!(vault.is_dir(), "a missing vault folder is created");
        assert_eq!(made.contents, std::fs::read_to_string(&cfg_path).unwrap());

        let cfg = load_config(Some(&cfg_path), Some(&vault)).unwrap();
        assert_eq!(cfg.core.me.as_deref(), Some("ada-lovelace"));
        assert!(cfg.tasks.collections.is_empty());
        crate::domain::owner::validate_owner(&cfg, Some("ada-lovelace")).unwrap();

        let table: toml::Table = made.contents.parse().unwrap();
        assert_eq!(
            table["core"]["vault_path"].as_str(),
            Some(vault.to_str().unwrap())
        );
        let member = &table["members"].as_array().unwrap()[0];
        assert_eq!(member["id"].as_str(), Some("ada-lovelace"));
        assert_eq!(member["name"].as_str(), Some("Ada Lovelace"));
        assert_eq!(member["kind"].as_str(), Some("human"));
        for space in Space::ALL {
            assert_eq!(
                table["spaces"][space.name()].as_str(),
                Some(space.default_dir())
            );
        }
    }

    #[test]
    fn the_first_config_never_replaces_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        std::fs::write(&cfg_path, "not even toml [").unwrap();
        let vault = dir.path().join("vault");
        let err = create_first_config(&cfg_path, &vault, "Ada").unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&cfg_path).unwrap(),
            "not even toml ["
        );
        assert!(!vault.exists(), "a refused setup creates nothing");

        let dangling = dir.path().join("link.toml");
        std::os::unix::fs::symlink(dir.path().join("gone"), &dangling).unwrap();
        create_first_config(&dangling, &vault, "Ada").unwrap_err();
        assert!(!dir.path().join("gone").exists());
    }

    #[test]
    fn a_name_is_escaped_and_cannot_add_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        let name = r#"Ada "The \ Countess" [core]"#;
        let made = create_first_config(&cfg_path, &dir.path().join("v"), name).unwrap();
        let table: toml::Table = made.contents.parse().unwrap();
        assert_eq!(table["members"][0]["name"].as_str(), Some(name));
        assert_eq!(made.member_id, "ada-the-countess-core");
    }

    #[test]
    fn a_name_without_latin_letters_still_gets_an_id() {
        let dir = tempfile::tempdir().unwrap();
        let made = create_first_config(
            &dir.path().join("config.toml"),
            &dir.path().join("v"),
            "Мария",
        )
        .unwrap();
        assert_eq!(made.member_id, "me");
    }

    #[test]
    fn bad_names_and_folders_are_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        let vault = dir.path().join("v");
        for name in ["", "   ", "Ada\nLovelace", "Ada\u{0}", "Ada\tL"] {
            create_first_config(&cfg_path, &vault, name).unwrap_err();
        }
        let file = dir.path().join("a-file");
        std::fs::write(&file, "x").unwrap();
        for folder in [
            PathBuf::new(),
            PathBuf::from("relative/vault"),
            dir.path().join("line\nbreak"),
            file,
        ] {
            create_first_config(&cfg_path, &folder, "Ada").unwrap_err();
        }
        assert!(!cfg_path.exists());
        assert!(!vault.exists());
    }

    fn left_behind(extra: &str) -> Vec<String> {
        pinned_outside_vault(&format!("[core]\nvault_path = \"/v\"\n{extra}")).unwrap()
    }

    #[test]
    fn a_plain_vault_can_move() {
        for extra in [
            "",
            "[spaces]\nnotes = \".\"\ntasks = \"work/tasks\"\nscratch = false\nassets = true\nmemories = \"a/../memories\"\n",
            "[sync]\n",
            "[sync]\nhub = \"  \"\ndevice = \"abc\"\n",
            "[search]\nhybrid = true\n",
            "[search]\ncollection = \"  \"\n",
            "[todoist]\nbackground = false\nprojects = [\"Work\"]\n",
            "[todoist]\ninterval_secs = 0\n",
        ] {
            assert_eq!(left_behind(extra), Vec::<String>::new(), "{extra}");
        }
    }

    #[test]
    fn links_and_outside_spaces_keep_a_vault_where_it_is() {
        for (extra, named) in [
            ("[sync]\nhub = \"https://hub.example\"\n", "[sync]"),
            ("[todoist]\n", "[todoist]"),
            ("[todoist]\nprojects = []\n", "[todoist]"),
            ("[search]\ncollection = \"brain\"\n", "[search].collection"),
            (
                "[todoist]\nbackground = true\ninterval_secs = 300\n",
                "[todoist]",
            ),
            ("[spaces]\nnotes = \"/elsewhere\"\n", "[spaces].notes"),
            ("[spaces]\ntasks = \"/v/tasks\"\n", "[spaces].tasks"),
            ("[spaces]\nassets = \"~/assets\"\n", "[spaces].assets"),
            ("[spaces]\nscratch = \"../v/scratch\"\n", "[spaces].scratch"),
            ("[spaces]\nmemories = \"a/../../m\"\n", "[spaces].memories"),
        ] {
            let found = left_behind(extra);
            assert_eq!(found.len(), 1, "{extra}: {found:?}");
            assert!(found[0].contains(named), "{extra}: {found:?}");
        }
        assert_eq!(
            left_behind(
                "[sync]\nhub = \"https://h\"\n[todoist]\nprojects = []\n[spaces]\nnotes = \"/n\"\n"
            )
            .len(),
            3
        );
        pinned_outside_vault("[broken").unwrap_err();
    }

    #[test]
    fn rendered_config_matches_the_documented_shape() {
        let opts = InitOptions {
            vault_path: PathBuf::from("/v"),
            agent: "a".into(),
            collections: vec!["a".into(), "b".into()],
            ..InitOptions::default()
        };
        let text = render_config_toml(&opts);
        assert_eq!(
            text,
            "[core]\nvault_path = \"/v\"\nagent = \"a\"\n\n[spaces]\nnotes = \"notes\"\n\
             tasks = \"tasks\"\nmemories = \"memories\"\nscratch = \"scratch\"\nassets = \"assets\"\n\n\
             [search]\nhybrid = true\n\n[tasks]\ncollections = [\"a\", \"b\"]\n"
        );
        assert!(
            !text.contains("threshold"),
            "threshold is omitted when unset"
        );
        let parsed: toml::Table = text.parse().unwrap();
        assert!(parsed.contains_key("core"));
    }

    #[test]
    fn rendered_config_honours_every_switch() {
        let opts = InitOptions {
            vault_path: PathBuf::from("/v"),
            agent: "a\"b".into(),
            search_collection: Some("c".into()),
            threshold: Some(0.4),
            engine: "builtin".into(),
            hybrid: false,
            spaces: false,
            obsidian: false,
            collections: vec![],
        };
        let text = render_config_toml(&opts);
        assert!(text.contains("agent = \"a\\\"b\""));
        assert!(text.contains("hybrid = false"));
        assert!(text.contains("threshold = 0.4"));
        assert!(text.contains("collection = \"c\""));
        assert!(text.contains("engine = \"builtin\""));
        assert!(!text.contains("[spaces]"));
        assert!(text.contains("collections = []"));
    }

    #[test]
    fn obsidian_points_notes_at_the_vault_root() {
        let opts = InitOptions {
            obsidian: true,
            ..InitOptions::default()
        };
        assert!(render_config_toml(&opts).contains("notes = \".\""));
    }
}
