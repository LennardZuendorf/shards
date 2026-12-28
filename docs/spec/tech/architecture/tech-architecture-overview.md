---
type: tech
applies: "**"
updated: 2026-12-28
---

# Architecture overview

| Component | Runs where | Owns |
|---|---|---|
| Shards UI | Desktop shell, or browser dev client | Human interaction, drafts, rendering and local OS affordances. Its vault calls and change subscription connect to the daemon. |
| `shards` CLI | Terminal | Arguments, prompts, presentation and exit codes. Delegates vault operations to the daemon. |
| Shards MCP | Local stdio adapter or hosted MCP endpoint | Tool discovery, profiles and protocol envelopes. The local route uses the daemon. The hosted route runs the same core in `shards-server`. |
| `shards-daemon` | Vault machine, one instance per vault | Runs the synchronous Rust core, maintains entity-level atomicity, observes external edits and serves requests independently of client lifetime. |
| `shards-server` | Docker container on any host with a persistent disk; one instance per vault; built, not deployed | Authenticates remote callers, runs the Rust core on its synced copy, orders revisions, decides claims and runs Todoist sync for a linked vault. Task files live on the volume; SQLite beside them holds keys, settings, revisions and a redo journal. [Decision](../../decisions/hosted-hub.md). |

[Process diagram and implementation status](tech-resident-core-design.md) · [Local and remote trust](tech-security-model.md).

Parent: [Section index](README.md).
