---
type: flow
updated: 2026-12-10
---

# product-cli: Overview

# CLI and MCP conventions — Product

The UI, CLI and MCP are peers. Every CLI vault command connects to the selected vault's
`shards-daemon`, starting it on demand. Human, quiet and JSON output use the same vault
operation. The CLI handles arguments, prompts, styling, exit codes and terminal interaction.
Help, version, shell completions and config bootstrap run locally. `shards init` may create
the vault directory and config before a daemon exists. Vault records go through the daemon.
`shards daemon` is the operator's lifecycle command family.

Local MCP speaks stdio to its client and forwards vault tools with that session's tool profile
and actor. Remote MCP is the same user-facing surface via the future `shards-server`, with
authenticated grants for the request. The [consumer contract](../../tech/architecture/tech-resident-core-consumers.md)
governs connection failures, recovery and the desktop connection.

Parent: [Section index](README.md).
