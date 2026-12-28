---
type: tech
applies: "**"
updated: 2026-12-28
---

# tech: Resident core — API
The local daemon protocol carries the existing domain operations with an admitted caller context. MCP tool discovery and hosted authentication remain transport concerns. [Lifecycle](tech-resident-core-lifecycle/README.md) · [transport](tech-resident-core-transport.md).
## Routes
| Route | Auth | Purpose |
|---|---|---|
| `POST /api/call/{tool}?shape=mcp\|cli` | peer uid on the socket (no token check); token on loopback and tailnet | tool-call endpoint shared across eligible clients; tool arguments in JSON |
| `GET /api/health` | socket: peer uid; loopback: none; network: token | `{status, version, protocol, vault, pid, idle_exit_in}`; the legacy `{ok, started_at, uptime_ms, in_flight, idle_ms}` fields stay for TCP consumers |
| `GET /api/capabilities` | authenticated, admitted caller context | operations and optional behaviors available to this caller under the [discovery contract](tech-resident-core-compatibility.md#discovering-operations) |
| `POST /api/shutdown` | socket or loopback only; refuses while `in_flight > 0` | `{mode:"idle"}`; `shards daemon stop` uses it |
| `GET /api/events` (SSE) | authenticated local UI subscription | vault-change events; network tailing is a later item |
## Dispatch and presentation
- The daemon validates the request against the admitted surface, vault, configuration and actor. The same domain implementation serves all clients. Restrict MCP discovery **and invocation** to the session's tool profile. Caller-provided names, response shapes and actor arguments cannot confer authority.
- The daemon admits `host_*` only on a [local UI session](tech-resident-core-transport.md#ui-session-admission). A tool name, response shape, client header or claimed profile cannot create a session. Verify that a generic same-uid socket client and a loopback client with the ordinary token both get 403 `host_tool_refused` for `host_*`, even with forged UI headers. Tailnet calls get 404. MCP never advertises UI tools.
- Carry all existing CLI vault operations and their flags in a versioned, typed local CLI request, including operations without an agent tool, interactive selections, imports, maintenance and asset I/O. Preserve filter and space semantics inside the daemon. This internal dispatch adds no public MCP tool.
- Permit external input files and stdin under existing CLI semantics. Keep vault reads, selection, sandbox checks and writes inside the daemon. For inputs above a single JSON body limit use a bounded local transfer mechanism with equivalent size limits and cleanup. The network tool surface cannot use a local CLI operation or filesystem-transfer path.
- Keep existing MCP structured results and CLI machine JSON, warnings and exit codes. Return structured data for human and dashboard rendering. Clients own prompts, terminal styling and rendering. `shape=cli` can select an encoding only within already-admitted authority.
- The optional tailnet listener admits only agent operations within its token's scopes. Hosted MCP needs verified per-caller context and local authorization on the exact returned snapshot, including private objects. Never translate a remote identity into a trusted local request.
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
- JSON request body ≤ **16 MiB**, else 413 `payload_too_large`. Existing per-operation limits, including the 4 MiB Markdown limit, still apply.
- 8 concurrent calls; beyond that a 1 s queue deadline, then 503 `core_busy` (exit 1). Concurrency is bounded before any blocking vault work starts.
- Ordinary synchronous calls have 10 s read / 60 s mutation watchdogs above the client's 5 s / 30 s deadlines. A watchdog cannot claim that work already dispatched was canceled.
- **Long operations** run as daemon-owned jobs. Classify them at admission, including ranked search and recall, reindex/ingest, imports and Todoist sync. Admission and status polls are individually bounded IPC exchanges. Issue a private operation handle bound to the vault, authorized caller and operation. Limit queued/running jobs, retained results and retention time; active jobs count as in flight until the underlying work finishes.
- The daemon applies each operation's existing limits. `indexed` may spend 30 s per search invocation before local fallback and 600 s per index create/update invocation by default. A positive `SHARDS_INDEXED_TIMEOUT_MS` overrides either budget. Include fallback, all required invocations and postprocessing in the job lifetime. Imports and Todoist retain their domain limits, locking, retries and final report. Generic RPC watchdogs apply to the job exchanges only.
- Public clients retain the original synchronous command/tool contract. Poll the handle until completion and return the normal result or domain failure. A dropped status exchange may reconnect to the same admitted job. A lost mutation admission, missing handle or lost terminal result yields `outcome_unknown` if execution may have started. Never submit the mutation a second time. Expiry and restarts must not turn unknown outcomes into a success or a fresh dispatch.
## Compatibility
The [compatibility contract](tech-resident-core-compatibility.md) defines wire changes, mixed-release admission, optional-feature discovery and operator recovery.
## Deferred
Streaming and tailing over the network are out of scope now: `/api/events` is local-only and the network API is request/response, so a network client polls
`shards_recent_activity` or `shards_task_list` instead. A tailing design needs authenticated long-lived streams, backpressure, reconnect and cursor
semantics, and a decision about whether a dropped stream may replay events; none of that is settled here.
