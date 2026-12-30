# Shards MCP · Feature plan

**Spec:** [Shards hub design](../specs/2026-12-22-shards-hub-design.md) with the [hosted hub decision](../../spec/decisions/hosted-hub.md)

**Proposal for local stdio and one linked remote MCP** · Baseline `0d934c1` · Three SOL workstreams covering operations, protocol and rollout

Start with full two-way memory sync, then route live vault operations through one hub URL. Pilot a **13-tool agent** and a **25-tool compact** catalog that retains all 43 local capabilities. A profile chooses the work an agent can attempt. Each tool offers related operations with explicit parameters. Require equal in-scope completion and lower context cost before considering a default change.

| Catalog | Visible tools | Reduction | Definition bytes |
|---|---:|---:|---:|
| All today | 43 | — | 41,513 |
| Reviewed subset, benchmark only | 19 | 56% | 23,446 |
| Compact proposal | 25 | 42% | 33,741 |
| Agent proposal | 13 | 70% | 20,961 |

The measured sizes come from the UTF-8 compact JSON tool array of a configured test vault and its projected subset. The 19-tool control adds scratch save/restore and memory append to the original 16. Use it to distinguish gains from filtering and gains from consolidation. Larger parameter schemas may offset savings. Measure actual host context separately.

## Implementation evidence · local pilot

MCP Python SDK 1.29.0 negotiated 2025-11-25 with the built stdio binary and the
Rust hub on loopback. These measurements use the UTF-8 compact JSON array of SDK
tool definitions, with absent fields omitted. The HTTP key had all five spaces
and all four additional permissions. All schemas passed JSON Schema 2020-12
validation. Actual model tokens, cache behavior and task success rates remain unmeasured.

| Profile | Tools | Stdio bytes | HTTP bytes |
|---|---:|---:|---:|
| all | 43 | 41,513 | 41,492 |
| compact | 25 | 33,741 | 33,058 |
| agent | 13 | 20,961 | 20,278 |
| tasks | 10 | 16,485 | 15,802 |
| readonly | 11 | 14,698 | 14,678 |
| knowledge | 9 | 10,293 | 10,273 |
| memory_compact | 5 | 7,273 | 7,273 |

Both SDK sessions listed prompts, read the created task via its resource URI,
claimed it, finished it and verified completion through a fresh query. The HTTP
integration suite covers the grant matrix below. The local binary smoke test
in `crates/shards-server/e2e/forwarding.sh` exercises the outbound link, projects,
scratch, asset attachments to a task and private memory, receipt lookup and daemon shutdown.

The live link polls once per second and accepts one operation at a time. A busy link
refuses another operation before dispatch. Task and memory writes use the hub directly.
Graph queries traverse authorized notes, tasks and memories in both directions. Context follows outgoing links.
The binary test checks two-hop traversal, denied spaces, private targets and offline results.
The recovery suites exercise journal replay, tombstone expiry, lost replies, stale leases
and interrupted attachment phases. The sync suite also kills and restarts the server during writes. Hosted restore
and downgrade rehearsals remain pending. Keep the existing default and the
migration gateway until the hosted acceptance and client evaluation below are complete.

## 1. Experience and scope

An agent browses ready work through `task_query` or atomically selects and claims via `task_assignment`. It verifies the returned holder, then appends intent. When waiting for a person it records the question, adds the wait tag, saves private scratch and releases. On resume it reads the task, reclaims, restores scratch, clears the tag and appends evidence before finishing. A recurring task returns the next date unless explicitly ended. When a lesson is worth retaining, recall first and extend a matching memory.

Keep the vault Markdown format. Add opt-in replication and scopes without expanding existing grants. Before implementation, approve the new names and profile values through the Shards feature process. The hosted-hub decision now covers the linked endpoint.

### One URL and one scoped agent key per linked vault

Configure only the hub’s HTTPS `/mcp` endpoint for the pilot agent. The Fly.io read-only task check in a fresh desktop Codex session is reported evidence for that path alone. All extensions below are proposed. Desktop and the daemon keep managing local files. Leave roster, settings UI, provider configuration and naming work separate.

```text
Fresh Codex session → Rust hub /mcp → scoped catalog
                          │
          ┌───────────────┴───────────────┐
     Hub revision authority         Local write authority
     Tasks and memories             Notes and projects
     Available offline*             Scratch and assets
          ↕ two-way sync                 ↕ live link
          └───────── Local daemon ────────┘
                          ↕
                  Markdown and Desktop
```

*Offline here means the laptop is asleep while the agent can reach Fly.io.* An offline local edit remains pending until sync. The hub orders accepted revisions and task claims. Local-only operations never write to a hub fallback copy.

### First milestone · Full memory sync

1. **Negotiate before copying.** In `src/sync/{client,link,state,record}.rs` and `crates/shards-server/src/sync/`, add a versioned memory capability and explicit opt-in for trusted linked devices. Separate a device’s full replica permission from agent access. Disclose that private Markdown will reside on the hub volume and trusted replicas. Require explicit enablement before upload. Existing task-only links and keys retain their behavior. A mixed-version peer sees only its supported stream. Keep separate memory cursors, bases and pending batches so upgrades cannot skip records. Never treat a disabled space as empty.
2. **Backfill in both directions.** Introduce validated memory keys for canonical m- IDs and separate memory conflict keys. Scan existing records on both peers. Transfer complete Markdown including frontmatter, unknown fields, references, multiline bodies and ownership. Never use recall summaries as sync input. Validate the memory type, ID and safe destination. Preserve unchanged source bytes, handle moves by ID and quarantine malformed or duplicate identities. Page within existing size limits. Report oversized items without silently advancing their bases. Match identical initial copies and preserve both versions of divergent same-ID records.
3. **Order edits and deletes.** Extend `src/sync/{pass,hub,merge}.rs` and server vault, database, journal, stream and restore handling. Keep task claims and Todoist rules out of memory merges. Compare both sides with the last acknowledged base. Apply one-sided changes, combine disjoint edits after validation, and preserve concurrent incompatible bodies as deterministic restricted conflict copies. Resolve owner and visibility together. Never broaden visibility by merging. Quarantine ambiguous ownership for owner review. A verified deletion of a tracked record creates a revisioned tombstone. An unreadable root, interrupted scan or missing permission never implies deletion. In a delete/edit race preserve the edit privately for recovery and retain the tombstone until explicit resolution.
4. **Recover safely.** Persist request identity and changes before sending. Replay the same sync request to obtain the original verdict. Use the redo journal for hub changes, compare before replacing local files, then advance bases and finally cursors. Test crashes at each boundary, repeated tombstones, edits during a pass and a lost acknowledgment. Apply the existing 30-day deleted-body window to memory with equivalent privacy. Retain revision fences beyond body expiry or force a fresh snapshot for stale devices. Rejoining must never resurrect a deleted memory. Rehearse restore and downgrade on an isolated volume before Fly rollout.
5. **Authorize existing tools.** Extend server key issuance, storage and principal construction with opt-in `memories:read` for get, list and recall and `memories:write` for those plus new, append and update. Reuse those operations in compact query, recall and write. Implement supersede and forget as separately authorized operations in section 2. Syncing file deletions is independent of granting an MCP delete tool. Preserve shared visibility and enforce private ownership on original and resulting records using the authenticated actor. Deny owner spoofing and unauthorized visibility changes. Apply object checks before ranking, counts, links, resource reads, related records and error rendering. Keep conflict copies, private text and tombstone bodies out of diagnostics and other agents' results.

### Second milestone · Live operations through the same endpoint

Bring the gateway behavior into Rust. Reuse its policy code and contract tests. Keep the legacy bridge operational for migration without making it a production dependency of the unified path.

- **Bind one live route.** The linked daemon opens an authenticated outbound channel with a vault-bound device identity and explicit forwarding permission. Bind the active connection to vault ID, device, supported operations and a renewable lease. Fence superseded sessions. Never route ambiguously between devices. Require fresh grant and actor checks at admission and local execution. Send a bounded canonical request with deadline and correlation ID. Never forward the agent bearer key to a laptop.
- **Assign the writer.** Route note reads, creation, updates, appends, adoption, note locks, project reads, agent-namespaced scratch and asset operations to the daemon only. Validate target ownership and visibility before attachments. Use local asset handles, never arbitrary cloud paths. For a note, the daemon applies the embed and both related links. For a task or memory, reserve the local asset by ID and revision, authorize both records, then have the hub append the embed and update the parent link once. The daemon finalizes the sidecar link. Persist a common operation ID and phase at both ends. Reconcile any incomplete phase against its writer before continuing. Test disconnects after each commit and require exactly one embed and both links after recovery. Recheck the current grant and lease generation immediately before local execution and sidecar finalization. On revocation fence stale requests, preserve already committed phases and require authorized reconciliation. Keep private parent identifiers out of unauthorized sidecar reads.
- **Report availability.** Keep eligible tools discoverable during temporary disconnection. Return `vault_unavailable` with `not_started` for an offline local-only action before dispatch. Include authorized missing spaces in partial search, context and session results, for example `{"partial":true,"missing_spaces":["notes","scratch","assets"]}`. Apply authorization before fan-out, merge by canonical space and ID, preserve source and deterministic ordering, then paginate. Never expose denied spaces or turn an incomplete search into a definitive empty result. If no requested source can answer, return unavailable.
- **Reconcile writes.** Bind each durable verdict to vault, authenticated actor, operation, request ID and argument digest. Reject ID reuse with changed arguments. Provide authenticated outcome lookup on the same endpoint, restricted to the caller and current permissions. Test denied lookups. Persist request identity and the execution boundary. Before admission, timeouts can return not started. After possible execution return `outcome_unknown` and a request reference. Reconcile against a recorded verdict or fresh authoritative read before any retry. Never automatically re-execute an MCP mutation or switch writers. Same-ID sync replay and verdict lookup remain permitted to recover a recorded outcome. Test a disconnect before dispatch, after commit, during revocation and on reconnect.

### Fresh Codex acceptance and cutover

Use a disposable linked vault, two distinct agent identities and a fresh Codex session for each. Configure only the remote MCP URL and that actor’s key. Verify the discovered server and evidence from canonical reads, with no local MCP or CLI fallback.

| Test | Required observation |
|---|---|
| Tasks and existing memory | Claim, append and finish a task. Backfill pre-existing shared and private Markdown from each side. Compare complete records and owners. |
| Both write directions | Create and edit remotely, sync and inspect local Markdown. Edit locally, sync and read remotely. Exercise deletion in each direction through trusted replica fixtures, conflict recovery and retry without duplication. |
| Agent isolation | Both see shared memory. Agent B cannot read, search for, infer counts about or change A’s private record via tools, templates or related results. A task-only key sees no memory. |
| Connected daemon | Read and update a note, resolve its project, round-trip scratch and attach a supported asset. Verify the affected local files and exact actor. |
| Sleeping laptop | Disconnect the daemon. Continue task and memory writes on the hub, verify explicit local failures and partial search. Reconnect and verify convergence and uncertain-write reconciliation. |
| Compatibility | Exercise old task-only links, upgrades, expired grants, stale devices after retention and same-ID conflicts. Compare legacy and compact operation coverage. |

Recommend replacing an agent’s local MCP entry only after its actual required workflows pass these checks. If any dependency is missing, retain the prior configuration. Roll back by restoring that entry and disabling live routing, preserving sync state and pending changes. Retire the separate gateway only after parity and rollback evidence. Record host versions, grant scopes, timestamps and redacted results. Never publish keys or private bodies.

## 2. Profile contracts

For local stdio, select one catalog per connection through the existing CLI flag or shim environment variable. Only `all` and `memory` ship today. Counts assume all spaces and a matching daemon. Use explicit allowlists so a future addition requires a decision.

| Profile | Count | Membership |
|---|---:|---|
| all | 43 | Existing names, current default and rollback |
| memory | 8 | Existing memory verbs including forget |
| compact | 25 | Entire new map below |
| agent | 13 | All task tools except cancel, plus search, context, session_start, memory_recall, memory_write, scratch_query, scratch_write |
| tasks | 10 | All seven task tools plus search, context, session_start |
| knowledge | 9 | Four note tools plus search, context, project, asset_query, asset_attach |
| readonly | 11 | Five overview tools, five family queries and memory_recall |
| memory_compact | 5 | Five compact memory tools including forget |

**Branch limits.** In agent, memory_write permits create and append only. scratch_write permits set. scratch_query permits get. No implicit cancellation, memory replacement or destructive tools. In tasks, restrict cross-space operations to task data or omit unsupported branches. Apply the same rule to knowledge for notes and assets, including linked records, activity, search hits and project summaries. Only advertise branches that can meet the restriction. Profiles limit operations and do not replace vault authorization. Keep read-only selection separate from atomic claiming.

**Discovery pipeline**

```text
profile × daemon capabilities × permitted data
        ↓
eligible operations and input fields
        ↓
tools  |  resources  |  prompts  |  instructions
        ↓
validate each call again → existing operation → bounded result
```

Generate each surface from one registry with a stable public name, operation, underlying verb, allowed inputs, annotations, required capabilities and response schema. Use the same selection in listing and dispatch. A guessed name, branch, URI or prompt cannot reach an omitted operation. Preserve claim identity and agent-specific scratch namespaces across all paths. Omit empty tools. Reconnect for profile changes.

### One catalog for local and remote MCP

**Release requirement.** Deliver the same consolidation, profile selection, descriptions, structured results, resource templates and prompt recipes on local stdio, the unified Rust hub and its linked-vault path. Ship each surface only after its own parity tests pass. Local success alone cannot close this feature.

| Configured transport and grant | Legacy | Compact | Agent |
|---|---:|---:|---:|
| Local, all spaces | 43 | 25 | 13 |
| Unified hub, full linked grant | 43 | 25 | 13 |
| Unified hub, all spaces without extra allowances | 39 | 22 | 13 |
| Hub, tasks:write + memories:write | 24 | 14 | 11 |
| Hub, tasks:write | 18 | 11 | 9 |
| Hub, tasks:read | 8 | 5 | 4 |

These are projections under the proposed policy. Legacy means the original names exposed under the same grant. Verify them on the wire. The same merge rules yield smaller remote catalogs because a grant can remove a branch or an entire tool. Guide adds one legacy name and one context branch. It does not add another compact name. The three extra mutations each add one legacy and one compact name.

- **Hub read** gets task_query with get and list, search, context with activity, graph and build_context, session_start and health. Agent drops health. Hub write adds the six other task tools and the next branch. Agent also drops cancel. Task-only keys keep every returned record and link task-scoped. Memory-enabled keys add six legacy, three compact or two agent tools when granted write access.
- **Unified remote** requires independent permission for each operation below. A grant with only space access retains the existing four exclusions. Expose templates and recipes only when their required operations are available.
- **Remote selection** belongs to the operator. Add an optional profile to the server-side hub key settings and retain legacy gateway grant settings during migration. Missing selection preserves legacy behavior. Authenticate first and resolve the current selection on every request. Reject unknown or incompatible selections at configuration time. A client cannot widen a profile via arguments or headers. Changing a profile requires rediscovery. Fence queued calls by checking the current profile and allowance generation at admission, execution and each phase finalization.

### Full remote parity

**Target for a fully authorized linked vault.** All 43 canonical operations must be reachable through the unified endpoint, including all 25 compact names. The agent profile deliberately exposes 13. Profiles narrow grants. They never add permissions. Current Fly.io and private gateway behavior stays unchanged until the new server passes acceptance.

| Operation | Proposed grant in addition to the selected profile | Authority and required behavior |
|---|---|---|
| `note_adopt` | `notes:write` plus `notes:adopt` | Linked daemon only. Resolve each vault-relative path inside the permitted notes root. Reject absolute and process-relative paths. Validate owner and visibility before mutation, including existing frontmatter. Preserve note IDs and report any committed prefix of a batch. Return only permitted relative paths. |
| `memory_supersede` | `memories:write` plus `memories:supersede` | Hub. Require a writable target and a visible replacement in the same vault. Recheck both under the write transaction. Reject links that would expose a private replacement to a broader audience. Replicate the resulting Markdown. |
| `memory_forget` | `memories:write` plus `memories:forget` | Hub. Keep the destructive hint and verify ownership at commit. Commit removal, revision, tombstone and request verdict together. Strip the trash field from both result channels. Use the verdict callback in the hub vault transaction. Test offline replicas rejoining after deletion. |
| `guide` and `context(op=guide)` | `guide:read` | Hub. Serve the same authorized topics through tools and the guide resource. Render against actual profile and grant, including claim guidance and skill topics. Remove local paths, private data, unavailable operations and local-only identity arguments. No daemon needed. |

**Enforcement.** Add a versioned operation allowance to the Rust principal alongside existing space scopes. Treat the new grant names as proposed values. Existing keys default to no extra allowances. Keep the old gateway policy intact. On the unified path change discovery, argument validation, object checks, redaction and dispatch together. Check the original canonical operation even when reached through a merged tool, prompt recipe, URI or nested argument. In particular, omit and reject `memory_new.supersedes` and its compact create equivalent unless both the profile and the key permit supersession. Validate before creating any file. Record any partial outcome explicitly.

**Implementation blockers identified in review.** Changing the policy table alone would leave these paths incomplete.

- In `src/domain/notes.rs`, authorize under lock before returning even an already-adopted ID. Record a durable per-item verdict and expose only a safe structured committed prefix after partial failure. Reconcile a lost reply by request ID.
- In `src/domain/memories.rs`, local forget uses OS trash. The hub must instead use a journaled delete with ownership rechecked under lock. For supersession, resolve both IDs and serialize checks and mutation. The existing target-only update cannot establish replacement visibility.
- Creation with `supersedes` currently commits the new record before attempting the old update. Preserve two-phase behavior with a durable created ID and explicit link verdict. Recheck permissions before phase two. After a lost reply recover the existing ID and reconcile the link without creating again.
- Project schemas, examples, prompts, resource text and host recipes per transport. Local session claims can carry harness, session and label. Remote claim, release and next must omit and reject those inputs. Use only the verified token actor. Keep hosts requiring verified local session bindings on their local entry until an equivalent remote binding is tested.

**Verification.** Require live remote-only traces for all four operations before cutover. For each row test a successful authorized call, removal of just that allowance, revocation after listing, a direct call by name and every applicable alternate route. Confirm zero unauthorized side effects. Run guide and memory lifecycle calls while the laptop is asleep. For note adoption exercise disconnection before admission and after a partial commit. Verify results against the actual files and revisions. The linked hub needs explicit opt-in grants for notes, scratch and assets as well as tasks and memories. Bind project reads to notes access.

### Shared Rust implementation

```text
stdio Session              unified hub /mcp
     |                            |
     +----------------------------+
                        |
     shared catalog, profile and branch resolution
                        |
     canonical operation + validated arguments
                        |
     existing authorization, domain calls and redaction
```

1. **One definition.** Add a shared Rust catalog module under `src/mcp/` alongside `schema.rs`. Each branch references an existing canonical verb and, where needed, fixed arguments. Project it with the requested profile, supported daemon fields and a policy predicate over canonical verbs. Generate descriptions, schema branches, hints, instructions, links, resources and prompt eligibility from this projection. Preserve legacy schemas verbatim. Share typed rendering and errors, leaving transport framing and persistence in the adapters.
2. **One resolution path.** Resolve the public name and operation against that same projection, validate the selected branch, inject fixed values and produce exactly one canonical call. Authorize the canonical operation again at execution using the current principal and object visibility. Never pass a compact alias to a legacy policy or accept a hidden canonical tool as a public shortcut. Keep write effects separate from authorization requirements. Even the read-only next preview still requires tasks:write remotely.
3. **Local.** Use the shared projection in `src/mcp/session.rs` and shared resolution before the daemon call. Enforce permitted operations and fixed arguments at the daemon boundary too. A user-supplied claim flag cannot turn preview into a claim.
4. **Hub.** Replace unqualified `principal.tools()` discovery in `crates/shards-server/src/mcp/mod.rs` with that projection using the authorized key. Resolve inside the existing authenticated request scope. Preserve vault transaction, commit outcome, limits and `Server::call_in` validation. Bind resource reads to the same principal and snapshot. Never cache grant-specific discovery across principals.
5. **Linked daemon.** Port the admission, creation preparation, deadline and outcome behavior from crates/shards-gateway/src/http.rs to the authenticated Rust route in section 1. Keep the existing private service as a compatibility reference. Do not build a parallel compact catalog in TypeScript.

## 3. Operation map

### Complete mapping

Every name in this table takes the `shards_` prefix. `tool(operation)` identifies one schema branch. Standalone tools retain their existing typed arguments without an operation field.

| Area | Compact tool | Existing operations |
|---|---|---|
| Tasks · 7 | `task_query` | `get` ← `task_get`, `list` ← `task_list`, `next` ← `task_next` with claiming off |
| | `task_create` | `task_new` |
| | `task_append` | `task_append` |
| | `task_update` | `patch` ← `task_update`, `finish` ← `task_finish` |
| | `task_assignment` | `claim` ← `task_claim`, `release` ← `task_release`, `claim_next` ← `task_next` with claiming on |
| | `task_dependency` | `block` ← `task_block`, `unblock` ← `task_unblock` |
| | `task_cancel` | `task_cancel` |
| Notes · 4 | `note_query` | `get` ← `note_get`, `list` ← `note_list` |
| | `note_write` | `create` ← `note_new`, `append` ← `note_append`, `update` ← `note_update` |
| | `note_lock` | `claim` ← `note_claim`, `release` ← `note_release` |
| | `note_adopt` | `note_adopt` |
| Memories · 5 | `memory_query` | `get` ← `memory_get`, `list` ← `memory_list` |
| | `memory_recall` | `memory_recall` |
| | `memory_write` | `create` ← `memory_new`, `append` ← `memory_append`, `update` ← `memory_update` |
| | `memory_supersede` | `memory_supersede` |
| | `memory_forget` | `memory_forget` |
| Scratch · 2 | `scratch_query` | `get` ← `scratch_get`, `list` ← `scratch_list` |
| | `scratch_write` | `set` ← `scratch_set`, `append` ← `scratch_append` |
| Assets · 2 | `asset_query` | `get` ← `asset_get`, `list` ← `asset_list` |
| | `asset_attach` | `asset_attach` |
| Overview · 5 | `context` | `recent_activity` ← `recent_activity`, `build_context` ← `build_context`, `graph` ← `graph`, `guide` ← `guide` |
| | `session_start` | `session_start` |
| | `search` | `search` |
| | `health` | `health` |
| | `project` | `project` |

### Operation and dispatch contracts

- Use a required `op` discriminant for merged tools. Advertise a `oneOf` of closed object branches with fixed `op` values, branch-specific required fields, types and existing defaults. Validate the selected branch before dispatch and reject missing or unknown operations, unknown keys, and fields from sibling branches. Derive compact validation and schema from the same branch definitions. Return the existing response per operation, including warnings, errors and `outcome_unknown` behavior.
- `task_query(get)` requires a task ID. `list` keeps all current filters, limits and sorting. `next` selects the highest-priority ready task using `mine`, `project` and `tags` and performs no writes. `task_assignment(claim_next)` accepts those selectors plus `strict`. Only local callers may also supply `harness`, `session` and `label`. It calls the existing select-and-confirm claim operation with claiming on and retains its bounded retry on a lost race. Callers choose a branch without supplying a `claim` flag.
- `task_assignment(claim|release)` requires a task ID. Preserve same-session ownership checks, stale takeover, conflicts, and the existing branch-specific identity and session fields. Keep `strict`, `claimer` and `label` on `claim`, and `owner` on `release`. Explicit release has no override for an active claim. `task_update(patch)` changes metadata, permits only `open` as a status update and preserves dependency replacement alongside other fields in the same mutation. Accountable ownership stays a metadata field and `claimed_by` stays controlled by the claim operations.
- `task_update(finish)` requires a task ID and accepts only `outcome`, `expected_due`, and `final` as optional finish fields. Preserve recurring due-date advancement, stale due guards, `next_due`, single terminal outcome and unblocking reports. `task_dependency(block|unblock)` requires a task ID, adds a list of blockers or removes selected/all blockers through the existing cycle, lock and mirror rules. The unblock branch requires `on` with at least one ID or `all:true` and preserves legacy all-blockers behavior when both are given. `task_cancel` takes a task ID and an optional reason and keeps its destructive hint.
- Subject to transport and profile restrictions, for all other merged branches reuse each existing operation's exact arguments and behavior, including note claim versus release permissions, scratch identity, search modes and memory visibility. Keep hints at tool level conservative. Mark a tool read-only if all branches read, and idempotent only if every branch carries the existing idempotent classification. Keep destructive operations in standalone tools. Document retry behavior for the individual branches of mixed tools.
- Resolve compact inputs to the existing canonical operation and arguments before shared dispatch. Gate dispatch by the selected profile, and keep authorization and redaction keyed to the canonical operation. The hub and linked daemon must filter the advertised branches and authorize calls independently per branch, including preserving the existing `tasks:write` requirement for both legacy next-task paths and enforcing the four explicit allowances above on the unified hub. The retiring gateway retains its original exclusions.

### Acceptance checks

- Verify real stdio `tools/list` returns exactly 25 distinct compact tools and reaches every one of the 43 existing operations. Exercise both branches of legacy `task_next`. Check that schemas and runtime validation agree for valid calls, missing or unknown `op`, sibling fields, missing identifiers and invalid enums or value types. Compare serialized catalog size against the current catalog and report both byte counts, since fewer tools can still produce larger schemas.
- Compare every mapped operation with its legacy equivalent against isolated matching vault fixtures, including results, warnings, failures and resulting vault state. Cover empty and filtered next queries, simultaneous claims, strict blocked claims, same-session no-ops, release and takeover, dependency cycles and mirror updates, and cancel retries. Verify read-only next leaves the vault unchanged. For recurring finish, cover stale `expected_due`, retry after advancement, series completion with `final:true`, and repeated one-off finish.
- Verify legacy/default clients, the memory-only profile, the existing remote scope and redaction tests, and CLI and desktop contracts. Confirm compact initialization and guide instructions refer only to tools available to that client. Before making compact available to the guarded harness, exercise claim, atomic next claim, append, release, finish, and cancel through each supported host's actual hook payload shape.

## 4. Model-facing contract

### Descriptions agents can act on

Use the first sentence to distinguish intent. Follow with the return value or an important side effect. Keep long procedures in guide topics. Generate the 25 descriptions and every argument description from the registry. Include real literals, units, defaults, required combinations, identifier format and omission versus null. Test examples against the wire schema in CI.

| Tool | Proposed description |
|---|---|
| task_query | Read one task by ID, list matching tasks, or preview the next ready task. Returns details for get and matching records for list. Use task_assignment to reserve work. |
| task_assignment | Claim or release a task, or select and claim the next ready task in one call. Verify the returned holder before working. Use task_update to change the accountable owner. |
| task_update | Patch fields, reopen a task or finish an occurrence. Finishing a recurring task advances its due date. Read the current task before retrying an uncertain finish. |
| search | Find matching records across permitted spaces. Returns ranked hits and search mode. Use memory_recall for past decisions and preferences. |
| memory_recall | Retrieve relevant memories by meaning and importance. Check for an existing match before saving a new lesson. |
| context | Read a guide topic, recent activity, graph or related context for a record. Choose session_start to resume your own work. |

Remove references to unavailable alternatives when rendering a profile. Separate literal legacy and compact examples in the plugin. Fix legacy `shards_task_get` guidance to use `id`, including the embedded guide. Keep existing task mutation argument `task_id` for direct delegation.

### Example compact calls

Each line shows the name and arguments of a separate tools/call request. The examples use local stdio. On the hub omit harness, session and label from the schema and call. The authenticated key supplies identity. The last line is an alternative to patching. The dispatcher must reject an attempt to combine both in one call.

```json
{"name":"shards_task_query","arguments":{"op":"get","id":"t-123"}}
{"name":"shards_task_query","arguments":{"op":"list","mine":true,"limit":5}}
{"name":"shards_task_assignment","arguments":{"op":"claim_next","strict":true,"mine":true,"harness":"codex","session":"s1","label":"Review"}}
{"name":"shards_task_update","arguments":{"op":"patch","task_id":"t-123","tags":"+needs-input"}}
{"name":"shards_task_update","arguments":{"op":"finish","task_id":"t-123","expected_due":"2026-12-30","outcome":"Verified the change"}}
```

**Compatibility gate.** Use an object root. Test branch schemas against installed clients before scaling beyond tasks. If a host rejects top-level unions, use a closed object with an enum for `op`, shared properties defined once and supported conditional constraints. Always apply strict branch validation server-side. If a host loses essential constraints or makes more invalid calls, retain the legacy catalog for that host. Never fall back to untyped JSON dispatch.

## 5. Choose the right MCP surface

| Surface | Who initiates | Purpose | Tools-only equivalent |
|---|---|---|---|
| Instructions | Server at initialization | Identity, profile, essential coordination and recovery | Always available at handshake |
| Tools | Model | Search, parameterized reads and mutations | Primary workflow |
| Resources | Client | Selected content by URI or guide topic | Family query get or context guide |
| Prompts | User via client | Reusable pickup and resume procedures | Same steps via context guide and tools |

### MCP resources and prompts

- Advertise resources and prompts independently at initialization when the compact profile has eligible entries. Start with one profile-aware `shards://guide` resource and one template each for `shards://task/{id}`, `shards://note/{id}`, and `shards://memory/{id}`, subject to the tools and spaces mounted in the session. List the permitted guide in `resources/list` and the templates in `resources/templates/list`. Use canonical IDs, require a valid URI and ID for the requested type, and return a consistent unavailable error for unknown or inaccessible records. Avoid enumerating vault contents in discovery. Use paginated discovery where needed. Serve bounded `text/markdown` from the same authorized hub or daemon read as the corresponding tool. Render only fields that surface already returns. Keep subscriptions and change notifications out of the first contract.
- Offer two read-only prompt recipes, `shards_pick_up_task` with an optional task ID and `shards_resume_task` with a task ID. A prompt yields short instructions for picking or resuming, verifying the claim, recording evidence and finishing or releasing. Fetching a prompt performs no mutations. Omit a prompt when its required tool workflow is unavailable. Keep instruction text in one source shared by prompts, initialization guidance and the relevant `context` guide topic. Return vault text as resource or tool data. A heading or embedded instruction inside vault content does not authorize actions.
- A client with tool support alone can complete both recipes with `shards_task_query`, `shards_task_assignment`, `shards_task_append`, `shards_task_update`, and `shards_context`. `shards_context` carries the same guide topics. Require the matching family query get branch for every record template, including note and memory. Omit the memory template in agent even though recall exists. Expose guide resources only where context guide is available. Keep legacy sessions tools-only. The task detail fallback uses the ID lookup on `shards_task_query`. Keep matching lookup behavior, privacy, and missing-record semantics across both paths. The memory profile gets only its existing domain of access. Every lookup resolves through the active vault binding and profile, including after daemon reconnect.

### Protocol and model-facing contracts

- Keep newline-delimited stdio and protocol frames on stdout. Validate the JSON-RPC envelope and MCP ID type before dispatch. A missing ID marks a notification. Requests with malformed IDs get protocol errors, and an ID-less request-only method never dispatches. Respect initialization and negotiate the client's requested version when supported, otherwise return the supported fallback. Bound incoming frames and keep serving after invalid input. Keep the existing unknown-mutation outcome and reconciliation behavior. Advertise only working capabilities. Require rediscovery on reconnect after daemon changes, and use change notifications only if the implementation can emit them reliably.
- Give each compact tool a short description that says when to use it and what it returns. Name task intent explicitly, including the distinction between accountable assignment and execution claim. Each action documents required fields, valid values, defaults, and any preconditions or retry behavior. Mark mixed read/write tools conservatively at tool level. Validate representative arguments and rejections against the generated JSON Schemas and dispatcher. Cover nullable enum values, unknown properties and action-specific fields. Use schema features the supported clients can project and test valid calls that omit optional fields.
- Keep successful results in `structuredContent`, with compact text JSON for clients that consume text only. Keep list wrappers and canonical IDs stable. Define stable output shapes at the compact tool boundary, especially for query selection, assignment or claims, and writes. Publish targeted `outputSchema` entries once SDK and installed-client tests confirm that action variants and daemon skew work. Preserve actionable failure envelopes, including conflicts, validation and unknown outcomes. Document success and failure examples where the agent needs to decide whether to reply, retry after reconciliation, or ask the operator.

### Acceptance

- Run the shipped stdio binary with an MCP SDK client and a raw-frame fixture. Verify handshake, framing, declared capabilities, tool schemas, resource and template discovery, prompt retrieval, and valid and invalid URI reads. Prove malformed frames and notifications cannot produce a change. Verify resource and tool reads match on a disposable vault, including missing and inaccessible IDs, profile restrictions and daemon restart. Check that instructions, descriptions and schemas fit the repository's existing byte budgets.
- Replay the same workflow through tools alone and through resources and prompts. Include a task lookup, claim conflict, append or update, finish or release, and old-client text output. Verify the side effects through a fresh canonical read. Run installed Claude Code and Codex against the candidate package, recording client versions, transport, fixture and observed lifecycle. Run installed mixed-version daemon cases for common operations and discovery. Keep any host combination that was not exercised explicit in the acceptance record.

### Response budget and discovery

- Keep list defaults and hard transport ceilings. For compact sessions start with metadata, a positive body budget and short snippets. Show total or truncation when known and document the supported way to retrieve more. Do not invent a continuation cursor. Keep exact record reads available through authorized get operations. Never truncate a mutation confirmation or error into misleading success.
- For eligible hits, test an optional MCP resource link pointing to the same template. Keep the ID and readable text for clients that ignore links. No automatic document fetches. Check that URI metadata itself respects visibility. Disable links if they increase context without improving completion.
- Measure guide, prompt, hook and initialization duplication together. Avoid requiring a guide call when the installed host has supplied equivalent guidance. Never put vault body text in descriptions, prompt instructions or discovery metadata. Defer dynamic tool activation, server-initiated sampling, subscriptions and elicitation until a measured use case justifies additional client requirements.

## 6. Implementation sequence

Each unit starts with a failing contract test and ends with recorded evidence. Paths refer to the Shards checkout. Keep implementation changes in independently reversible patches.

| Unit | Depends on | Patch and proof |
|---|---|---|
| HUB/1 Memory replication | Extension approval | Freeze task-only fixtures, negotiate device support and implement backfill, merge, deletion, recovery and restore. Verify the first milestone before live routing. |
| HUB/2 Memory MCP | HUB/1 | Enable opt-in agent scopes. Pass shared/private isolation and offline read/write gates with existing verbs. |
| HUB/3 Linked operations | HUB/2 | Implement the outbound route, authority matrix, unavailable and partial responses, and reconciliation. Run fresh remote-only Codex acceptance. |
| MCP/1 Baseline | HUB/2 | Freeze configured and missing-config sessions for both entry points in `tests/mcp_cli.rs`. Capture legacy names, input shapes, annotations, instructions, representative results and byte counts. Record the original 19-tool projection separately. |
| MCP/2 Protocol | 1 | In `src/mcp/proto.rs`, `stdio.rs` and `errors.rs`, validate envelopes and request IDs before dispatch. Preserve valid request IDs, failure layers and text compatibility. Prove no side effects on malformed calls using a disposable vault. |
| MCP/3 Registry and profiles | 1, 2 | Extend `src/mcp/{mod,schema,session,tools}.rs`, `src/core_client.rs` and `crates/shards-host/src/bin/shards-host.rs`. Register branch permissions on both sides, discover before calls and intersect supported fields. Preserve old profile behavior. Block every excluded direct call. |
| MCP/4 Task pilot | 3 | Deliver seven task tools behind an internal test selection. Verify all branches and wire examples before generalizing. Replay concurrent claims and uncertain recurring finish through the existing dispatcher. |
| MCP/5 Complete catalog | 4 | Add remaining 18 tools. Generate all profile lists and sizes. Compare paired fixtures for each mapped operation. Gate public opt-in on passing profile and client tests. |
| MCP/6 Guidance and output | 5 | Update `src/mcp/{instructions,guide,schema,errors}.rs`, `plugins/shards/skills` and guard recognizers. Verify capability-dependent examples, compact output budgets and response parity. |
| MCP/7 Resources and prompts | 6, 5R | Add stdio, hub and linked-vault handlers, URI validation and prompt rendering behind the same registry. Test all advertised methods including `resources/read`, `prompts/list` and `prompts/get`. A malformed template or missing permission never dispatches a write. |
| MCP/5R Remote adapters | 3, 5, HUB/3 | Wire hub and linked daemon to the shared catalog. Implement key and grant profile selection, all four extra allowances and the six catalog fixtures. Verify every authorized canonical operation through the hub. |
| MCP/8 Packaging | 6, 7, 5R | Replay generated manifests, guard hooks, skill allowlists, upgrades and reconnects. Update `docs/private-remote-mcp.md`, `crates/shards-server/README.md`, `docs/mcp-reference.md`, `docs/agents.md` and `docs/agent-tasks.md` with capabilities, sample configuration, fallback and restart guidance. |
| MCP/9 Decision | 8 | Repeat fresh remote-only acceptance with compact profiles and run the comparison below. Deliver versioned traces on synthetic fixtures, a results table by host and scenario, and a release decision. Keep unsupported combinations on legacy. |

**Verification commands** from the repository root, followed by the installed-host matrix below. Check the pinned toolchain and native build prerequisites first. Record skipped checks separately.

```sh
cargo test -p shards --test mcp_cli
cargo test -p shards --lib mcp
cargo test -p shards-server --test mcp
cargo test -p shards-gateway --tests
pnpm --dir services/shards-remote test
cargo test --workspace
vibe-spec validate
```

## 7. Pilot and release decision

**Remote release blocker.** Account for all 43 canonical operations with a fully scoped key, including every supported asset target. A discoverable name with an unsupported authorized branch does not count as parity. Do not retire the gateway based on tool counts alone.

### Migration and rollback

- Ship `compact` (25 tools) and `agent` (13 tools) as explicit opt-ins through `shards mcp --tools` and `SHARDS_MCP_TOOLS` for `shards-mcp`. Keep `all` as the default and preserve the existing `all` and eight-tool `memory` contracts. Enable remote opt-ins through the operator settings in section 2. Preserve legacy contracts and leave desktop unchanged.
- Pilot with an explicit profile in the test host’s MCP configuration and reconnect. Verify the plain shim, CLI wrapper, newly installed Claude Code and Codex plugins, and the guarded native package. The public installer writes its own MCP manifests, and guarded packaging copies the source manifests’ environment. Check the generated manifests and their runtime behavior. Keep existing unpinned installations and guarded packages on `all` during the pilot. Verify the effective profile after an update or reinstall and document how to reapply a pilot override if the host configuration is regenerated.
- Admit new daemon profile names at both capability discovery and dispatch. An older daemon can reject a new name even with the same protocol and Shards major. Probe via discovery before any tool call. If its structured response identifies the unsupported operation, tell the operator how to reconnect using `all` or stop and restart the daemon with the matching installation. A busy daemon continues serving its existing work. Treat authentication and transport failures as their own errors. Preserve existing older-client/newer-daemon behavior for `all` and `memory`.
- Roll back new sessions by clearing the profile override or explicitly selecting `all`, then reconnecting. Vault records and task bindings persist across reconnect. If a mutation reply was lost, read the affected record and reconcile the earlier call before deciding whether to submit it again.

### Pilot and acceptance

- Verify exact profile membership and registration order over stdio, schema and call parity for every listed tool, and `unknown_tool` for direct calls outside the selection at both the adapter and daemon. Exercise disabled spaces, no-config bootstrap, old and new client/daemon pairings, restart and reconnect, and unchanged remote grants. Verify that `task_next` retains its mutating annotation because it can claim a task.
- Compare `all`, `compact`, and `agent` against the same seeded vault, prompts, host, model, and settings. Repeat with fresh sessions and record host version and tool-search or deferred-loading settings. Measure initialize and tool-list bytes, delivered model input tokens where available, calls to first useful action, schema errors, and task success. Count examples and results by scenario. Keep simulated decision checks separate from live tool traces, and tally any repair or profile-switch calls against the original profile.
- Exercise supplied-task resume, ambiguous and duplicate work, strict claim and verified start append, waiting and releasing, dependency work, recurring completion after an uncertain reply, memory recall and creation, and a request that needs an omitted tool. Include a routine question that needs no task. Check actual vault results and per-host workflow behavior, including the guarded lifecycle. A task outside a profile’s published scope passes if the agent identifies the unavailable operation and explains the appropriate profile change without silently substituting CLI or inventing a write.
- Keep both profiles opt-in until their in-scope scenarios match `all` on correctness and lifecycle compliance, excluded calls stay refused, and measured context savings remain after counting added guidance and retries. Record host-specific results and the cases that need `all`. A default change requires a separate decision and a release note with the override and rollback instructions.

### Remote parity gates

Run the following black-box checks through public entry points. Use two vaults with overlapping record IDs, two distinct agents and two trusted devices. Capture redacted wire results and independently read back each authority after every test.

| Fixture | Action | Pass condition |
|---|---|---|
| Every profile and grant | List on a fresh connection, enable each extra allowance individually, reconnect and revoke | Match the six reference rows and each narrower branch set. Existing clients retain previous behavior. Guide adds a context branch without adding a compact name. |
| Two vaults and agents | Reuse an ID across vaults. Exercise nested references, guide topics, resource URIs and linked search | No foreign record, count, suggestion, owner, path or write crosses a vault or agent boundary. |
| Two devices | Independently edit the same multi-line Markdown, race delete against edit, reconnect repeatedly and restart the hub | Cursors remain isolated by vault, device and space. Conflict copies survive restart, deleted records stay deleted, and task-only devices receive zero memory data. |
| Expired or revoked lease | Replace the daemon during a write, disconnect after commit and reconnect twice | Old lease cannot commit new work. Retrieve the original verdict or reconcile the record before retry. No duplicate record, embed or outcome. |


- Feed identical fixture inputs to the shared Rust projection, stdio binary, hub Streamable HTTP endpoint and linked daemon. For equivalent permissions compare ordered names, branch constraints, hints, descriptions, schemas, permitted outputs and resulting state. Require the six count rows in section 2 on fully configured fixtures. Compare the union of reachable canonical operations with each grant’s legacy set for compact. Document every intentional agent omission.
- Exercise `crates/shards-server/tests/mcp.rs`, gateway grant, RPC and core-hop tests and `services/shards-remote/test/mcp.test.ts`. Check two simultaneous principals, revoked or narrowed grants between list and call, unavailable resource reads and omitted prompt names. Read-only hub requests cannot select next, claim, write or retrieve unrelated data. Confirm failure before dispatch and unchanged vault contents. Repeat authorized claims, recurring completion and lost replies over HTTP.
- Record HTTP and stdio discovery bytes, added round trips, time to first useful action and model context separately per profile and grant. Use the private gateway suite as legacy regression evidence only. Require fewer tools for every projected row against its own legacy baseline. Compare against the same grant and authorized workflows. An untested remote deployment remains pending.
- Roll back a remote pilot by restoring the prior profile on the key or grant, leaving scopes unchanged, then reconnect and verify discovery. Never widen permissions to compensate for a missing tool.

### Proposed release gates

Run a minimum of five fresh trials per scenario, model, host and catalog. Include the 19-tool control as an evaluation fixture. Run compact and agent with auxiliary features enabled and with tools alone. Report the numerator and denominator for every percentage. Expand the sample for close results. Record separate counts of unsupported workflows and successful handoffs so narrower scope cannot inflate success.

| Decision | Required evidence |
|---|---|
| Ship opt-in | All deterministic parity cases pass. Zero unauthorized changes, silent duplicate finishes, missing destructive hints or regressions on legacy clients. Exact tool counts on the full fixture. |
| Recommend agent | Match or exceed baseline in-scope completion per host. Target ≥95% acceptable first decisions including deliberate no-call cases, and <2% schema-invalid calls. Human review of ambiguous cases uses a predefined set of acceptable actions. |
| Confirm savings | Target ≤22,000 definition bytes for agent. Keep repository frame limits. Compare median and p95 end-to-end context, latency and round trips. Require measured context savings for the intended host before a default change. If tokens are unavailable, record bytes as a proxy and leave token savings unverified. |
| Hold or roll back | If a merge worsens correctness, split that family, repeat the comparison and publish the revised count. For a privacy, profile or mutation failure, stop the pilot and return to the legacy profile. |

**Deliverable at review.** One results row per transport, grant, host, model, catalog, scenario and feature mode. Include tool count, discovery bytes, tool-result bytes, token and cache evidence, valid first decisions, repairs, latency, final vault state and any unexplained failures. Keep traces local and synthetic. No production telemetry is required.
