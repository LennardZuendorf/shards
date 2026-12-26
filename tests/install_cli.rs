//! `shards install` and `shards install --local`, against fake `claude` and `codex` CLIs.
//!
//! The command runs locally in the CLI process. Only the tests under "with a running daemon"
//! start one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;

const START: &str = "<!-- shards:instructions:start -->";
const END: &str = "<!-- shards:instructions:end -->";

const CLAUDE: &str = r#"#!/bin/sh
S=__STATE__
echo "$*" >> $S/claude.log
case "$*" in
  "plugin list --json")
    if [ -f $S/claude.foreign ]; then cat $S/claude.foreign
    elif [ -f $S/claude.installed ]; then echo '[{"id":"shards@shards-install","enabled":true}]'
    else echo '[]'; fi ;;
  "plugin marketplace list --json")
    if [ -f $S/claude.market ]; then printf '[{"name":"shards-install","path":"%s"}]\n' "$(cat $S/claude.market)"
    else echo '[]'; fi ;;
  "mcp get shards") [ -f $S/claude.manual ] ;;
  "plugin marketplace add "*) echo "$4" > $S/claude.market ;;
  "plugin marketplace remove shards-install") rm -f $S/claude.market ;;
  "plugin install shards@shards-install")
    if [ -f $S/claude.fail ]; then echo boom >&2; exit 1; fi
    touch $S/claude.installed ;;
  "plugin uninstall shards@shards-install") rm -f $S/claude.installed ;;
  "plugin disable shards@shards-install") ;;
  *) exit 2 ;;
esac
"#;

const CODEX: &str = r#"#!/bin/sh
S=__STATE__
echo "$*" >> $S/codex.log
case "$*" in
  "plugin list --json")
    if [ -f $S/codex.foreign ]; then cat $S/codex.foreign
    elif [ -f $S/codex.installed ]; then echo '{"installed":[{"pluginId":"shards@shards-install","name":"shards","marketplaceName":"shards-install","enabled":true}]}'
    else echo '{"installed":[]}'; fi ;;
  "plugin marketplace list --json")
    if [ -f $S/codex.market ]; then printf '{"marketplaces":[{"name":"shards-install","root":"%s"}]}\n' "$(cat $S/codex.market)"
    else echo '{"marketplaces":[]}'; fi ;;
  "plugin marketplace add "*) echo "$4" > $S/codex.market ;;
  "plugin marketplace remove shards-install") rm -f $S/codex.market ;;
  "plugin add shards@shards-install") touch $S/codex.installed ;;
  "plugin remove shards@shards-install") rm -f $S/codex.installed ;;
  *) exit 2 ;;
esac
"#;

struct Env {
    dir: TempDir,
}

impl Env {
    /// A clean HOME with fakes for `hosts` on PATH.
    fn new(hosts: &[&str]) -> Env {
        let env = Env {
            dir: tempfile::tempdir().unwrap(),
        };
        for name in ["home", "bin", "state"] {
            std::fs::create_dir_all(env.path(name)).unwrap();
        }
        for host in hosts {
            let body = if *host == "claude" { CLAUDE } else { CODEX };
            env.script(
                host,
                &body.replace("__STATE__", &env.path("state").to_string_lossy()),
            );
        }
        env
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.path("bin").join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn state(&self, name: &str, body: &str) {
        std::fs::write(self.path("state").join(name), body).unwrap();
    }

    fn cmd(&self) -> assert_cmd::Command {
        let mut cmd = assert_cmd::Command::cargo_bin("shards").unwrap();
        cmd.env_clear()
            .env("HOME", self.path("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .current_dir(self.dir.path());
        cmd
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        output(self.cmd().args(args))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}\nstdout: {out}\nstderr: {err}");
        out
    }

    /// The calls to a fake host that change something.
    fn mutations(&self, host: &str) -> Vec<String> {
        std::fs::read_to_string(self.path("state").join(format!("{host}.log")))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.contains(" list ") && !line.starts_with("mcp get"))
            .map(str::to_string)
            .collect()
    }

    fn clear_logs(&self) {
        for host in ["claude", "codex"] {
            let _ = std::fs::remove_file(self.path("state").join(format!("{host}.log")));
        }
    }

    fn plugin(&self, host: &str) -> PathBuf {
        self.path("home/.shards/plugin").join(host)
    }

    fn config(&self, rel: &str, collections: &str) -> PathBuf {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::create_dir_all(self.path("vault")).unwrap();
        std::fs::write(
            &path,
            format!(
                "# mine\n[core]\nvault_path = \"{}\"\n\n[tasks]\ncollections = {collections} # roster\n",
                self.path("vault").display()
            ),
        )
        .unwrap();
        path
    }
}

fn output(cmd: &mut assert_cmd::Command) -> (i32, String, String) {
    let out = cmd.output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Every path under `root` with its content.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|e| e.ok())
        .map(|e| {
            let body = std::fs::read(e.path()).unwrap_or_default();
            (e.path().to_path_buf(), body)
        })
        .collect()
}

#[test]
fn install_generates_a_plugin_per_host_and_registers_it() {
    let env = Env::new(&["claude", "codex"]);
    let out = env.ok(&["install"]);
    assert!(out.contains("claude: installed"), "{out}");
    assert!(out.contains("codex: installed"), "{out}");
    assert!(out.contains("shards init"), "{out}");

    let claude = env.plugin("claude");
    let market = json(&claude.join(".claude-plugin/marketplace.json"));
    assert_eq!(market["name"], "shards-install");
    assert_eq!(market["plugins"][0]["source"], "./plugins/shards");
    let manifest = json(&claude.join("plugins/shards/.claude-plugin/plugin.json"));
    assert_eq!(manifest["name"], "shards");
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    let server = json(&claude.join("plugins/shards/.mcp.json"))["mcpServers"]["shards"].clone();
    let command = PathBuf::from(server["command"].as_str().unwrap());
    assert!(command.is_absolute() && command.ends_with("shards-mcp"));
    assert_eq!(
        server["env"],
        serde_json::json!({"SHARDS_AGENT": "claude-code"})
    );
    assert!(!claude.join("plugins/shards/hooks").exists());

    let codex = env.plugin("codex");
    let market = json(&codex.join(".agents/plugins/marketplace.json"));
    assert_eq!(market["name"], "shards-install");
    assert_eq!(market["plugins"][0]["source"]["path"], "./plugins/shards");
    let manifest = json(&codex.join("plugins/shards/.codex-plugin/plugin.json"));
    assert_eq!(manifest["mcpServers"], "./mcp.json");
    assert_eq!(manifest["skills"], "./skills/");
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    assert!(manifest.get("hooks").is_none());
    let server = json(&codex.join("plugins/shards/mcp.json"))["mcpServers"]["shards"].clone();
    assert_eq!(server["env"], serde_json::json!({"SHARDS_AGENT": "codex"}));

    for root in [&claude, &codex] {
        for skill in ["shards", "using-shards"] {
            let written = std::fs::read_to_string(
                root.join(format!("plugins/shards/skills/{skill}/SKILL.md")),
            )
            .unwrap();
            let source = std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("plugins/shards/skills/{skill}/SKILL.md")),
            )
            .unwrap();
            assert_eq!(written, source);
        }
    }

    assert_eq!(
        env.mutations("claude"),
        [
            format!("plugin marketplace add {}", claude.display()),
            "plugin install shards@shards-install".to_string(),
        ]
    );
    assert_eq!(
        env.mutations("codex"),
        [
            format!("plugin marketplace add {}", codex.display()),
            "plugin add shards@shards-install".to_string(),
        ]
    );
}

#[test]
fn a_shards_mcp_on_path_wins_over_the_sibling_and_stays_unresolved() {
    let env = Env::new(&["claude"]);
    env.script("real-mcp", "#!/bin/sh\n");
    symlink(env.path("bin/real-mcp"), env.path("bin/shards-mcp")).unwrap();
    env.ok(&["install"]);
    let server = json(&env.plugin("claude").join("plugins/shards/.mcp.json"));
    assert_eq!(
        server["mcpServers"]["shards"]["command"],
        env.path("bin/shards-mcp").to_str().unwrap()
    );
}

#[test]
fn a_second_run_changes_nothing() {
    let env = Env::new(&["claude", "codex"]);
    env.ok(&["install"]);
    let before = snapshot(&env.path("home"));
    env.clear_logs();
    let out = env.ok(&["install"]);
    assert!(out.contains("claude: already installed"), "{out}");
    assert!(out.contains("codex: already installed"), "{out}");
    assert!(env.mutations("claude").is_empty());
    assert!(env.mutations("codex").is_empty());
    assert_eq!(snapshot(&env.path("home")), before);
}

#[test]
fn changed_files_are_reinstalled_so_the_host_picks_them_up() {
    let env = Env::new(&["claude", "codex"]);
    env.ok(&["install"]);
    env.clear_logs();
    let config = env.config("elsewhere/config.toml", "[]");
    let out = env.ok(&["--config", config.to_str().unwrap(), "install"]);
    assert!(out.contains("claude: updated"), "{out}");
    assert_eq!(
        env.mutations("claude")
            .iter()
            .filter(|c| !c.starts_with("plugin marketplace"))
            .collect::<Vec<_>>(),
        [
            "plugin uninstall shards@shards-install",
            "plugin install shards@shards-install"
        ]
    );
    assert!(env
        .mutations("codex")
        .contains(&"plugin add shards@shards-install".to_string()));
}

#[test]
fn a_failed_registration_exits_non_zero_and_is_retried() {
    let env = Env::new(&["claude", "codex"]);
    env.state("claude.fail", "");
    let (code, out, err) = env.run(&["install"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains("boom"), "{out}");
    assert!(
        out.contains("codex: installed"),
        "the other host still runs: {out}"
    );
    std::fs::remove_file(env.path("state/claude.fail")).unwrap();
    assert!(env.ok(&["install"]).contains("claude: installed"));
}

#[test]
fn agents_flag_limits_the_hosts_and_a_missing_one_is_not_an_error() {
    let env = Env::new(&["codex"]);
    let out = env.ok(&["install", "--agents", "claude,codex"]);
    assert!(out.contains("claude: not found on PATH"), "{out}");
    assert!(out.contains("codex: installed"), "{out}");
    assert!(!env.plugin("claude").exists());

    let env = Env::new(&["claude", "codex"]);
    env.ok(&["install", "--agents", "codex"]);
    assert!(!env.plugin("claude").exists());
    assert!(env.mutations("claude").is_empty());

    let (code, _, err) = env.run(&["install", "--agents", "hermes"]);
    assert_eq!(code, 2);
    assert!(err.contains("hermes"), "{err}");
}

#[test]
fn no_agent_at_all_is_a_clear_message() {
    let env = Env::new(&[]);
    let out = env.ok(&["install"]);
    assert!(out.contains("no supported agent found"), "{out}");
    assert!(!env.path("home/.shards").exists());
}

#[test]
fn a_shards_entry_install_did_not_create_is_left_alone() {
    let env = Env::new(&["claude", "codex"]);
    env.state("claude.foreign", r#"[{"id":"shards@shards"}]"#);
    env.state(
        "codex.foreign",
        r#"{"installed":[{"pluginId":"shards@shards","name":"shards","marketplaceName":"shards"}]}"#,
    );
    let out = env.ok(&["install"]);
    assert!(out.contains("shards@shards"), "{out}");
    assert!(out.contains("left alone"), "{out}");
    assert!(env.mutations("claude").is_empty());
    assert!(env.mutations("codex").is_empty());
    assert!(!env.path("home/.shards").exists());

    let env = Env::new(&["claude", "codex"]);
    env.state("claude.manual", "");
    let codex_home = env.path("home/.codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(
        codex_home.join("config.toml"),
        "[mcp_servers.shards]\ncommand = \"x\"\n",
    )
    .unwrap();
    let out = env.ok(&["install"]);
    assert_eq!(out.matches("left alone").count(), 2, "{out}");
    assert!(env.mutations("claude").is_empty());
    assert!(env.mutations("codex").is_empty());
}

#[test]
fn a_restricted_roster_gains_the_agent_names_and_keeps_its_format() {
    let env = Env::new(&["claude", "codex"]);
    let config = env.config("home/.shards/config.toml", "[\"lennard\"]");
    let out = env.ok(&["install"]);
    assert!(out.contains("claude-code"), "{out}");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(
        text.contains("collections = [\"lennard\", \"claude-code\", \"codex\"] # roster"),
        "{text}"
    );
    assert!(text.starts_with("# mine\n"));
    env.ok(&["install"]);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
}

#[test]
fn an_open_roster_stays_open() {
    let env = Env::new(&["claude"]);
    let config = env.config("home/.shards/config.toml", "[]");
    let before = std::fs::read_to_string(&config).unwrap();
    let out = env.ok(&["install"]);
    assert!(!out.contains("shards init"), "{out}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
}

#[test]
fn only_a_non_default_config_is_pinned_into_the_server() {
    let env_of = |env: &Env| {
        json(&env.plugin("claude").join("plugins/shards/.mcp.json"))["mcpServers"]["shards"]["env"]
            .clone()
    };
    let env = Env::new(&["claude"]);
    let default = env.config("home/.shards/config.toml", "[]");
    env.ok(&["--config", default.to_str().unwrap(), "install"]);
    assert!(env_of(&env).get("SHARDS_CONFIG_PATH").is_none());

    let other = env.config("other.toml", "[]");
    env.ok(&["--config", "other.toml", "install"]);
    let pinned = env_of(&env)["SHARDS_CONFIG_PATH"].clone();
    assert!(Path::new(pinned.as_str().unwrap()).is_absolute());

    let env = Env::new(&["claude"]);
    let via_env = env.config("env.toml", "[]");
    output(env.cmd().env("SHARDS_CONFIG_PATH", &via_env).arg("install"));
    assert_eq!(
        env_of(&env)["SHARDS_CONFIG_PATH"],
        via_env.to_str().unwrap()
    );
    let _ = other;
}

#[test]
fn a_plain_rerun_keeps_the_pinned_config() {
    let env = Env::new(&["claude"]);
    let other = env.config("other.toml", "[\"lennard\"]");
    env.ok(&["--config", other.to_str().unwrap(), "install"]);
    let server = env.plugin("claude").join("plugins/shards/.mcp.json");
    env.clear_logs();

    let out = env.ok(&["install"]);
    assert!(out.contains("already installed"), "{out}");
    assert_eq!(
        json(&server)["mcpServers"]["shards"]["env"]["SHARDS_CONFIG_PATH"],
        other.to_str().unwrap()
    );
    assert!(env.mutations("claude").is_empty());

    // The pinned config is the one whose roster matters.
    std::fs::write(
        &other,
        std::fs::read_to_string(&other)
            .unwrap()
            .replace(", \"claude-code\"", ""),
    )
    .unwrap();
    env.ok(&["install"]);
    assert!(std::fs::read_to_string(&other)
        .unwrap()
        .contains("claude-code"));

    let default = env.config("home/.shards/config.toml", "[]");
    env.ok(&["--config", default.to_str().unwrap(), "install"]);
    assert!(json(&server)["mcpServers"]["shards"]["env"]
        .get("SHARDS_CONFIG_PATH")
        .is_none());
}

#[test]
fn a_vault_override_is_said_to_be_unpinned() {
    let env = Env::new(&["claude"]);
    let out = env.ok(&["--vault", "somewhere", "install"]);
    assert!(out.contains("not pinned"), "{out}");
    let (code, out, _) = output(env.cmd().env("SHARDS_VAULT", "x").arg("install"));
    assert_eq!(code, 0);
    assert!(out.contains("not pinned"), "{out}");
}

#[test]
fn a_host_failure_reaches_stderr_even_when_quiet() {
    let env = Env::new(&["claude"]);
    env.state("claude.fail", "");
    let (code, out, err) = env.run(&["--quiet", "install"]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("claude") && err.contains("boom"), "{err}");
}

#[test]
fn each_host_profile_has_its_own_plugin_folder() {
    let env = Env::new(&["codex"]);
    let run = |profile: &str, args: &[&str]| {
        // A second profile is a second host state.
        let state = env.path("state");
        for name in ["codex.installed", "codex.market"] {
            let _ = std::fs::remove_file(state.join(name));
            let saved = state.join(format!("{profile}.{name}"));
            if saved.exists() {
                std::fs::copy(saved, state.join(name)).unwrap();
            }
        }
        let (code, out, err) = output(env.cmd().env("CODEX_HOME", env.path(profile)).args(args));
        assert_eq!(code, 0, "{out}{err}");
        for name in ["codex.installed", "codex.market"] {
            let saved = state.join(format!("{profile}.{name}"));
            match std::fs::copy(state.join(name), &saved) {
                Ok(_) => {}
                Err(_) => {
                    let _ = std::fs::remove_file(saved);
                }
            }
        }
        out
    };
    let folders = || {
        std::fs::read_dir(env.path("home/.shards/plugin"))
            .map(|d| d.filter_map(|e| e.ok()).count())
            .unwrap_or(0)
    };
    assert!(run("a", &["install"]).contains("codex: installed"));
    assert!(run("b", &["install"]).contains("codex: installed"));
    assert_eq!(folders(), 2);
    assert!(run("a", &["install"]).contains("already installed"));
    run("a", &["install", "--undo"]);
    assert_eq!(folders(), 1);
    assert!(run("b", &["install"]).contains("already installed"));
}

#[test]
fn the_default_host_home_uses_the_plain_folder_name() {
    let env = Env::new(&["codex"]);
    let (code, _, err) = output(
        env.cmd()
            .env("CODEX_HOME", env.path("home/.codex"))
            .arg("install"),
    );
    assert_eq!(code, 0, "{err}");
    assert!(env.plugin("codex").is_dir());
}

#[test]
fn a_plugin_the_user_disabled_stays_disabled_after_an_update() {
    let env = Env::new(&["claude", "codex"]);
    env.ok(&["install"]);
    let codex_config = env.path("home/.codex/config.toml");
    std::fs::create_dir_all(env.path("home/.codex")).unwrap();
    std::fs::write(
        &codex_config,
        "# mine\n[plugins.\"shards@shards-install\"]\nenabled = false\n",
    )
    .unwrap();
    env.state(
        "codex.foreign",
        r#"{"installed":[{"pluginId":"shards@shards-install","enabled":false}]}"#,
    );
    env.state(
        "claude.foreign",
        r#"[{"id":"shards@shards-install","enabled":false}]"#,
    );
    // Real `codex plugin add` switches the plugin back on.
    env.script(
        "codex",
        &CODEX
            .replace("__STATE__", &env.path("state").to_string_lossy())
            .replace(
                "touch $S/codex.installed",
                "printf '# mine\\n[plugins.\"shards@shards-install\"]\\nenabled = true\\n' > \"$HOME/.codex/config.toml\"",
            ),
    );
    let config = env.config("elsewhere.toml", "[]");
    env.clear_logs();
    let out = env.ok(&["--config", config.to_str().unwrap(), "install"]);
    assert_eq!(out.matches("stays disabled").count(), 2, "{out}");
    assert!(env
        .mutations("claude")
        .contains(&"plugin disable shards@shards-install".to_string()));
    let text = std::fs::read_to_string(&codex_config).unwrap();
    assert!(
        text.contains("enabled = false") && text.starts_with("# mine\n"),
        "{text}"
    );
}

#[test]
fn dry_run_prints_every_change_and_makes_none() {
    let env = Env::new(&["claude", "codex"]);
    env.config("home/.shards/config.toml", "[\"lennard\"]");
    let before = snapshot(&env.path("home"));
    let out = env.ok(&["install", "--dry-run"]);
    assert!(
        out.contains("claude plugin install shards@shards-install"),
        "{out}"
    );
    assert!(
        out.contains("codex plugin add shards@shards-install"),
        "{out}"
    );
    assert!(out.contains(".claude-plugin/marketplace.json"), "{out}");
    assert!(out.contains("collections"), "{out}");
    assert!(env.mutations("claude").is_empty());
    assert!(env.mutations("codex").is_empty());
    assert_eq!(snapshot(&env.path("home")), before);
}

#[test]
fn undo_removes_only_what_install_added() {
    let env = Env::new(&["claude", "codex"]);
    let config = env.config("home/.shards/config.toml", "[\"lennard\"]");
    env.ok(&["install"]);
    env.clear_logs();

    let dry = env.ok(&["install", "--undo", "--dry-run"]);
    assert!(
        dry.contains("claude plugin uninstall shards@shards-install"),
        "{dry}"
    );
    assert!(env.mutations("claude").is_empty() && env.plugin("claude").exists());

    let out = env.ok(&["install", "--undo"]);
    assert!(out.contains("claude: removed"), "{out}");
    assert!(out.contains("roster"), "{out}");
    assert_eq!(
        env.mutations("claude"),
        [
            "plugin uninstall shards@shards-install",
            "plugin marketplace remove shards-install"
        ]
    );
    assert_eq!(
        env.mutations("codex"),
        [
            "plugin remove shards@shards-install",
            "plugin marketplace remove shards-install"
        ]
    );
    assert!(!env.path("home/.shards/plugin").exists());
    assert!(std::fs::read_to_string(&config)
        .unwrap()
        .contains("claude-code"));

    env.clear_logs();
    let out = env.ok(&["install", "--undo"]);
    assert!(out.contains("nothing to remove"), "{out}");
    assert!(env.mutations("claude").is_empty());
}

#[test]
fn json_reports_each_agent() {
    let env = Env::new(&["codex"]);
    let out = env.ok(&["--json", "install", "--agents", "claude,codex"]);
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["agents"][0]["agent"], "claude");
    assert_eq!(value["agents"][0]["status"], "missing");
    assert_eq!(value["agents"][1]["status"], "installed");
    let value: Value = serde_json::from_str(&env.ok(&["install", "--json"])).unwrap();
    assert_eq!(value["agents"][1]["status"], "unchanged");
}

// --- with a running daemon -----------------------------------------------------------------

/// A vault with a restricted roster, a fake `codex`, and a daemon already serving it.
fn served_vault() -> common::VaultFixture {
    let f = common::VaultFixture::with(
        "[core]\nvault_path = \"{VAULT}\"\nagent = \"test-agent\"\n\n\
         [tasks]\ncollections = [\"test-agent\"]\n",
    );
    let state = f.dir.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    f.write_bin(
        "codex",
        &CODEX.replace("__STATE__", &state.to_string_lossy()),
    );
    f.cmd().args(["task", "list"]).assert().success();
    assert!(daemon_pid(&f).is_u64(), "the daemon must be running first");
    f
}

/// The fixture's command without the developer's own host profiles.
fn served(f: &common::VaultFixture, args: &[&str]) -> String {
    let (code, out, err) = output(
        f.cmd()
            .env_remove("CODEX_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .args(args),
    );
    assert_eq!(code, 0, "{args:?}\n{out}{err}");
    out
}

fn daemon_pid(f: &common::VaultFixture) -> Value {
    let out = served(f, &["daemon", "status", "--json"]);
    serde_json::from_str::<Value>(&out).unwrap()["pid"].clone()
}

fn assert_new_roster_works(f: &common::VaultFixture) {
    served(f, &["task", "list"]);
    served(f, &["task", "new", "after install", "--owner", "codex"]);
}

#[test]
fn a_roster_change_stops_an_idle_daemon_so_the_next_call_works() {
    let f = served_vault();
    let out = served(&f, &["install", "--agents", "codex"]);
    assert!(out.contains("stopped the daemon"), "{out}");
    assert!(daemon_pid(&f).is_null(), "nothing kept it running before");
    assert_new_roster_works(&f);
}

#[test]
fn a_roster_change_restarts_a_daemon_that_was_kept_running() {
    let f = served_vault();
    served(&f, &["daemon", "start"]);
    let before = daemon_pid(&f);
    let out = served(&f, &["install", "--agents", "codex"]);
    assert!(out.contains("restarted the daemon"), "{out}");
    let after = daemon_pid(&f);
    assert!(after.is_u64() && after != before, "{before} {after}");
    assert_new_roster_works(&f);
}

#[test]
fn a_vault_override_still_stops_the_daemon_of_the_configs_own_vault() {
    let f = served_vault();
    let other = f.dir.path().join("other-vault");
    std::fs::create_dir_all(&other).unwrap();
    let out = served(
        &f,
        &[
            "--vault",
            other.to_str().unwrap(),
            "install",
            "--agents",
            "codex",
        ],
    );
    assert!(out.contains("stopped the daemon"), "{out}");
    assert_new_roster_works(&f);
}

// --- --local ------------------------------------------------------------------------------

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn project(env: &Env) -> PathBuf {
    let dir = env.path("project");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn local(env: &Env, extra: &[&str]) -> (i32, String, String) {
    let dir = project(env);
    output(
        env.cmd()
            .args(["install", "--local", dir.to_str().unwrap()])
            .args(extra),
    )
}

#[test]
fn local_creates_both_files_and_a_rerun_is_byte_identical() {
    let env = Env::new(&[]);
    let dir = project(&env);
    let (code, _, err) = local(&env, &[]);
    assert_eq!(code, 0, "{err}");
    let agents = read(&dir.join("AGENTS.md"));
    assert!(agents.starts_with(&format!("{START}\n## Shards: shared tasks and memory\n")));
    assert!(agents.ends_with(&format!("{END}\n")));
    assert!(
        agents.contains("lasting preferences, corrections and decisions"),
        "{agents}"
    );
    assert_eq!(
        read(&dir.join("CLAUDE.md")),
        format!("{START}\n@AGENTS.md\n{END}\n")
    );

    let before = snapshot(&dir);
    assert_eq!(local(&env, &[]).0, 0);
    assert_eq!(snapshot(&dir), before);

    assert_eq!(local(&env, &["--undo"]).0, 0);
    assert!(!dir.join("AGENTS.md").exists() && !dir.join("CLAUDE.md").exists());
}

#[test]
fn local_defaults_to_the_current_directory() {
    let env = Env::new(&[]);
    env.ok(&["install", "--local"]);
    assert!(env.path("AGENTS.md").is_file());
    assert!(!env.path("home/.shards").exists());
}

#[test]
fn local_keeps_the_users_text_and_line_endings_and_undo_restores_them() {
    let env = Env::new(&[]);
    let dir = project(&env);
    for original in ["# Mine\n", "# Mine\n\n\n", "\u{feff}# Mine\r\nmore\r\n"] {
        std::fs::write(dir.join("AGENTS.md"), original).unwrap();
        std::fs::write(dir.join("CLAUDE.md"), original).unwrap();
        assert_eq!(local(&env, &[]).0, 0);
        let written = read(&dir.join("AGENTS.md"));
        assert!(written.starts_with(original), "{written:?}");
        if original.contains("\r\n") {
            assert_eq!(
                written.matches('\n').count(),
                written.matches("\r\n").count()
            );
        }
        let before = snapshot(&dir);
        assert_eq!(local(&env, &[]).0, 0);
        assert_eq!(snapshot(&dir), before);
        assert_eq!(local(&env, &["--undo"]).0, 0);
        assert_eq!(read(&dir.join("AGENTS.md")), original);
        assert_eq!(read(&dir.join("CLAUDE.md")), original);
    }
}

#[test]
fn local_undo_restores_a_file_without_a_final_newline_byte_for_byte() {
    let env = Env::new(&[]);
    let dir = project(&env);
    for original in ["# Mine", "# Mine\nlast", "a\r\nb", "\u{feff}one", "x\n\n y"] {
        std::fs::write(dir.join("AGENTS.md"), original).unwrap();
        std::fs::write(dir.join("CLAUDE.md"), original).unwrap();
        assert_eq!(local(&env, &[]).0, 0);
        let before = snapshot(&dir);
        assert_eq!(local(&env, &[]).0, 0);
        assert_eq!(snapshot(&dir), before, "{original:?}");
        assert_eq!(local(&env, &["--undo"]).0, 0);
        assert_eq!(read(&dir.join("AGENTS.md")), original);
        assert_eq!(read(&dir.join("CLAUDE.md")), original);
    }
}

#[test]
fn local_undo_refuses_a_block_hidden_by_an_unclosed_fence() {
    for file in ["AGENTS.md", "CLAUDE.md"] {
        let env = Env::new(&[]);
        let dir = project(&env);
        std::fs::write(dir.join(file), format!("```\n{START}\nx\n{END}\n")).unwrap();
        let before = snapshot(&dir);
        let (code, out, err) = local(&env, &["--undo"]);
        assert_eq!(code, 2, "{file}: {out}{err}");
        assert!(err.contains("unclosed code fence"), "{err}");
        assert_eq!(snapshot(&dir), before);
    }
    // With no marker there is nothing to take back.
    let env = Env::new(&[]);
    let dir = project(&env);
    std::fs::write(dir.join("AGENTS.md"), "```\nopen\n").unwrap();
    assert_eq!(local(&env, &["--undo"]).0, 0);
}

#[test]
fn local_replaces_only_the_marked_region() {
    let env = Env::new(&[]);
    let dir = project(&env);
    std::fs::write(
        dir.join("AGENTS.md"),
        format!("top\n{START}\nold\n{END}\nbottom\n"),
    )
    .unwrap();
    assert_eq!(local(&env, &[]).0, 0);
    let written = read(&dir.join("AGENTS.md"));
    assert!(written.starts_with(&format!("top\n{START}\n## Shards")));
    assert!(written.ends_with(&format!("{END}\nbottom\n")));
    assert!(!written.contains("old"));
    assert_eq!(local(&env, &["--undo"]).0, 0);
    assert_eq!(read(&dir.join("AGENTS.md")), "top\nbottom\n");
}

#[test]
fn local_ignores_markers_and_imports_inside_code_fences() {
    let env = Env::new(&[]);
    let dir = project(&env);
    for fence in ["```", "~~~~"] {
        let agents = format!("How it looks:\n{fence}markdown\n{START}\nexample\n{END}\n{fence}\n");
        let claude = format!("{fence}\n@AGENTS.md\n{START}\n{fence}\n");
        std::fs::write(dir.join("AGENTS.md"), &agents).unwrap();
        std::fs::write(dir.join("CLAUDE.md"), &claude).unwrap();
        let (code, _, err) = local(&env, &[]);
        assert_eq!(code, 0, "{err}");
        assert!(read(&dir.join("AGENTS.md")).starts_with(&agents));
        assert!(read(&dir.join("AGENTS.md")).contains("## Shards"));
        assert!(read(&dir.join("CLAUDE.md")).ends_with(&format!("\n{START}\n@AGENTS.md\n{END}\n")));
        let before = snapshot(&dir);
        assert_eq!(local(&env, &[]).0, 0);
        assert_eq!(snapshot(&dir), before);
        assert_eq!(local(&env, &["--undo"]).0, 0);
        assert_eq!(read(&dir.join("AGENTS.md")), agents);
        assert_eq!(read(&dir.join("CLAUDE.md")), claude);
    }
}

#[test]
fn local_refuses_an_unclosed_fence_it_would_append_into() {
    let env = Env::new(&[]);
    let dir = project(&env);
    std::fs::write(dir.join("AGENTS.md"), "```\nopen\n").unwrap();
    let before = snapshot(&dir);
    let (code, _, err) = local(&env, &[]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("fence"), "{err}");
    assert_eq!(snapshot(&dir), before);
}

#[test]
fn local_refuses_broken_markers_and_writes_nothing() {
    for broken in [
        format!("{START}\nx\n"),
        format!("x\n{END}\n"),
        format!("{END}\n{START}\n"),
        format!("{START}\n{END}\n{START}\n{END}\n"),
        format!("{START}\n{END}\n{END}\n"),
    ] {
        for file in ["AGENTS.md", "CLAUDE.md"] {
            for undo in [&[][..], &["--undo"][..]] {
                let env = Env::new(&[]);
                let dir = project(&env);
                std::fs::write(dir.join(file), &broken).unwrap();
                let before = snapshot(&dir);
                let (code, _, err) = local(&env, undo);
                assert_eq!(code, 2, "{file} {broken:?}: {err}");
                assert!(err.contains(file), "{err}");
                assert_eq!(snapshot(&dir), before);
            }
        }
    }
}

#[test]
fn local_adds_no_import_when_claude_md_already_reaches_agents_md() {
    // A link to AGENTS.md, before and after AGENTS.md exists.
    let env = Env::new(&[]);
    let dir = project(&env);
    symlink("AGENTS.md", dir.join("CLAUDE.md")).unwrap();
    assert_eq!(local(&env, &[]).0, 0);
    assert_eq!(local(&env, &[]).0, 0);
    assert_eq!(read(&dir.join("AGENTS.md")).matches(START).count(), 1);
    assert!(!read(&dir.join("AGENTS.md")).contains("@AGENTS.md"));
    assert!(dir.join("CLAUDE.md").is_symlink());

    // AGENTS.md as the link: the block goes into the one real file and the link stays.
    let env = Env::new(&[]);
    let dir = project(&env);
    std::fs::write(dir.join("CLAUDE.md"), "mine\n").unwrap();
    symlink("CLAUDE.md", dir.join("AGENTS.md")).unwrap();
    assert_eq!(local(&env, &[]).0, 0);
    assert!(dir.join("AGENTS.md").is_symlink());
    let written = read(&dir.join("CLAUDE.md"));
    assert_eq!(written.matches(START).count(), 1);
    assert!(!written.contains("@AGENTS.md"));
    assert_eq!(local(&env, &["--undo"]).0, 0);
    assert_eq!(read(&dir.join("CLAUDE.md")), "mine\n");
    assert!(dir.join("AGENTS.md").is_symlink());

    // An import the user wrote.
    let env = Env::new(&[]);
    let dir = project(&env);
    std::fs::write(dir.join("CLAUDE.md"), "intro\n@AGENTS.md\n").unwrap();
    assert_eq!(local(&env, &[]).0, 0);
    assert_eq!(read(&dir.join("CLAUDE.md")), "intro\n@AGENTS.md\n");
}

#[test]
fn local_leaves_a_claude_md_link_to_something_else_alone_and_says_so() {
    let env = Env::new(&[]);
    let dir = project(&env);
    std::fs::write(dir.join("OTHER.md"), "other\n").unwrap();
    symlink("OTHER.md", dir.join("CLAUDE.md")).unwrap();
    let (code, out, err) = local(&env, &[]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("CLAUDE.md") && out.contains("@AGENTS.md"),
        "{out}"
    );
    assert_eq!(read(&dir.join("OTHER.md")), "other\n");
    assert!(dir.join("AGENTS.md").is_file());
}

#[test]
fn local_dry_run_writes_nothing() {
    let env = Env::new(&[]);
    let dir = project(&env);
    let (code, out, err) = local(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("AGENTS.md") && out.contains("CLAUDE.md"),
        "{out}"
    );
    assert!(out.contains(START), "{out}");
    assert!(snapshot(&dir).len() == 1);

    let (code, out, _) = local(&env, &["--json"]);
    assert_eq!(code, 0);
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["files"][0]["action"], "created");
}

#[test]
fn local_needs_an_existing_directory_and_takes_no_agents() {
    let env = Env::new(&[]);
    let (code, _, err) = env.run(&["install", "--local", "nowhere"]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(env.run(&["install", "--local", "--agents", "codex"]).0, 2);
}
