//! The per-invocation context: merged flags, the lazily loaded config, and tty state.

use std::cell::OnceCell;
use std::sync::Arc;

/// Immutable configuration and verified remote authority for one shared dispatch.
#[derive(Clone, Debug)]
pub struct CallCtx {
    pub cfg: Arc<Config>,
    pub principal: Option<crate::mcp::remote::Principal>,
}

use crate::config::{load_config, Config};
use crate::error::{Result, ShardsError};
use crate::globals::GlobalOpts;
use crate::style::{Caps, Style};

#[derive(Debug, Default)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum DeleteApproval {
    #[default]
    Local,
    AskClient,
    Confirmed(String),
}

/// Everything a verb needs that is not its own arguments.
///
/// The config is loaded lazily through [`Ctx::cfg`], so `init`, `completions`, `config path`,
/// `mcp` and `--version` never require one.
#[derive(Debug)]
pub struct Ctx {
    cfg: OnceCell<Config>,
    pub g: GlobalOpts,
    pub tty: bool,
    pub(crate) caps: Caps,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) delete_approval: DeleteApproval,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) config_revision: Option<String>,
}

impl Ctx {
    /// A context for these global flags, detecting whether stdin is a terminal.
    pub fn new(g: GlobalOpts) -> Ctx {
        let tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
        let mut g = g;
        g.normalize();
        Ctx {
            cfg: OnceCell::new(),
            g,
            tty,
            delete_approval: DeleteApproval::Local,
            config_revision: None,
            caps: Caps::detect(),
        }
    }

    /// A context with an explicit config, for tests and for the MCP server.
    pub fn with_config(g: GlobalOpts, config: Config, tty: bool) -> Ctx {
        let cell = OnceCell::new();
        let _ = cell.set(config);
        let mut g = g;
        g.normalize();
        Ctx {
            cfg: cell,
            g,
            tty,
            delete_approval: DeleteApproval::Local,
            config_revision: None,
            caps: Caps::OFF,
        }
    }

    /// The effective config, loading it on first use.
    pub fn cfg(&self) -> Result<&Config> {
        if let Some(cfg) = self.cfg.get() {
            return Ok(cfg);
        }
        let loaded = load_config(self.g.config.as_deref(), self.g.vault.as_deref())?;
        let _ = self.cfg.set(loaded);
        self.cfg
            .get()
            .ok_or_else(|| ShardsError::Validation("config was not loaded".to_string()))
    }

    /// The config, if a verb has loaded it.
    pub fn loaded_cfg(&self) -> Option<&Config> {
        self.cfg.get()
    }

    /// Merge a subcommand's local `--json` / `--quiet` / `--owner` into the globals.
    pub fn coalesce(&mut self, json: bool, quiet: bool, owner: Option<String>) {
        self.g.coalesce(json, quiet, owner);
    }

    /// OR a subcommand's local `--mine` into the global one.
    pub fn coalesce_mine(&mut self, mine: bool) {
        self.g.mine = self.g.mine || mine;
    }

    /// The styling for stdout under the current flags (disabled for tests and machine output).
    pub fn style(&self) -> Style {
        self.caps.stdout(self.g.json, self.g.quiet)
    }

    /// The styling for stderr under the current flags.
    pub fn style_err(&self) -> Style {
        self.caps.stderr(self.g.json, self.g.quiet)
    }

    /// The style to draw the mark in on stdout, or `None` where it must not appear.
    pub fn mark(&self) -> Option<Style> {
        self.caps.mark(self.g.json, self.g.quiet)
    }

    /// Whose name a styled row shows as `you`: `[core].me`, else the acting identity.
    pub fn you(&self) -> Option<&str> {
        let me = self.cfg().ok().and_then(|cfg| cfg.core.me.as_deref());
        me.filter(|name| !name.is_empty()).or_else(|| self.actor())
    }

    /// Test seam: replace the detected terminal capabilities.
    pub fn with_caps(mut self, caps: Caps) -> Ctx {
        self.caps = caps;
        self
    }

    /// `--json` or `--quiet`.
    pub fn is_machine(&self) -> bool {
        self.g.is_machine()
    }

    /// Who is running the command: the global `--owner`, else `[core].agent`.
    pub fn actor(&self) -> Option<&str> {
        if let Some(owner) = self.g.owner.as_deref() {
            return Some(owner);
        }
        self.cfg().ok().and_then(Config::agent)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::config::test_support::config_for;

    #[test]
    fn actor_prefers_the_global_owner() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = config_for(dir.path());
        let ctx = Ctx::with_config(GlobalOpts::default(), cfg.clone(), false);
        assert_eq!(ctx.actor(), Some("test-agent"));
        let g = GlobalOpts {
            owner: Some("alice".into()),
            ..GlobalOpts::default()
        };
        let ctx = Ctx::with_config(g, cfg, false);
        assert_eq!(ctx.actor(), Some("alice"));
    }

    #[test]
    fn config_is_only_loaded_when_asked_for() {
        let g = GlobalOpts {
            config: Some(std::path::PathBuf::from("/definitely/not/here.toml")),
            ..GlobalOpts::default()
        };
        let ctx = Ctx::new(g);
        assert!(!ctx.is_machine());
        assert_eq!(ctx.cfg().unwrap_err().code(), 2);
    }

    #[test]
    fn you_is_core_me_else_the_acting_identity() {
        let who = |me: Option<&str>, owner: Option<&str>| {
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = crate::config::test_support::config_for(dir.path());
            cfg.core.agent = Some("agent".to_string());
            cfg.core.me = me.map(str::to_string);
            let g = GlobalOpts {
                owner: owner.map(str::to_string),
                ..GlobalOpts::default()
            };
            Ctx::with_config(g, cfg, false).you().map(str::to_string)
        };
        let cases = [
            (Some("ada"), None, "ada"),
            (Some("ada"), Some("bob"), "ada"),
            (Some(""), None, "agent"),
            (None, None, "agent"),
            (None, Some("bob"), "bob"),
        ];
        for (me, owner, expected) in cases {
            assert_eq!(
                who(me, owner).as_deref(),
                Some(expected),
                "{me:?} {owner:?}"
            );
        }
    }
}
