# Shards research

The research and decisions behind Shards. These are dated notes, not documentation: where a note
and the [specification](../spec/README.md) disagree, the specification wins. Older notes use the
project's former name, `mesh`.

## Use

The specs cite these files:

- `(research: <name> §n)` → `docs/research/<name>.md`, section n.
- `DECISIONS Dn` → [DECISIONS.md](DECISIONS.md), decision Dn.

## Layout

### Decision brief (2026-10-15)

| File | Covers |
|---|---|
| [DECISIONS.md](DECISIONS.md) | Product decisions: name, positioning, personas, delegation, pricing, task model v2, identity, architecture, principle reversals, roadmap |
| [BUILD.md](BUILD.md) | Build contract used for the first prototype (workspace layout, transport, host tools, frontend ownership) |
| [market.md](market.md) | Competitors, parity matrix, human+agent task category, memory tools, pricing, name collisions |
| [taskui.md](taskui.md) | Analysis of the obsidian-taskui reference UI: features, anatomy, what to port |
| [memory-ux.md](memory-ux.md) | Memory and scratchpad management UX across products; screens and gaps |
| [codebase.md](codebase.md) | Pre-pivot core map: embedding API, rename blast radius, task-model gaps |
| [sync.md](sync.md) | Sync architecture options and the chosen record-sync design |
| [todoist-dogfood.md](todoist-dogfood.md) | Todoist sync dogfood log: what ran, what it found, what is open |
| [mcp-oauth.md](mcp-oauth.md) | Remote MCP over Streamable HTTP with OAuth 2.1: spec, clients, crates, identity |
| [tauri.md](tauri.md) | Tauri 2.12 + React stack, IPC, plugins, browser mode, versions |

### Later research

[Earlier designs and implementation evidence](feature-history.md) links the original
agent, hub and desktop plans to their current contracts and outstanding checks.

| File | Covers |
|---|---|
| [private-remote-review.md](private-remote-review.md) | Review of the private remote access proposal (2026-10-28) |
| [private-remote-feasibility.md](private-remote-feasibility.md) | What is and is not proven for private remote MCP (2026-11-02) |
| [resident-core-spec-gap-report.md](resident-core-spec-gap-report.md) | Approved versus merged daemon specs (2026-12-05) |
| [shards-hub-spike.md](shards-hub-spike.md) | Whether the Rust core runs on Cloudflare Workers (2026-12-22) |
| [local-agent-harness/](local-agent-harness) | Agent hook, skill and packaging tests |
| [release-pipeline/](release-pipeline) | Release verification records |

Back to the [README](../../README.md).
