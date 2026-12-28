---
type: tech
applies: "**"
updated: 2026-12-28
---

# tech-core: Overview

# Shards core — Tech

The Rust library implements the five Markdown spaces, atomic writes, locks, search and domain errors.
In the target architecture, one `shards-daemon` per vault runs that library for the UI, CLI and MCP.
It observes external edits and keeps Markdown authoritative. Independent callers retain their own
actor, presentation and protocol. A remote request to `shards-server` (not built) runs
the same library on the server's synced copy, with its authenticated principal and grants.

Today the root crate also ships linked CLI and stdio MCP entry points, and the desktop embeds
the host library. The [rollout](../../flows/delivery/plan-resident-core-rollout.md) tracks their
migration. The [daemon design](../architecture/tech-resident-core-design.md) owns the target
process topology. See [per-verb behaviour](../surfaces/README.md) for the domain contract.

Parent: [Section index](README.md).
