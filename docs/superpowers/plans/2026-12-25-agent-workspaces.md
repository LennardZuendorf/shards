---
updated: 2026-12-25
---

# Agent workspaces: first slice

**Spec:** [agent workspaces](../specs/2026-12-25-agent-workspaces-design.md). Test first.

| Unit | Work | Check |
|---|---|---|
| 1 | `[agents].dir` config; `src/domain/agents.rs`: discover, routines, scaffold | `cargo test -p shards agents` |
| 2 | Folder agents pass `validate_owner`; hub member list includes them | `tests/agent_cli.rs` |
| 3 | `shards agent list\|show\|new` through the daemon | `tests/agent_cli.rs` |
| 4 | `host_members` includes folder agents | `cargo test -p shards-host` |
| 5 | Decision note, README, config example, agent sign-off list | `vibe-spec validate`, `task check` |
