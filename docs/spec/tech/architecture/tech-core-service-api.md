---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — API surface

The wire contract every consumer shares. Lifecycle: [lifecycle](tech-core-service-lifecycle.md) · transport: [transport](tech-core-service-transport.md) · exposure: [network threat model](tech-core-service-network-threat.md).

## Routes

| Route | Availability | Purpose |
|---|---|---|
| `POST /api/call/{tool}?shape=mcp\|cli` | local and network (network excludes `host_*`) | one call endpoint for every verb |
| `GET /api/health` | local; network requires the token | `{ok, version, protocol, pid, vault, started_at, uptime_ms, in_flight, idle_ms}` — the text `ok` it answers today becomes this JSON |
| `POST /api/shutdown` | **local only** | `{mode:"idle"}`; refuses while `in_flight > 0` |
| `GET /api/events` (SSE) | **local only** in this slice | vault change events; network tailing is a later item |

**One call endpoint, not per-domain routes.** There are ~40 tools behind one dispatcher and one tool table; per-domain routes would duplicate that table and version it twice. The tool name is data in the path, the arguments are the body — unchanged from the spike, so `forward.rs` and existing tests keep their contract.

## Which verbs travel

- The **agent MCP tool table** — the same names, schemas and results `shards-mcp` already exposes. This endpoint adds no verb, and the surface-honesty rule still holds: a new verb needs a spec change and explicit sign-off.
- `host_*` tools are served on the **local listener only** and answer 404 on the network one. They stay UI-only in every direction.
- CLI-only concerns never travel: human rendering, `--space` selection, prompts, the dashboard.

## Two shapes, one renderer

- Default `shape=mcp` returns `{"value": <the tool's structuredContent>}` — the shape `Host::call` already returns.
- `shape=cli` applies the same serialisation the linked CLI uses for `--json`. This closes the spike's "most verbs' CLI shape is not their MCP shape" gap with one shared serializer instead of a projection per verb, and it keeps the wire honest: the core renders, the client prints.
- Human output, colours and tables are never sent. The wire carries data.

## Versioning and errors

- Every request sends `x-shards-protocol: 1`; a mismatch is HTTP 409 `{kind:"protocol_mismatch", code:1, message:"core speaks protocol 2, client 1"}` and is not dispatched.
- Error envelope: `{kind, code, message, next_action?}` where **`code` is the CLI exit status**. This fixes the spike's exit-code collapse (every 4xx became 2, so a missing task could not exit 3): the client reproduces the core's code instead of inventing one.
- Status mapping follows the [error kind registry](../core/tech-core-contracts-1.md#error-kind-registry) per kind: 401 credential · 403 guard or peer credentials · 404 unknown route or `host_*` on the network · 409 protocol/version mismatch · 422 domain, validation or unknown tool · 503 shutting down or over the queue deadline. This replaces the host's current "every domain error is 422 `domain`" wrapper; a refusal always carries a body.
- Evolution rules: new optional fields may appear in any envelope; existing field names, types and meanings never change inside a protocol version; a renamed or removed tool requires a protocol bump.

## Bounds

- Request body ≤ 1 MiB, else 413 without reading further.
- 8 concurrent calls; beyond that a 1 s queue deadline, then 503 `core_busy`. Concurrency is bounded before any blocking vault work starts.
- A per-call watchdog (25 s) reports 503 `core_timeout` for a call that overruns; it does not cancel the blocking task, so a slow write still finishes and its result stays on disk. The client's own deadline is the primary bound (see transport).

## Streaming and tailing — later

SSE, watch streams and long-running tailing stay local in this slice; a network client polls `shards_recent_activity` or `shards_task_list` instead. Tailing across the tailnet needs its own decision about backpressure and auth for a long-lived connection.

Parent: [Section index](README.md).
