---
type: concept
updated: 2026-12-10
---

# product: Overview

# Shards — Product

Shards is a task manager that humans and their agents share. Its three first-class surfaces are the desktop UI, the `shards` CLI and MCP.
The target local runtime is one `shards-daemon` per vault. The first client that needs vault data
starts it, and other clients attach to it. Closing the UI leaves an active agent session running.
The daemon uses the existing Rust core for every Shards read and write. The five spaces remain
tasks, notes, memories, scratch and assets in the operator’s folder. Local use is free and offline.

The future `shards-server` provides hosted MCP access to a reachable vault daemon. If the machine
holding the vault sleeps, live vault calls are unavailable. Paid multi-device sync and shared
workspaces have separate delivery gates. See the [local daemon design](../../tech/architecture/tech-resident-core-design.md) and [local milestone](../../flows/delivery/plan-resident-core-rollout.md).

Citations `(research: <name> §n)` and `DECISIONS Dn` across `docs/spec/` resolve to
[docs/research/](../../../research/README.md).

**Category (D2, long term):** the multiplayer task manager for humans and agents — backed by
Markdown you own. **Public tagline (Now and Next):** "Todoist-grade tasks for you and your
agents — on Markdown you own." "Multiplayer" enters public copy only at the Team launch.

**Formerly mesh.** Shards grows out of mesh, the Rust CLI and stdio MCP core that is already
delivered with five spaces, atomic claims, a live dependency graph and memories. Peers: [tech.md](../../tech/architecture/README.md), [design.md](../../tech/design-system/README.md),
[plan.md](../../flows/delivery/README.md). Branches: roadmap and KPIs ([product-roadmap.md](../roadmap/README.md)), market
([product-market.md](../market/README.md)), hosting ([product-hosting.md](../hosting/README.md)), CLI ([product-cli.md](../../flows/cli/README.md)).

The locally implemented [private MCP profile](../../tech/surfaces/tech-surfaces-private-remote-mcp-1.md#private-remote-mcp) forwards
calls to the authoritative local vault without a cloud content replica. Separate client
grants identify actors and per-space permissions; the local gateway owns authorization.
Its Vercel/Tailscale deployment remains unproven and requires approval. The future hosted MCP
route authenticates callers at `shards-server` and forwards authorized live operations to the
vault daemon. The separate sync feature owns record replication and export.
See the [private deployment gate](../../flows/delivery/plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance).

Parent: [Section index](README.md).
