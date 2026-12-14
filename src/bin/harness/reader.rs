use super::state::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use shards::{
    config::{self, Config},
    core_client::{input_capability, CoreClient, DEFAULT_DEADLINE},
    core_connection::{client_error, connect},
    mcp::ToolProfile,
    ShardsError,
};
use std::{
    cell::{Cell, OnceCell},
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The canonical task fields the receipt policy consumes from one daemon snapshot.
#[derive(Deserialize)]
pub struct TaskSnapshot {
    pub id: String,
    status: Option<String>,
    pub owner: Option<String>,
    pub claimed_by: Option<String>,
    #[serde(default)]
    parent: Value,
    tags: Option<Vec<String>>,
    pub body: String,
}

impl TaskSnapshot {
    // Older Markdown may omit status/tags or store them as null. The canonical
    // task-get result preserves that frontmatter; the guard uses task model defaults.
    pub fn status(&self) -> &str {
        self.status.as_deref().unwrap_or("open")
    }

    pub fn has_tag(&self, name: &str) -> bool {
        self.tags
            .as_ref()
            .is_some_and(|tags| tags.iter().any(|tag| tag == name))
    }

    pub fn has_parent(&self) -> bool {
        match &self.parent {
            Value::String(value) => !value.is_empty(),
            Value::Number(value) => value.is_i64() || value.is_u64(),
            Value::Bool(_) => true,
            _ => false,
        }
    }
}

/// Config selects the enrolled vault. Hooks read all task evidence from that vault's daemon.
pub struct Reader {
    pub selected: Result<Config>,
    pub ambient: Result<Config>,
    path: PathBuf,
    binding: OnceCell<(CoreClient, BTreeSet<String>)>,
    started: Cell<Instant>,
    core_down: Cell<bool>,
}
impl Reader {
    pub fn load(path: &Path) -> Self {
        let selected = (|| {
            let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            let table: toml::Table = text.parse::<toml::Table>().map_err(|e| e.to_string())?;
            let core = table
                .get("core")
                .and_then(toml::Value::as_table)
                .ok_or("missing core configuration")?;
            let vault = ["vault_path", "path", "tolaria_path"]
                .iter()
                .find_map(|key| core.get(*key).and_then(toml::Value::as_str))
                .ok_or("missing enrolled vault path")?;
            let vault = shards::spaces::expand_user(vault);
            config::from_table(&table, Some(&vault)).map_err(|e| e.to_string())
        })();
        let ambient = config::load_config(None, None).map_err(|e| e.to_string());
        Self::new(path, selected, ambient)
    }
    pub fn new(path: &Path, selected: Result<Config>, ambient: Result<Config>) -> Self {
        Self {
            selected,
            ambient,
            path: path.into(),
            binding: OnceCell::new(),
            started: Cell::new(Instant::now()),
            core_down: Cell::new(false),
        }
    }
    pub fn begin_event(&self) {
        self.started.set(Instant::now());
        self.core_down.set(false);
    }
    fn remaining(&self) -> Result<Duration> {
        DEFAULT_DEADLINE.checked_sub(self.started.get().elapsed())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| format!("daemon did not verify enrolled vault {} within five seconds; check shards daemon status", self.path.display()))
    }
    fn binding(&self) -> Result<&(CoreClient, BTreeSet<String>)> {
        if self.binding.get().is_none() {
            let vault = self.config()?.vault();
            let client = connect(vault, &self.path).map_err(|e| self.core_error(vault, e))?;
            let ops = client
                .clone()
                .with_deadline(self.remaining()?)
                .mcp_capabilities(ToolProfile::All)
                .map_err(|e| self.core_error(vault, client_error(e)))?;
            let _ = self.binding.set((client, ops));
        }
        self.binding
            .get()
            .ok_or_else(|| "daemon session unavailable".to_string())
    }
    fn read(&self, name: &str, optional: &[&str], arguments: Value) -> Result<Value> {
        let (client, ops) = self.binding()?;
        if !ops.contains(name)
            || optional
                .iter()
                .any(|key| !ops.contains(&input_capability(name, key)))
        {
            return Err(format!("daemon does not support the required {name} read"));
        }
        client
            .clone()
            .with_deadline(self.remaining()?)
            .call_mcp(
                name,
                &arguments,
                self.config()?.agent(),
                ToolProfile::All,
                None,
            )
            .map(|r| r.value)
            .map_err(|e| {
                format!(
                    "{}: {e}; check shards daemon status",
                    client.endpoint().display()
                )
            })
    }
    /// Whether the last failure was that no daemon answers for the enrolled vault.
    pub fn core_unavailable(&self) -> bool {
        self.core_down.get()
    }
    /// A daemon that cannot be reached becomes a `core_unavailable` envelope naming the socket
    /// the harness dialled, the daemon the manifest records and the fix. Any other daemon
    /// failure keeps its own message.
    fn core_error(&self, vault: &Path, error: ShardsError) -> String {
        if !matches!(
            error,
            ShardsError::CoreUnavailable(_)
                | ShardsError::CoreSpawn(_)
                | ShardsError::CoreTimeout(_)
        ) {
            return error.to_string();
        }
        self.core_down.set(true);
        let socket = CoreClient::new(vault)
            .ok()
            .map(|client| client.endpoint().display().to_string());
        let pid = shards::core_spawn::state_dir(&shards::storage::realpath(vault))
            .and_then(|dir| std::fs::read_to_string(dir.join("core.json")).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|manifest| manifest.get("pid").and_then(Value::as_u64));
        let alive = |pid: u64| {
            i32::try_from(pid)
                .ok()
                .and_then(rustix::process::Pid::from_raw)
                .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
        };
        let daemon = match pid {
            Some(pid) if alive(pid) => format!("daemon pid {pid} does not answer"),
            Some(pid) => format!("no daemon is running (stale manifest names pid {pid})"),
            None => "no daemon is running".to_string(),
        };
        let mut envelope =
            shards::cli::out::error_envelope(&ShardsError::CoreUnavailable(format!(
                "no daemon answers for enrolled vault {}: {daemon}; socket {}; {error}",
                vault.display(),
                socket.as_deref().unwrap_or("unknown"),
            )));
        envelope["next_action"] = json!("run `shards daemon start`, then retry");
        envelope["socket"] = json!(socket);
        envelope["pid"] = json!(pid);
        envelope["fix"] = json!("shards daemon start");
        envelope.to_string()
    }
    pub fn config(&self) -> Result<&Config> {
        self.selected.as_ref().map_err(Clone::clone)
    }
    pub fn context(&self) -> Result<(PathBuf, String)> {
        let cfg = self.config()?;
        let actor = cfg
            .agent()
            .filter(|v| !v.trim().is_empty())
            .ok_or("effective config needs an acting identity")?;
        self.binding()?;
        Ok((cfg.vault().to_path_buf(), actor.into()))
    }
    pub fn check_ambient(&self, path: &Path) -> Result<()> {
        let selected = shards::cli::admin::effective_config(self.config()?, path);
        let ambient = shards::cli::admin::effective_config(
            self.ambient.as_ref().map_err(Clone::clone)?,
            &config::resolve_config_path(None),
        );
        for key in ["core", "spaces", "sandbox"] {
            if selected.get(key) != ambient.get(key) {
                return Err(format!("MCP and guard contexts differ. Launch the host with SHARDS_CONFIG_PATH={} and reconnect Shards MCP before work", path.display()));
            }
        }
        Ok(())
    }
    pub fn task(&self, id: &str) -> Result<TaskSnapshot> {
        let task: TaskSnapshot =
            serde_json::from_value(self.read("shards_task_get", &[], json!({"id":id}))?)
                .map_err(|e| format!("invalid daemon task snapshot: {e}"))?;
        if task.id != id {
            return Err(format!("daemon returned a different task for {id}"));
        }
        Ok(task)
    }
    pub fn startup(&self) -> Result<Value> {
        self.read(
            "shards_session_start",
            &["meta_only"],
            json!({"meta_only": true}),
        )
    }
}
