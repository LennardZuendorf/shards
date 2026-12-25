---
type: decision
updated: 2026-12-23
---

# Hosted hub

**Decision (owner, 2026-12-22):** remote agents use an always-on hub that holds its own copy of
the synced tasks. The laptop keeps a full vault and syncs with the hub. Remote calls no longer
depend on a reachable vault machine.

- The hub is a TypeScript Cloudflare Worker with one Durable Object per vault.
- The Rust core runs inside it as WASM and remains the only implementation of task rules,
  merges and authorization. TypeScript owns transport, tokens and storage plumbing.
- The first release syncs tasks. The hub orders revisions and decides claims.
- Todoist syncs only from the hub once a vault is linked.
- `shards sync` and `shards setup` are approved command groups.
- This work runs before the 30-day dogfood gate.

**Why:** cloud agents work while the laptop sleeps, and forwarding cannot serve them. A second
TypeScript implementation of the rules would drift. The
[spike](../../research/shards-hub-spike.md) ran the core in the Workers runtime.

**Replaces:** the forwarding execution boundary in [remote MCP](../features/remote-mcp/product.md)
and the server, storage and client-state choices in [sync](../features/sync/tech.md) for the
single-owner release. Their account, team and billing requirements remain future scope. The
[private gateway](../tech/surfaces/tech-surfaces-private-remote-mcp-1.md) stays until the hub passes acceptance.

**Status:** the [hub service](../../../services/shards-hub/README.md), task sync and Todoist on the
hub are built and tested locally. Nothing is deployed. `shards setup` is not built. See the
[design](../../superpowers/specs/2026-12-22-shards-hub-design.md) and
[plan](../../superpowers/plans/2026-12-22-shards-hub.md).

Parent: [Tech hub](../tech.md).
