//! `shards install`: register the Shards plugin with the agents on this machine.
//!
//! It writes one local marketplace per host under `~/.shards/plugin/` from skills embedded in
//! this binary, then registers it through the host's own `plugin` commands. Everything runs in
//! the CLI process; the daemon is never involved.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value as Json};

use crate::cli::{out, InstallArgs};
use crate::config;
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};

mod local;

const MARKETPLACE: &str = "shards-install";
const PLUGIN_ID: &str = "shards@shards-install";
/// Holds the digest of the files a host last registered, so a failed registration is retried.
const STAMP: &str = ".registered";
const DESCRIPTION: &str = "Shared tasks and memory for people and agents.";
const SKILLS: [(&str, &str); 2] = [
    (
        "shards",
        include_str!("../../plugins/shards/skills/shards/SKILL.md"),
    ),
    (
        "using-shards",
        include_str!("../../plugins/shards/skills/using-shards/SKILL.md"),
    ),
];

/// `shards install`. Exit 1 when a host's own command failed.
pub fn run(ctx: &mut Ctx, args: InstallArgs) -> Result<i32> {
    ctx.coalesce(args.out.json, args.out.quiet, None);
    match args.local.as_deref() {
        Some(dir) => local::run(ctx, dir, args.dry_run, args.undo),
        None => agents(ctx, &args),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Claude,
    Codex,
}

impl Host {
    const ALL: [Host; 2] = [Host::Claude, Host::Codex];

    /// The `--agents` value and the program name on PATH.
    fn name(self) -> &'static str {
        match self {
            Host::Claude => "claude",
            Host::Codex => "codex",
        }
    }

    /// The `$SHARDS_AGENT` identity its server runs as.
    fn identity(self) -> &'static str {
        match self {
            Host::Claude => "claude-code",
            Host::Codex => "codex",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Host::Claude => "Claude Code",
            Host::Codex => "Codex",
        }
    }
}

/// What happened, or would happen, for one host.
struct Report {
    host: Host,
    status: &'static str,
    details: Vec<String>,
    /// Why it failed, repeated on stderr.
    error: Option<String>,
    /// The config its server runs with.
    config: Option<PathBuf>,
}

impl Report {
    fn new(host: Host, status: &'static str) -> Report {
        Report {
            host,
            status,
            details: Vec::new(),
            error: None,
            config: None,
        }
    }

    fn failed(mut self, why: String) -> Report {
        self.details.push(why.clone());
        self.error = Some(why);
        self
    }

    fn with(mut self, detail: impl Into<String>) -> Report {
        self.details.push(detail.into());
        self
    }

    fn headline(&self, dry_run: bool) -> &'static str {
        match self.status {
            "installed" if dry_run => "would install",
            "updated" if dry_run => "would update",
            "removed" if dry_run => "would remove",
            "installed" => "installed plugin shards@shards-install",
            "updated" => "updated plugin shards@shards-install",
            "removed" => "removed",
            "unchanged" => "already installed, nothing to change",
            "missing" => "not found on PATH",
            "foreign" => "left alone",
            "absent" => "nothing to remove",
            "skipped" => "not selected",
            "kept" => "not removed",
            _ => "failed",
        }
    }
}

fn agents(ctx: &mut Ctx, args: &InstallArgs) -> Result<i32> {
    let home = dirs::home_dir()
        .ok_or_else(|| ShardsError::validation("cannot find the home directory"))?;
    let wanted: Vec<Host> = Host::ALL
        .into_iter()
        .filter(|h| args.agents.is_empty() || args.agents.iter().any(|a| a == h.name()))
        .collect();
    let found: Vec<(Host, Option<PathBuf>)> = wanted
        .into_iter()
        .map(|h| (h, which::which(h.name()).ok()))
        .collect();
    let present: Vec<Host> = found
        .iter()
        .filter_map(|(h, bin)| bin.as_ref().map(|_| *h))
        .collect();
    let interactive = args.agents.is_empty()
        && !args.undo
        && !ctx.is_machine()
        && !present.is_empty()
        && std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal();
    let selected = if interactive {
        choose(&present)?
    } else {
        present.clone()
    };

    let setup = if args.undo || selected.is_empty() {
        None
    } else {
        Some(Setup {
            command: utf8(&shards_mcp()?)?,
            chosen: chosen_config(ctx)?,
        })
    };
    let mut reports = Vec::new();
    for (host, bin) in &found {
        let dir = plugin_dir(&home, *host);
        let report = match (bin, &setup) {
            (None, _) if args.undo && dir.exists() => Report::new(*host, "kept").with(format!(
                "{} is not on PATH, so {} stays registered and in place",
                host.name(),
                dir.display()
            )),
            (None, _) => Report::new(*host, "missing"),
            (Some(_), _) if !selected.contains(host) && !args.undo => Report::new(*host, "skipped"),
            (Some(bin), setup) => {
                let cli = HostCli {
                    host: *host,
                    bin: bin.clone(),
                    dry_run: args.dry_run,
                    log: Vec::new(),
                };
                match setup {
                    Some(setup) => cli.install(&dir, &setup.server(*host, &dir)),
                    None => cli.undo(&home, &dir),
                }
            }
        };
        reports.push(report);
    }

    let notes = if args.undo {
        undo_notes(&reports, args.dry_run)
    } else {
        install_notes(ctx, &reports, args.dry_run)
    };
    for report in &reports {
        if let Some(why) = &report.error {
            out::err_line(&format!("error: {}: {why}", report.host.name()));
        }
    }
    let failed = reports.iter().any(|r| r.status == "failed");
    emit(
        ctx,
        args,
        &reports,
        &notes,
        present.is_empty() && !args.undo,
    );
    Ok(i32::from(failed))
}

/// List the agents found, all selected; typed numbers deselect.
fn choose(present: &[Host]) -> Result<Vec<Host>> {
    let mut err = std::io::stderr();
    writeln!(err, "Agents found, all selected:")?;
    for (number, host) in present.iter().enumerate() {
        writeln!(err, "  {}) {}", number + 1, host.label())?;
    }
    write!(err, "Press Enter to accept, or type numbers to deselect: ")?;
    err.flush()?;
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer)? == 0 {
        return Err(ShardsError::Aborted);
    }
    deselect(present, &answer)
}

fn deselect(present: &[Host], answer: &str) -> Result<Vec<Host>> {
    let mut keep = vec![true; present.len()];
    for word in answer
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
    {
        let slot = word
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| keep.get_mut(n));
        match slot {
            Some(slot) => *slot = false,
            None => {
                return Err(ShardsError::validation(format!(
                    "'{word}' is not one of the listed numbers"
                )))
            }
        }
    }
    Ok(present
        .iter()
        .zip(keep)
        .filter_map(|(host, keep)| keep.then_some(*host))
        .collect())
}

/// What every selected host's server is built from.
struct Setup {
    command: String,
    /// A config chosen on this run: `Some(None)` is the default, chosen explicitly.
    chosen: Option<Option<String>>,
}

impl Setup {
    /// The server for one host. Without a choice on this run, the earlier pin stays.
    fn server(&self, host: Host, dir: &Path) -> Server {
        let config = match &self.chosen {
            Some(chosen) => chosen.clone(),
            None => pinned_config(host, dir),
        };
        Server {
            command: self.command.clone(),
            config,
        }
    }
}

/// The MCP server the plugin starts.
struct Server {
    command: String,
    config: Option<String>,
}

impl Server {
    fn json(&self, host: Host) -> Json {
        let mut env = serde_json::Map::new();
        env.insert("SHARDS_AGENT".into(), host.identity().into());
        if let Some(config) = &self.config {
            env.insert("SHARDS_CONFIG_PATH".into(), config.as_str().into());
        }
        json!({"mcpServers": {"shards": {"command": self.command, "args": [], "env": env}}})
    }
}

fn server_file(host: Host) -> &'static str {
    match host {
        Host::Claude => "plugins/shards/.mcp.json",
        Host::Codex => "plugins/shards/mcp.json",
    }
}

/// The config an earlier run pinned into the generated server.
fn pinned_config(host: Host, dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(server_file(host))).ok()?;
    let value: Json = serde_json::from_str(&text).ok()?;
    value
        .pointer("/mcpServers/shards/env/SHARDS_CONFIG_PATH")?
        .as_str()
        .map(str::to_string)
}

/// `~/.shards/plugin/<host>`, with a suffix for a host profile other than the default one, so
/// two `CLAUDE_CONFIG_DIR`s or `CODEX_HOME`s never share files.
fn plugin_dir(home: &Path, host: Host) -> PathBuf {
    let (variable, default) = match host {
        Host::Claude => ("CLAUDE_CONFIG_DIR", ".claude"),
        Host::Codex => ("CODEX_HOME", ".codex"),
    };
    let base = home.join(".shards").join("plugin");
    let real = |p: &Path| crate::storage::realpath(&std::path::absolute(p).unwrap_or(p.into()));
    match config::env_var(variable).map(PathBuf::from) {
        Some(profile) if real(&profile) != real(&home.join(default)) => {
            let digest = crate::ids::sha256_hex(real(&profile).as_os_str().as_encoded_bytes());
            let short: String = digest.chars().take(12).collect();
            base.join(format!("{}-{short}", host.name()))
        }
        _ => base.join(host.name()),
    }
}

fn utf8(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| ShardsError::validation(format!("path is not UTF-8: {}", path.display())))
}

/// `shards-mcp` from PATH, unresolved so a package upgrade keeps working, else beside us.
fn shards_mcp() -> Result<PathBuf> {
    if let Ok(found) = which::which("shards-mcp") {
        return Ok(std::path::absolute(found)?);
    }
    let sibling = std::env::current_exe()?.with_file_name("shards-mcp");
    if sibling.is_file() {
        return Ok(sibling);
    }
    Err(ShardsError::validation(
        "shards-mcp is neither on PATH nor beside this binary; install it first",
    ))
}

/// The config chosen by flag or environment on this run. `Some(None)` is the default one.
fn chosen_config(ctx: &Ctx) -> Result<Option<Option<String>>> {
    let flag = ctx.g.config.as_deref();
    if flag.is_none() && config::env_var(config::ENV_CONFIG_PATH).is_none() {
        return Ok(None);
    }
    let chosen = std::path::absolute(config::resolve_config_path(flag))?;
    if chosen == default_config() {
        return Ok(Some(None));
    }
    Ok(Some(Some(utf8(&chosen)?)))
}

fn default_config() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".shards")
        .join("config.toml")
}

/// The files of one host's marketplace, as paths relative to its root.
fn plugin_files(host: Host, server: &Server) -> Vec<(String, String)> {
    let pretty = |value: Json| format!("{value:#}\n");
    let mut manifest = json!({
        "name": "shards",
        "version": crate::VERSION,
        "description": DESCRIPTION,
    });
    let (catalog_path, catalog, manifest_path) = match host {
        Host::Claude => (
            ".claude-plugin/marketplace.json",
            json!({
                "name": MARKETPLACE,
                "owner": {"name": "Shards"},
                "plugins": [{"name": "shards", "source": "./plugins/shards"}],
            }),
            "plugins/shards/.claude-plugin/plugin.json",
        ),
        Host::Codex => {
            manifest["mcpServers"] = "./mcp.json".into();
            manifest["skills"] = "./skills/".into();
            (
                ".agents/plugins/marketplace.json",
                json!({
                    "name": MARKETPLACE,
                    "interface": {"displayName": "Shards"},
                    "plugins": [{
                        "name": "shards",
                        "source": {"source": "local", "path": "./plugins/shards"},
                        "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
                        "category": "Productivity",
                    }],
                }),
                "plugins/shards/.codex-plugin/plugin.json",
            )
        }
    };
    let mut files = vec![
        (catalog_path.to_string(), pretty(catalog)),
        (manifest_path.to_string(), pretty(manifest)),
        (server_file(host).to_string(), pretty(server.json(host))),
    ];
    for (name, text) in SKILLS {
        files.push((
            format!("plugins/shards/skills/{name}/SKILL.md"),
            text.to_string(),
        ));
    }
    files
}

fn digest(files: &[(String, String)]) -> String {
    let mut all = String::new();
    for (path, text) in files {
        all.push_str(&format!("{path}\0{}\0{text}", text.len()));
    }
    crate::ids::sha256_hex(all.as_bytes())
}

/// Files under `dir` that are not part of the current plugin.
fn stale(dir: &Path, files: &[(String, String)]) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| !e.file_type().is_dir())
        .map(walkdir::DirEntry::into_path)
        .filter(|path| {
            path != &dir.join(STAMP) && !files.iter().any(|(rel, _)| path == &dir.join(rel))
        })
        .collect()
}

fn up_to_date(dir: &Path, files: &[(String, String)]) -> bool {
    let holds = |path: PathBuf, text: &str| std::fs::read(path).is_ok_and(|b| b == text.as_bytes());
    files.iter().all(|(rel, text)| holds(dir.join(rel), text))
        && holds(dir.join(STAMP), &digest(files))
        && stale(dir, files).is_empty()
}

fn same_dir(a: &str, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(Path::new(a)) == real(b)
}

/// What a host reports about Shards.
struct State {
    /// A Shards entry this command did not create.
    foreign: Option<String>,
    installed: bool,
    enabled: bool,
    /// Where the host's `shards-install` marketplace points.
    market: Option<String>,
}

/// One host's own command line.
struct HostCli {
    host: Host,
    bin: PathBuf,
    dry_run: bool,
    log: Vec<String>,
}

impl HostCli {
    fn output(&self, args: &[&str]) -> std::result::Result<std::process::Output, String> {
        Command::new(&self.bin)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cannot run {}: {e}", self.bin.display()))
    }

    fn command_line(&self, args: &[&str]) -> String {
        format!("{} {}", self.host.name(), args.join(" "))
    }

    fn failure(&self, args: &[&str], output: &std::process::Output) -> String {
        let text = if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        format!(
            "`{}` failed: {}",
            self.command_line(args),
            String::from_utf8_lossy(text).trim()
        )
    }

    fn list(&self, args: &[&str]) -> std::result::Result<Json, String> {
        let output = self.output(args)?;
        if !output.status.success() {
            return Err(self.failure(args, &output));
        }
        serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("`{}` did not print JSON: {e}", self.command_line(args)))
    }

    /// Run a command that changes the host, or only record it under `--dry-run`.
    fn change(&mut self, args: &[&str]) -> std::result::Result<(), String> {
        let line = self.command_line(args);
        if self.dry_run {
            self.log.push(format!("would run: {line}"));
            return Ok(());
        }
        let output = self.output(args)?;
        if !output.status.success() {
            return Err(self.failure(args, &output));
        }
        self.log.push(format!("ran: {line}"));
        Ok(())
    }

    fn inspect(&self) -> std::result::Result<State, String> {
        let plugins = self.list(&["plugin", "list", "--json"])?;
        let markets = self.list(&["plugin", "marketplace", "list", "--json"])?;
        let (plugins, markets) = match self.host {
            Host::Claude => (plugins.as_array(), markets.as_array()),
            Host::Codex => (
                plugins.get("installed").and_then(Json::as_array),
                markets.get("marketplaces").and_then(Json::as_array),
            ),
        };
        let text = |item: &Json, keys: &[&str]| {
            keys.iter()
                .find_map(|k| item.get(k).and_then(Json::as_str))
                .map(str::to_string)
        };
        let mut state = State {
            foreign: None,
            installed: false,
            enabled: true,
            market: None,
        };
        for item in plugins.into_iter().flatten() {
            let Some(id) = text(item, &["id", "pluginId"]) else {
                continue;
            };
            if id == PLUGIN_ID {
                state.installed = true;
                state.enabled = item.get("enabled") != Some(&Json::Bool(false));
            } else if id.split('@').next() == Some("shards") {
                state.foreign = Some(format!("plugin {id}"));
            }
        }
        for item in markets.into_iter().flatten() {
            if item.get("name").and_then(Json::as_str) == Some(MARKETPLACE) {
                state.market = text(item, &["path", "root", "installLocation"]);
            }
        }
        Ok(state)
    }

    /// An MCP server named `shards` that someone added by hand.
    fn manual_server(&self) -> std::result::Result<Option<String>, String> {
        let found = match self.host {
            // A plugin's server is named `plugin:shards:shards`, so this is never ours.
            Host::Claude => self.output(&["mcp", "get", "shards"])?.status.success(),
            // Codex names a plugin's server `shards` too, so read what the user configured.
            Host::Codex => codex_config_has_server(),
        };
        Ok(found.then(|| "MCP server `shards`".to_string()))
    }

    fn install(mut self, dir: &Path, server: &Server) -> Report {
        let host = self.host;
        let mut report = match self.try_install(dir, server) {
            Ok(report) => report,
            Err(why) => {
                let mut report = Report::new(host, "failed");
                report.details = std::mem::take(&mut self.log);
                report.failed(why)
            }
        };
        report.config = Some(
            server
                .config
                .as_ref()
                .map_or_else(default_config, PathBuf::from),
        );
        report
    }

    fn try_install(&mut self, dir: &Path, server: &Server) -> std::result::Result<Report, String> {
        let state = self.inspect()?;
        let foreign = match state.foreign.clone() {
            Some(found) => Some(found),
            None => self.manual_server()?,
        };
        if let Some(found) = foreign {
            return Ok(Report::new(self.host, "foreign").with(format!(
                "the {found} was not created by `shards install`; remove it to let this command \
                 manage {}",
                self.host.label()
            )));
        }
        let files = plugin_files(self.host, server);
        let registered = state.market.as_deref().is_some_and(|m| same_dir(m, dir));
        let current = up_to_date(dir, &files);
        if current && state.installed && registered {
            return Ok(Report::new(self.host, "unchanged"));
        }
        if !current {
            self.write(dir, &files)?;
        }
        let dir_text = utf8(dir).map_err(|e| e.to_string())?;
        if !registered {
            // Codex refuses to add a name that points elsewhere; Claude Code repoints it.
            if state.market.is_some() && self.host == Host::Codex {
                self.change(&["plugin", "marketplace", "remove", MARKETPLACE])?;
            }
            self.change(&["plugin", "marketplace", "add", &dir_text])?;
        }
        let disabled = state.installed && !state.enabled;
        let registration = match self.host {
            Host::Claude => self.claude_register(state.installed, disabled),
            Host::Codex => self.codex_register(disabled),
        };
        registration.map_err(|why| {
            if disabled {
                format!("{why}. The plugin was disabled; check that it still is")
            } else {
                why
            }
        })?;
        if disabled {
            self.log
                .push("the plugin was disabled and stays disabled".to_string());
        }
        if !self.dry_run {
            crate::storage::atomic_write(&dir.join(STAMP), &digest(&files))
                .map_err(|e| e.to_string())?;
        }
        let status = if state.installed {
            "updated"
        } else {
            "installed"
        };
        let mut report = Report::new(self.host, status);
        report.details = std::mem::take(&mut self.log);
        Ok(report)
    }

    fn claude_register(
        &mut self,
        installed: bool,
        disabled: bool,
    ) -> std::result::Result<(), String> {
        // `install` keeps an installed plugin's copy, so replace it.
        if installed {
            self.change(&["plugin", "uninstall", PLUGIN_ID])?;
        }
        self.change(&["plugin", "install", PLUGIN_ID])?;
        if disabled {
            self.change(&["plugin", "disable", PLUGIN_ID])?;
        }
        Ok(())
    }

    /// `codex plugin add` refreshes the copy and switches the plugin on; Codex has no
    /// command to switch it off, so write its own setting back.
    fn codex_register(&mut self, disabled: bool) -> std::result::Result<(), String> {
        self.change(&["plugin", "add", PLUGIN_ID])?;
        if !disabled {
            return Ok(());
        }
        let path = codex_config().ok_or("cannot find the Codex config")?;
        if self.dry_run {
            self.log
                .push(format!("would set enabled = false in {}", path.display()));
            return Ok(());
        }
        let fail = |why: String| format!("cannot disable the plugin in {}: {why}", path.display());
        let text = std::fs::read_to_string(&path).map_err(|e| fail(e.to_string()))?;
        let mut doc = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| fail(e.to_string()))?;
        let entry = doc
            .get_mut("plugins")
            .and_then(|plugins| plugins.get_mut(PLUGIN_ID))
            .and_then(toml_edit::Item::as_table_like_mut)
            .ok_or_else(|| fail("no entry for it".to_string()))?;
        entry.insert("enabled", toml_edit::value(false));
        crate::storage::atomic_write(&crate::storage::realpath(&path), &doc.to_string())
            .map_err(|e| fail(e.to_string()))
    }

    fn write(&mut self, dir: &Path, files: &[(String, String)]) -> std::result::Result<(), String> {
        let extra = stale(dir, files);
        for (rel, text) in files {
            let path = dir.join(rel);
            if self.dry_run {
                self.log.push(format!("would write: {}", path.display()));
            } else {
                crate::storage::atomic_write(&path, text)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            }
        }
        for path in extra {
            if self.dry_run {
                self.log.push(format!("would delete: {}", path.display()));
            } else {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("cannot delete {}: {e}", path.display()))?;
            }
        }
        if !self.dry_run {
            self.log.push(format!("wrote: {}", dir.display()));
        }
        Ok(())
    }

    fn undo(mut self, home: &Path, dir: &Path) -> Report {
        let (status, why) = match self.try_undo(home, dir) {
            Ok(true) => ("removed", None),
            Ok(false) => ("absent", None),
            Err(why) => ("failed", Some(why)),
        };
        let mut report = Report::new(self.host, status);
        report.details = self.log;
        match why {
            Some(why) => report.failed(why),
            None => report,
        }
    }

    fn try_undo(&mut self, home: &Path, dir: &Path) -> std::result::Result<bool, String> {
        let state = self.inspect()?;
        if state.installed {
            let verb = match self.host {
                Host::Claude => "uninstall",
                Host::Codex => "remove",
            };
            self.change(&["plugin", verb, PLUGIN_ID])?;
        }
        if state.market.is_some() {
            self.change(&["plugin", "marketplace", "remove", MARKETPLACE])?;
        }
        let on_disk = dir.exists();
        if on_disk {
            if self.dry_run {
                self.log.push(format!("would delete: {}", dir.display()));
            } else {
                std::fs::remove_dir_all(dir)
                    .map_err(|e| format!("cannot delete {}: {e}", dir.display()))?;
                self.log.push(format!("deleted: {}", dir.display()));
                // Only empty directories go; `~/.shards` usually holds the config.
                let _ = std::fs::remove_dir(home.join(".shards").join("plugin"));
                let _ = std::fs::remove_dir(home.join(".shards"));
            }
        }
        Ok(state.installed || state.market.is_some() || on_disk)
    }
}

fn codex_config() -> Option<PathBuf> {
    config::env_var("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".codex")))
        .map(|home| home.join("config.toml"))
}

fn codex_config_has_server() -> bool {
    codex_config()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|t| t.get("mcp_servers").and_then(|s| s.get("shards")).is_some())
}

fn install_notes(ctx: &Ctx, reports: &[Report], dry_run: bool) -> Vec<String> {
    let done: Vec<&Report> = reports
        .iter()
        .filter(|r| matches!(r.status, "installed" | "updated" | "unchanged"))
        .collect();
    let mut configs: Vec<&PathBuf> = done.iter().filter_map(|r| r.config.as_ref()).collect();
    configs.dedup();
    let mut notes = Vec::new();
    if !done.is_empty() && (ctx.g.vault.is_some() || config::env_var(config::ENV_VAULT).is_some()) {
        notes.push(
            "--vault and $SHARDS_VAULT are not pinned into the server: set [core].vault_path in \
             the config, or choose a config with --config"
                .to_string(),
        );
    }
    for path in configs {
        let names: Vec<&str> = done
            .iter()
            .filter(|r| r.config.as_ref() == Some(path))
            .map(|r| r.host.identity())
            .collect();
        notes.extend(roster_notes(ctx, path, &names, dry_run));
    }
    notes
}

/// Let the installed identities write tasks under a restricted roster.
fn roster_notes(ctx: &Ctx, path: &Path, names: &[&str], dry_run: bool) -> Vec<String> {
    if !path.is_file() {
        return vec![format!(
            "no config at {} yet: run `shards init`",
            path.display()
        )];
    }
    match crate::cli::admin::add_to_roster(path, names, !dry_run) {
        Ok(added) if added.is_empty() => Vec::new(),
        Ok(added) => {
            let mut notes = vec![format!(
                "{} {} to [tasks].collections in {}",
                if dry_run { "would add" } else { "added" },
                added.join(", "),
                path.display()
            )];
            notes.extend(stop_daemon_notes(ctx, path, dry_run));
            notes
        }
        Err(e) => vec![format!("roster not checked: {e}")],
    }
}

/// A running daemon is bound to the old roster and refuses every call after the change. The
/// generated server uses the config's own vault; an override on this run may have another.
fn stop_daemon_notes(ctx: &Ctx, path: &Path, dry_run: bool) -> Vec<String> {
    let own = own_vault(path);
    let mut configs: Vec<config::Config> = Vec::new();
    let mut notes = Vec::new();
    for vault in [own.as_deref(), ctx.g.vault.as_deref()] {
        match config::load_config(Some(path), vault) {
            Ok(config) if configs.iter().any(|c| c.vault() == config.vault()) => {}
            Ok(config) => configs.push(config),
            Err(e) => notes.push(format!(
                "could not look for a daemon ({e}): run `shards daemon stop`"
            )),
        }
    }
    for config in configs.iter().filter(|c| c.vault().is_dir()) {
        notes.extend(stop_daemon_note(config, path, dry_run));
    }
    notes
}

/// `[core].vault_path` as the file has it, which a flag or `$SHARDS_VAULT` cannot replace.
fn own_vault(path: &Path) -> Option<PathBuf> {
    let table: toml::Table = std::fs::read_to_string(path).ok()?.parse().ok()?;
    let core = table.get("core")?;
    ["vault_path", "path", "tolaria_path"]
        .iter()
        .find_map(|key| core.get(key)?.as_str())
        .map(PathBuf::from)
}

/// Stop the daemon of one vault. One that was meant to stay up is started again.
fn stop_daemon_note(config: &config::Config, path: &Path, dry_run: bool) -> Option<String> {
    use crate::core_spawn::{ensure_core, pin_daemon, running_daemon, stop_daemon};

    let command = |verb: &str| {
        format!(
            "shards --config {} --vault {} daemon {verb}",
            quoted(path),
            quoted(config.vault())
        )
    };
    let by_hand = |why: String| {
        format!(
            "could not stop the daemon ({why}): run `{}`; the desktop app may need a restart",
            command("stop")
        )
    };
    let daemon = match running_daemon(config.vault(), path) {
        Ok(Some(daemon)) => daemon,
        Ok(None) => return None,
        Err(e) => return Some(by_hand(e.to_string())),
    };
    // No idle exit means someone pinned it, or it is linked to a hub.
    let keep = daemon.health().is_ok_and(|h| h.idle_exit_in == 0)
        || config.sync.hub.is_some()
        || config.core.network.tailnet;
    if dry_run {
        let verb = if keep { "restart" } else { "stop" };
        return Some(format!("would {verb} the running daemon"));
    }
    if let Err(e) = stop_daemon(&daemon, path) {
        return Some(by_hand(e.to_string()));
    }
    let desktop = "restart the desktop app if it is open";
    if !keep {
        return Some(format!(
            "stopped the daemon so it reads the new roster; {desktop}"
        ));
    }
    Some(
        match ensure_core(config.vault(), Some(path)).and_then(|d| pin_daemon(&d)) {
            Ok(()) => format!("restarted the daemon so it reads the new roster; {desktop}"),
            Err(e) => format!(
                "stopped the daemon but could not start it again ({e}): run `{}`",
                command("start")
            ),
        },
    )
}

/// A path as one shell word.
fn quoted(path: &Path) -> String {
    let text = path.display().to_string();
    let plain = |c: char| c.is_alphanumeric() || "/._-".contains(c);
    if text.chars().all(plain) {
        text
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

fn undo_notes(reports: &[Report], dry_run: bool) -> Vec<String> {
    if dry_run || !reports.iter().any(|r| r.status == "removed") {
        return Vec::new();
    }
    vec!["any roster entry in [tasks].collections is left as it is".to_string()]
}

fn emit(ctx: &Ctx, args: &InstallArgs, reports: &[Report], notes: &[String], none_found: bool) {
    if ctx.g.quiet && !ctx.g.json {
        return;
    }
    let mut lines = Vec::new();
    if none_found {
        lines.push("no supported agent found on PATH (claude, codex)".to_string());
    }
    for report in reports {
        lines.push(format!(
            "{}: {}",
            report.host.name(),
            report.headline(args.dry_run)
        ));
        lines.extend(report.details.iter().map(|d| format!("  {d}")));
    }
    lines.extend(notes.iter().cloned());
    let value = json!({
        "dry_run": args.dry_run,
        "undo": args.undo,
        "agents": reports
            .iter()
            .map(|r| json!({"agent": r.host.name(), "status": r.status, "details": r.details}))
            .collect::<Vec<_>>(),
        "notes": notes,
    });
    out::object(ctx, &value, |_| lines.join("\n"));
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn enter_keeps_every_agent_and_numbers_deselect() {
        let all = Host::ALL;
        let names = |answer: &str| {
            deselect(&all, answer)
                .unwrap()
                .iter()
                .map(|h| h.name())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("\n"), ["claude", "codex"]);
        assert_eq!(names("1\n"), ["codex"]);
        assert_eq!(names("1, 2\n"), Vec::<&str>::new());
        for bad in ["3", "0", "claude"] {
            assert_eq!(deselect(&all, bad).map(|_| ()).unwrap_err().code(), 2);
        }
    }
}
