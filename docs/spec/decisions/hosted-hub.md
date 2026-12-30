---
type: decision
updated: 2026-12-30
---

# Hosted hub

**Decision (owner, 2026-12-28):** the single-owner remote hub is a self-hosted Docker container.
Synced tasks remain available while the laptop holding the full vault sleeps.

- **Server** — `crates/shards-server` serves Streamable HTTP using Rust, `rmcp` and `axum`.
- **Rules:** the Rust core is the only implementation of task rules, merges and authorization.
- **Auth:** one bearer API key per agent. The hub stores only its hash. A key is scoped to spaces
  and to read or write, expires, can be revoked and is rate limited. Laptops sync with device
  keys. An admin secret guards management. OAuth 2.1, accounts, teams and billing are later scope.
- **Storage:** tasks are Markdown files on a mounted persistent volume. SQLite holds keys, settings,
  sync bookkeeping and a redo journal. It also holds task text in two cases: the text of a write
  until the volume has it, and the last text of a deleted task for 30 days, which delete-versus-edit
  merges need. One instance serves one vault.
- **Network** — Public HTTPS supports cloud agents. The platform or reverse proxy provides TLS.
- **Hosting:** any host with Docker and a persistent disk. No platform is chosen or required.
- **Sync:** the first release syncs tasks only. The hub orders revisions and decides claims.
  Todoist syncs only from the hub once a vault is linked. The laptop uses the same HTTP routes.
- `shards sync` and `shards setup` are approved command groups.
- This work runs before the 30-day dogfood gate.

**Why:** cloud agents work while the laptop sleeps. A container runs anywhere and others can
deploy it, without platform lock-in. A native core needs no WASM and has no 128 MB isolate or
40 MiB vault limit. One language serves the hub. Files stay the source of truth.

**Replaces:** the forwarding execution boundary in [remote MCP](../features/remote-mcp/product.md)
and the server, storage and client-state choices in [sync](../features/sync/tech.md) for the
single-owner release. Their account, team and billing requirements remain later scope.

**Status:** Fly.io passed HTTPS health after restart, task and Todoist sync, and read-only task MCP
in a fresh Codex desktop session. Write, memory and linked-vault acceptance remain open. See the
[deployment guide](../../hub-deployment.md). Railway and Render also await hosted acceptance.

## One endpoint per linked vault

- Use one Rust hub MCP URL and one scoped key per agent per vault. Keep local Desktop and the
  daemon. Recommend replacing the local MCP entry only after a remote-only workflow passes.
- First extend task sync to full shared and private memory Markdown, including existing records,
  edits, deletes, conflict copies and tombstones. Require explicit memory access. Hub revisions
  settle replicated changes. Task and memory operations keep working while the laptop sleeps.
- Then bring the private gateway's admission, visibility and outcome rules into the Rust hub
  and linked daemon. The daemon owns notes, projects, scratch and assets through an authenticated
  outbound link. A disconnected link returns vault_unavailable for dependent operations.
  Search reports missing authorized spaces. Reconcile uncertain mutations before retrying.
- A fully authorized linked vault must support all 43 local operations. Require separate
  opt-ins for note adoption, memory supersession, forgetting and guide access on the unified
  hub. Preserve existing grants and the legacy gateway exclusions. Enforce the same checks
  on nested inputs, resource reads and compact branches. Full access still respects ownership.
- Share the Rust catalog and branch policy across transports. Retain the private gateway for
  migration until its supported workflows pass on the unified endpoint. Then retire
  `services/shards-remote` and `crates/shards-gateway` together. Keep the
  [private contract](../tech/surfaces/tech-surfaces-private-remote-mcp-1.md) for parity checks.
- `shards setup` is not built. A laptop links to the hub with `shards sync setup`.

Parent: [Tech hub](../tech.md).
