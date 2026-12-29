---
type: decision
updated: 2026-12-28
---

# Hosted hub

**Decision (owner, 2026-12-28):** the single-owner remote hub is a self-hosted Docker container.
It holds its own copy of the synced tasks. The laptop keeps a full vault and syncs with the hub.
Remote calls do not depend on a reachable vault machine.

- **Server:** one native Rust server, `crates/shards-server`. It serves MCP Streamable HTTP with
  the official `rmcp` SDK on `axum`.
- **Rules:** the Rust core is the only implementation of task rules, merges and authorization.
- **Auth:** one bearer API key per agent. The hub stores only its hash. A key is scoped to spaces
  and to read or write, expires, can be revoked and is rate limited. Laptops sync with device
  keys. An admin secret guards management. OAuth 2.1, accounts, teams and billing are later scope.
- **Storage:** tasks are Markdown files on a mounted persistent volume. SQLite holds keys, settings,
  sync bookkeeping and a redo journal. It also holds task text in two cases: the text of a write
  until the volume has it, and the last text of a deleted task for 30 days, which delete-versus-edit
  merges need. One instance serves one vault.
- **Network:** the hub is publicly reachable over HTTPS, because not every cloud agent can join a
  private network. The platform or a reverse proxy provides TLS. Network restriction is not part
  of this release.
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

**Status:** the container is built in `crates/shards-server` and is not deployed. No image is
published: it is built from source ([server guide](../../../crates/shards-server/README.md)). The
next step is deployment and hub acceptance on the owner's host.

`services/shards-remote` and `crates/shards-gateway`
([private gateway](../tech/surfaces/tech-surfaces-private-remote-mcp-1.md)) retire after hub
acceptance. `shards setup` is not built; a laptop links to the hub with `shards sync setup`.

Parent: [Tech hub](../tech.md).
