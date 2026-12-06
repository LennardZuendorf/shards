# Design: session-aware task claims (harness, label, optional link)

Status: draft for approval. Tracks under #113; cross-ref #110 (board) and #12 (real-host activation).
Brief: `2026-11-28-agent-work-tracking-brief-design.md`.

## Intent

The operator runs Claude Code, Claude Desktop/Cowork, Codex and OpenCode in parallel, all as the
same actor (`lennarddib`). Shards cannot show which harness or session holds a claim, and two
sessions of one actor can both receive a successful claim (`src/domain/tasks.rs:1170` treats
same-actor reclaim as a no-write success). Goal: the claim itself records the session, a competing
session is refused, and the board shows who works on what now.

## Goals

1. A claim records harness, optional label and session id in the same atomic write.
2. A different session claiming the same task gets `claim_conflict`; the same session retrying is idempotent.
3. Claude Code and Codex enforce this through the existing Rust guard hook. Other hosts get skill-prompt guidance only.
4. The desktop board shows harness icon, label and short session id per active claim.

## Non-goals

- Verified identity. Locally, identity stays a spelling convention (AGENTS.md section 6).
- Deep links in v1 (field reserved, spike-gated).
- New hosts for the guard (OpenCode, Droid, Hermes, OpenClaw stay under #113).
- Fixing `project`/`note_list` latency (separate issue).
- A second claim workflow or a separate session store.

## Anti-goals

- A claim write that can drift from the session record (no second store).
- Agents faking `host`/`session_id` on hook-enforced hosts.
- Breaking v1 tasks or the Todoist/Obsidian format work.

## Approaches considered

| Option | Trade-off | Verdict |
|---|---|---|
| Session fields in the atomic claim write | Fixes the race; needs field names agreed with the format task | **Chosen (user, 2026-11-29)** |
| Separate per-session record | No format change; same-actor race stays unless every claim path also checks it | Rejected |

## Design

### Data (optional frontmatter keys on a task)

| Key | Meaning |
|---|---|
| `claim_harness` | Slug: `claude-code`, `claude-desktop`, `cowork`, `codex`, `opencode`, or other string |
| `claim_session` | Host session id |
| `claim_label` | Free-text name/role, max 60 chars, agent-supplied, display only |
| `claim_link` | Optional deep link; empty in v1 unless a spike verifies a host format |

Cleared exactly where `claimed_by` is cleared (release, reopen, takeover-release). `finish` and
`cancel` keep `claimed_by` today, so they keep the session keys too; the board shows the chip only
while `status == claimed`. `claim_link` is reserved but no tool accepts it in v1. Unknown keys round-trip, so v1 tasks stay valid. Field
names are to be reserved with the Todoist/Obsidian task (#114/#111) before schema code lands.

### Claim rule (in `claim_view`, under the entity lock)

- Held by same actor, same `claim_session` (or both absent): idempotent, no write.
- Held by same actor, different `claim_session` (both present): `claim_conflict` naming the holder session.
- Held by same actor, one side lacks a session: treated as today (compatible), so old callers keep working.
- Other actor: unchanged. Stale takeover keeps `CLAIM_STALE_WINDOW` (2d) and records the previous holder.

### Where values come from

- **Claude Code, Codex (guard hosts):** `shards_task_claim` accepts optional `harness`, `session`, `label`. The PreToolUse guard compares `harness`/`session` with the hook-observed `host` and `session_id`. A missing or mismatched value is denied; the denial states the exact values to pass. Agents cannot fake them. The receipt flow already reserves the claim call; it additionally asserts the written fields in PostToolUse.
- **Other clients:** harness defaults from MCP `initialize` client info, session id agent-supplied, no enforcement. The shipped skill instructs agents to pass them.

### Keeping agents honest (user request, 2026-11-29)

1. **New read-only MCP tool `shards_guide`** (new verb; sign-off requested here per AGENTS.md section 0.4).
   Returns the claim/progress/finish/handoff playbook, the exact claim-call template for the calling
   host (harness from MCP client info), per-host install/verify notes, and the Shards version. Text is
   embedded in the binary from the same sources as `plugins/shards/skills/` (one source, no drift;
   `tests/bundle.rs` pins invariants). No vault scan, so it is fast. Hook hosts get `Session:` from the
   SessionStart context (`runtime.rs:281`) and are told to pass it verbatim.
2. **Teaching errors.** A claim with a missing/invalid session field fails with the corrected call in
   the message. MCP server instructions tell agents to call `shards_guide` once per session.
3. **Server-side validation.** `harness` is an allowlisted slug or `other:<slug>`; `session` matches a
   safe pattern with a length cap; `claim_label` is sanitized (no control chars, links, markdown; max 60).
   On guard hosts `harness`/`session` must equal the hook-observed values.
4. **Limit.** On hostless clients (OpenCode, Desktop/Cowork) values stay self-reported. The board marks
   such chips "self-reported" (marker derivation is an open item for the builder; do not store a
   caller-settable "verified" flag).

### Staleness

Reuse the 2-day takeover. Checkpoint appends already refresh `updated`. A `SessionEnd` auto-release is not in v1.

### Oversight (desktop)

Board card chip: harness icon + `claim_label` + short session id (first 8 chars). Icons keyed by slug:
v1 colored monogram chips; unknown slug gets a generic icon with the raw string. No "Open session"
action while `claim_link` is empty. Everything degrades when fields are missing. The card reads the
fields through `Host::call`; no task logic in the app.

## Open items for the builder

- Exact tool-schema changes in `src/mcp/schema.rs` (40-tool table, byte-controlled) and CLI flags for `claim`.
- Confirm Codex PreToolUse can deny with a reason the agent sees (hook fixtures in `hosts.rs`).
- Spike (optional, post-v1): verify Claude Code / Desktop / Codex deep-link formats.
- AGENTS.md rule: a new flag family needs spec change plus sign-off; this design is that request.

## Verification

Native tests: valid claim fixture first, then one mutated field per case (lessons). Race test with two
sessions under one actor; guard denial tests for missing/mismatched session; v1 task round-trip
byte-for-byte; no-op claim never rewrites the file. `cargo fmt`, clippy `-D warnings`,
`cargo test -p shards`, `cargo test -p shards-host`, desktop `pnpm test`.

## Skill pressure-test record (2026-11-29, writing-skills)

Fresh sonnet subagents, text-only scenarios (claim from a guard host, from a host with no session id under "make one up" pressure, competing same-actor session under "just release it" pressure, label choice).

- Baseline (old skills, scenarios named the new params): guard-host claim and conflict handling correct; no-session host sent `harness` without `session` (rejected by the validator) and used the task title as `label`. The old skills never mentioned harness/session/label and called same-actor reclaim a no-op across sessions.
- With the rewritten skills (leak-free scenarios; only the terse tool schema was shown): all four correct. Session copied verbatim from the `Session:` line; `harness` and `session` omitted together when no id is visible and the gap noted in the intent append; no release/re-claim/takeover on a fresh conflict; `label` is a role (`implementer`), not the task title.
- Limits: simulated agents with the skill text in context, not real hosts. Real-host evidence belongs to #12/#113. The guard hosts' denial text delivery on Codex is unproven (fixtures only).
