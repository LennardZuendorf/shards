---
type: tech
applies: "**"
updated: 2026-12-10
---

# Architecture overview

| Component | Runs where | Owns |
|---|---|---|
| Shards UI | Desktop shell, or browser dev client | Human interaction, drafts, rendering and local OS affordances. Its vault calls and change subscription connect to the daemon. |
| `shards` CLI | Terminal | Arguments, prompts, presentation and exit codes. Delegates vault operations to the daemon. |
| Shards MCP | Local stdio adapter or hosted MCP endpoint | Tool discovery, profiles and protocol envelopes. Both routes converge on the selected daemon for local vault operations. |
| `shards-daemon` | Vault machine, one instance per vault | Runs the synchronous Rust core, maintains entity-level atomicity, observes external edits and serves requests independently of client lifetime. |
| `shards-server` | Future remote deployment | Authenticates hosted MCP callers and reaches the daemon subject to caller grants and vault availability. Separate sync work owns replicas and offline semantics. |

[Process diagram and implementation status](tech-resident-core-design.md) · [Local and remote trust](tech-security-model.md).

Parent: [Section index](README.md).
