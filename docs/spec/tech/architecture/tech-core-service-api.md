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
- Status is the **registry's per-kind row**, not a bucket: `validation`/`ambiguous_slug` 422 · `not_found` 404 · `claim_conflict`/`lock_conflict`/`blocked` 409 · `core_version_mismatch`/`protocol_mismatch` 409 · `core_busy` 503 · `payload_too_large` 413 · `outcome_unknown` 504 · credential 401 · guard or peer credentials 403 · unknown route or `host_*` on the network 404. This replaces the delivered host's "every domain error is 422 `domain`" wrapper; the registry is authoritative and a refusal always carries a body.
- Evolution rules: new optional fields may appear in any envelope; existing field names, types and meanings never change inside a protocol version; a renamed or removed tool requires a protocol bump.

## Bounds

- Request body ≤ **16 MiB**, else 413 `payload_too_large` without reading further. The cap sits **above** the vault's 4 MiB readable/writable document limit, so no write the linked core accepts is refused at the wire; content between 4 and 16 MiB reaches the domain and is refused there with `validation` exit 2 in both modes, and the gateway's delivered 16 MiB `MAX_BYTES` matches this bound.
- 8 concurrent calls; beyond that a 1 s queue deadline, then 503 `core_busy` (exit 1). Concurrency is bounded before any blocking vault work starts.
- A per-call watchdog bounds the core: **10 s** reads → 503 `core_timeout`; **60 s** mutating → 504 `outcome_unknown`. It does not cancel the blocking task, so a slow write still finishes and stays on disk — exactly why a mutating overrun is `outcome_unknown`, never a plain failure: the client re-reads and never reports "not written". Both watchdogs sit above the client deadlines (5 s / 30 s), so the client times out first and the core watchdog only catches orphaned work.

## Streaming and tailing — later

SSE, watch streams and long-running tailing stay local in this slice; a network client polls `shards_recent_activity` or `shards_task_list` instead. Tailing across the tailnet needs its own decision about backpressure and auth for a long-lived connection.

Parent: [Section index](README.md).
