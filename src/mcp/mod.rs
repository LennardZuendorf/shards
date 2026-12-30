//! The stdio MCP server: JSON-RPC 2.0 over newline-delimited stdin/stdout.
//!
//! Forty-three tools over the same domain seams the CLI calls, an instructions block built
//! once from the config, and a hand-rolled protocol loop — no MCP crate, no async runtime, and
//! nothing that can make a tool failure kill the process. A client may mount a subset of the
//! table through a [`ToolProfile`] (`shards mcp --tools memory`), so one server can be handed to
//! a session that is only allowed to remember.

pub mod catalog;
pub mod errors;
pub mod guide;
pub mod instructions;
pub mod proto;
pub mod remote;
pub mod schema;
mod session;
mod stdio;
pub mod surfaces;
pub mod tools;

use crate::config::Config;
use crate::error::ShardsError;

pub use stdio::{serve, serve_as, serve_stdio, serve_stdio_code, serve_with_config};

/// The server name every client sees.
pub const SERVER_NAME: &str = "shards";

/// The 43 registered tools, in registration order (final.md §10).
pub const TOOL_NAMES: [&str; 43] = [
    "shards_note_get",
    "shards_note_list",
    "shards_task_get",
    "shards_task_list",
    "shards_search",
    "shards_health",
    "shards_recent_activity",
    "shards_build_context",
    "shards_graph",
    "shards_project",
    "shards_session_start",
    "shards_note_new",
    "shards_note_append",
    "shards_task_new",
    "shards_task_append",
    "shards_note_update",
    "shards_note_adopt",
    "shards_note_claim",
    "shards_note_release",
    "shards_task_claim",
    "shards_task_release",
    "shards_task_finish",
    "shards_task_update",
    "shards_task_cancel",
    "shards_memory_new",
    "shards_memory_append",
    "shards_memory_update",
    "shards_memory_supersede",
    "shards_memory_forget",
    "shards_memory_get",
    "shards_memory_list",
    "shards_memory_recall",
    "shards_scratch_set",
    "shards_scratch_append",
    "shards_scratch_get",
    "shards_scratch_list",
    "shards_asset_get",
    "shards_asset_list",
    "shards_asset_attach",
    "shards_task_block",
    "shards_task_unblock",
    "shards_task_next",
    "shards_guide",
];

/// The tools carrying `destructiveHint: true`. Pinned by the plugin-bundle test: cancelling a
/// task and forgetting a memory are the only two writes an agent cannot undo.
pub const DESTRUCTIVE_TOOLS: [&str; 2] = ["shards_task_cancel", "shards_memory_forget"];

/// The eight memory tools, in registration order: the whole of the `memory` profile.
pub const MEMORY_TOOLS: [&str; 8] = [
    "shards_memory_new",
    "shards_memory_append",
    "shards_memory_update",
    "shards_memory_supersede",
    "shards_memory_forget",
    "shards_memory_get",
    "shards_memory_list",
    "shards_memory_recall",
];

/// The env var the flagless `shards-mcp` shim reads its profile from.
pub const ENV_TOOLS: &str = "SHARDS_MCP_TOOLS";

/// The subset of the table one client mounts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum ToolProfile {
    /// Every registered tool. The default.
    #[default]
    All,
    /// The eight memory tools and nothing else — a session that may remember, not act.
    Memory,
    Compact,
    Agent,
    Tasks,
    Knowledge,
    Readonly,
    MemoryCompact,
}

impl ToolProfile {
    /// Every profile name, in the order help lists them.
    pub const NAMES: [&'static str; 8] = [
        "all",
        "memory",
        "compact",
        "agent",
        "tasks",
        "knowledge",
        "readonly",
        "memory_compact",
    ];

    pub fn parse(name: &str) -> Option<Self> {
        <Self as clap::ValueEnum>::from_str(name.trim(), true).ok()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Memory => "memory",
            Self::Compact => "compact",
            Self::Agent => "agent",
            Self::Tasks => "tasks",
            Self::Knowledge => "knowledge",
            Self::Readonly => "readonly",
            Self::MemoryCompact => "memory_compact",
        }
    }

    pub fn compact(self) -> bool {
        !matches!(self, Self::All | Self::Memory)
    }

    /// Whether this profile mounts `tool`. A tool outside the profile is unknown to the client,
    /// so `tools/list` hides it and `tools/call` refuses it.
    pub fn mounts(self, tool: &str) -> bool {
        match self {
            ToolProfile::All => true,
            ToolProfile::Memory => MEMORY_TOOLS.contains(&tool),
            profile => catalog::mounts(profile, tool),
        }
    }
}

/// The MCP protocol version this server speaks.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// The instructions block, built once at startup. Pure, and at most
/// [`instructions::BUDGET_BYTES`] UTF-8 bytes.
pub fn build_instructions(cfg: Option<&Config>) -> String {
    instructions::build(cfg)
}

/// The JSON error payload an MCP `ToolError` carries as its message.
pub fn tool_error(e: &ShardsError) -> String {
    errors::envelope_text(e)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_table_is_forty_three_unique_names() {
        let mut sorted = TOOL_NAMES.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 43);
        assert_eq!(TOOL_NAMES.first(), Some(&"shards_note_get"));
        assert_eq!(TOOL_NAMES.last(), Some(&"shards_guide"));
    }

    #[test]
    fn no_tool_name_contains_a_withheld_substring() {
        // `forget` is deliberately absent: memory forget is the one removal an agent may run,
        // and it is announced rather than smuggled in.
        for name in TOOL_NAMES {
            for banned in ["delete", "daemon", "reindex", "status", "remove", "clear"] {
                assert!(!name.contains(banned), "{name} contains {banned}");
            }
        }
    }

    #[test]
    fn destructive_is_exactly_cancel_and_memory_forget() {
        assert_eq!(
            DESTRUCTIVE_TOOLS,
            ["shards_task_cancel", "shards_memory_forget"]
        );
        for name in DESTRUCTIVE_TOOLS {
            assert!(TOOL_NAMES.contains(&name));
        }
    }

    #[test]
    fn the_memory_profile_is_exactly_the_memory_family() {
        assert_eq!(MEMORY_TOOLS.len(), 8);
        for tool in MEMORY_TOOLS {
            assert!(TOOL_NAMES.contains(&tool), "{tool} is not registered");
            assert!(tool.starts_with("shards_memory_"), "{tool}");
            assert!(ToolProfile::Memory.mounts(tool), "{tool}");
        }
        let family = TOOL_NAMES
            .into_iter()
            .filter(|name| name.starts_with("shards_memory_"))
            .collect::<Vec<_>>();
        assert_eq!(family, MEMORY_TOOLS.to_vec());
        assert!(!ToolProfile::Memory.mounts("shards_task_list"));
        assert!(ToolProfile::All.mounts("shards_task_list"));
    }

    #[test]
    fn profile_names_parse_and_round_trip() {
        assert_eq!(ToolProfile::parse("all"), Some(ToolProfile::All));
        assert_eq!(ToolProfile::parse(" Memory "), Some(ToolProfile::Memory));
        assert_eq!(ToolProfile::parse("invalid"), None);
        assert_eq!(ToolProfile::default(), ToolProfile::All);
        for name in ToolProfile::NAMES {
            assert!(ToolProfile::parse(name).is_some(), "{name}");
        }
    }

    #[test]
    fn tool_error_is_the_cli_envelope() {
        let payload = tool_error(&ShardsError::NoteNotFound("x".into()));
        assert!(payload.contains("\"kind\":\"not_found\""));
        assert!(payload.contains("\"message\":\"note not found: x\""));
    }
}
