---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — API
One endpoint, one dispatcher, one error envelope. The API is the MCP agent surface carried over HTTP, not a second verb set and not the future
`shards-server` OAuth API. [Lifecycle](tech-resident-core-lifecycle/README.md) · [transport](tech-resident-core-transport.md).
## Routes
| Route | Auth | Purpose |
|---|---|---|
| `POST /api/call/{tool}?shape=mcp\|cli` | peer uid on the socket (no token check); token on loopback and tailnet | one call endpoint for every verb; body is the tool's JSON arguments |
| `GET /api/health` | socket: peer uid; loopback: none; network: token | `{status, version, protocol, vault, pid, idle_exit_in}`; the legacy `{ok, started_at, uptime_ms, in_flight, idle_ms}` fields stay for TCP consumers |
| `POST /api/shutdown` | socket or loopback only; refuses while `in_flight > 0` | `{mode:"idle"}`; `shards core stop` uses it |
| `GET /api/events` (SSE) | local only in this slice | vault-change events; network tailing is a later item |
Per-domain routes (`/api/tasks`, `/api/notes`) are rejected: ~40 tools sit behind one dispatcher and one tool table, so per-domain routes would
duplicate that table and version it twice. One route means one authorization point, one body limit, one error mapping and the same `Host::call`
dispatch the MCP server uses, with the tool name as data in the path and the arguments as the body — unchanged from the spike, so `forward.rs` keeps it.
## Verbs
The verbs are the agent MCP tool table — the same names, schemas and results `shards-mcp` already exposes. This endpoint adds no verb, and the
surface-honesty rule still holds: a new verb needs a spec change and explicit sign-off. `host_*` tools are served on the **local listener only** and
answer 404 on the network one; they stay UI-only in every direction. CLI-only concerns never travel: human rendering, `--space` selection, prompts, the
dashboard. Network scopes classify verbs, not routes: read verbs need `read`, mutating verbs need `write`; unknown tool names are 422 `unknown_tool` and a
known write verb without `write` is 403 `scope_denied`.
## Two shapes, one renderer
Default `shape=mcp` returns `{"value": <the tool's structuredContent>}`, the shape `Host::call` already returns, and it preserves the tool's own
`list`/`next_cursor` fields where they exist. `shape=cli` applies the same serialisation the linked CLI uses for `--json`: it closes the spike's "most
verbs' CLI shape is not their MCP shape" gap with one shared serializer instead of a projection per verb, so the core renders and the client prints.
Human output, colours and tables are never sent; the wire carries data, and machines key on `kind`, never on a message.
## Error envelope and status
`{kind, code, message, next_action?}`, where **`code` is the CLI exit status** and the client reproduces the core's code instead of inventing one. Status
is the registry's per-kind row, not a bucket, and every refusal carries a body: a bare status is not an answer.
| Status | `kind` | When |
|---|---|---|
| 400 | `bad_request` | malformed JSON or a missing path segment |
| 401 | `unauthorized` | missing or unknown token |
| 403 | `forbidden`, `scope_denied`, `identity_mismatch`, `host_tool_refused`, a wrong peer uid | refused before dispatch |
| 404 | `not_found`, unknown route, any `host_*` on the network | nothing to dispatch |
| 409 | `claim_conflict`, `lock_conflict`, `blocked`; `protocol_mismatch`, `core_version_mismatch` | domain conflict or version refusal |
| 413 | `payload_too_large` | body over 16 MiB, without reading further |
| 422 | `validation`, `ambiguous_slug`, `unknown_tool` | verb or dispatch failure, existing exit-code mapping |
| 429 | `rate_limited` | token over its request budget |
| 500 | `internal` | a panic or unhandled core error; no trace in the body |
| 503 | `core_busy`, `core_timeout` | queue deadline exhausted, or the read watchdog fired |
| 504 | `outcome_unknown` | the mutation watchdog fired; the write may have landed |
A version refusal is `{"kind":"protocol_mismatch","code":1,"message":"core speaks protocol 2, client 1"}` plus `next_action`, `core_version`, `core_protocol`, `client_version` and `client_protocol`; the kind is `core_version_mismatch` when the semver major differs, not the protocol integer.
## Bounds
- Request body ≤ **16 MiB**, else 413 `payload_too_large`. The cap sits **above** the vault's 4 MiB document limit, so no write the linked core accepts is refused at the wire; content between 4 and 16 MiB reaches the domain and is refused there as `validation` (exit 2) in both modes.
- 8 concurrent calls; beyond that a 1 s queue deadline, then 503 `core_busy` (exit 1). Concurrency is bounded before any blocking vault work starts.
- A per-call watchdog bounds the core: **10 s** reads → 503 `core_timeout`, **60 s** mutating → 504 `outcome_unknown`; it does not cancel the blocking task, so a slow write still lands — why a mutating overrun is `outcome_unknown` and why the client re-reads instead of reporting "not written". Both sit above the client deadlines (5 s / 30 s), so the client times out first.
## Compatibility
`x-shards-protocol` is an integer. Additive response fields and new tools do not bump it; a renamed tool, a new required argument, a changed error `kind`
or a changed success envelope does. New optional fields may appear in any envelope, but existing field names, types and meanings never change inside a
protocol version. Semver major changes are refused even at the same protocol integer: there is no silent downgrade and no retry on mismatch.
## Deferred
Streaming and tailing over the network are out of scope now: `/api/events` is local-only and the network API is request/response, so a network client polls
`shards_recent_activity` or `shards_task_list` instead. A tailing design needs authenticated long-lived streams, backpressure, reconnect and cursor
semantics, and a decision about whether a dropped stream may replay events; none of that is settled here.
