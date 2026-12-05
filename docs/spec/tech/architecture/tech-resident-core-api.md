---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — API
One endpoint, one dispatcher, one error envelope. The API is the MCP agent surface carried over
HTTP, not a second verb set and not the future `shards-server` OAuth API.
## Routes
| Route | Auth | Purpose |
|---|---|---|
| `POST /api/call/{tool}` | token (+ peer uid on UDS) | one agent verb per request; body is the tool's JSON arguments |
| `GET /api/health` | loopback: none; network: token | version, protocol, vault, pid, idle countdown |
| `POST /api/shutdown` | token + loopback/UDS only | graceful stop; `shards core stop` uses it |
| `GET /api/events` | token + loopback/UDS only | vault-change SSE; local only in this version |

Per-domain routes (`/api/tasks`, `/api/notes`) are rejected. One route means one authorization
point, one body limit, one error mapping, and the same `Host::call` dispatch the MCP server uses.
## Verbs
The verbs are the agent MCP table (the 40 `shards_*` tools) minus every `host_*` name. `host_*`
stays UI-only and is refused before dispatch on every transport. `shards_health` may answer through
`/api/call` like any tool; `/api/health` is the transport probe and is not a verb.

Network scopes classify verbs, not routes: read verbs need `read`, mutating verbs need `write`.
Unknown tool names are 422 `unknown_tool`; a known write verb without `write` is 403
`scope_denied`.
## Success and error shape
`POST /api/call` returns HTTP 200 with `{"value": <tool result>}` exactly as `Host::call` does
today. It preserves the tool's own `list`/`next_cursor` fields where they exist. Machines key on
`kind`, never on a message.

| Status | `kind` | When |
|---|---|---|
| 400 | `bad_request` | malformed JSON or a missing path segment |
| 401 | `unauthorized` | missing/unknown token |
| 403 | `forbidden` | wrong peer uid, `scope_denied`, `identity_mismatch`, `host_tool_refused` |
| 409 | `version_mismatch` | protocol or semver major differs |
| 413 | `body_too_large` | body over 1 MiB |
| 422 | `unknown_tool` / domain kinds | dispatch or verb failure; existing exit-code mapping |
| 429 | `rate_limited` | token over its request budget |
| 500 | `internal` | a panic or unhandled core error; no trace in the body |

A version-mismatch body:
`{"kind":"version_mismatch","message":"core 0.2.0 (protocol 1), client 0.3.0 (protocol 2)",
"next_action":"run shards core stop, then retry","core_version":"0.2.0","core_protocol":1,
"client_version":"0.3.0","client_protocol":2}`.
## Compatibility
`x-shards-protocol` is an integer. Additive response fields and new tools do not bump it. A renamed
tool, a new required argument, a changed error `kind` or a changed success envelope does. Semver
major changes are refused even at the same protocol integer. There is no silent downgrade and no
retry on mismatch.
## Deferred
Streaming and tailing over the network are out of scope now: `/api/events` is local-only, and the
network API is request/response. A tailing design needs authenticated long-lived streams,
backpressure, reconnect and cursor semantics, and a decision about whether a dropped stream may
replay events; none of that is settled here. `recent-activity` remains a polling read, not a tail.
