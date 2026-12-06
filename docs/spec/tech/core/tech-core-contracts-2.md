---
type: tech
applies: "**"
updated: 2026-11-29
---

# tech-core: Contracts (2/2)

### Entity fields

`id`, `type` (any string on read; `note|log|decision|reference|project` on Shards writes),
`title`, `tags`, `owner`, `claimed_by` (absent when never claimed, `null` after release),
`created`, `updated`, `related` — the shared base block, in declaration order. Shards-native is
the frontmatter id, never the stem: an adopted file keeps its foreign filename.

| Space | Adds (delivered) |
|---|---|
| tasks | `status` (open\|claimed\|done\|cancelled), `priority` (v1 writes `high\|normal\|low`, v2 adds `urgent` → [tech.md](../architecture/README.md) § Data Contracts; reads free-form, unknown sorts last), `claimed_by`, `project`, `blocks`, `blocked_by` — readiness derived from both directions |
| memories | `kind` (default `fact`), `scope` (default `shared`; `private` is a courtesy filter, not authorisation), `project` (optional raw string; workstream-envelope membership), `importance` (1–5, default 3), `source`, `expires`, `superseded_by` |
| scratch | `type`, `name`, `agent`, `tags`, `created`, `updated` — name-addressed, no id |
| assets | `filename`, `media_type`, `bytes`, `sha256`, `blob` on the sidecar; the blob is written first |

### Session-aware claims

A claim may carry optional `claim_harness` (slug: `claude-code|claude-desktop|cowork|codex|opencode|other:<slug>`),
`claim_session`, `claim_label` (role/name, ≤60 chars, plain text) and `claim_link` (reserved, no tool writes it).
They are written in the same locked write as `claimed_by` and cleared wherever `claimed_by` is cleared.
`claimed_by` stays the actor; the keys are display and coordination data, never authorization.

- Same actor, same session, or a caller without a session: write-less no-op. Same actor with a session on a
  holder with no session: adopt (the keys are written once). Same actor, different session: `claim_conflict`.
- `takeover` past the 2-day stale window replaces the session (claim) or clears it (release), recording the
  previous holder under `## Claim history`, for the same actor too. `finish` and `cancel` are not session-checked.
- `harness` requires `session`. The Claude Code and Codex guard denies a claim whose `harness`/`session`
  differ from the hook-observed values; other hosts self-report. Remote callers may not pass them.
- `shards_guide {topic?}` (read-only, no vault access, not remote, not in the memory profile) serves the
  playbook, the claim template and both skills from the embedded plugin sources.

**Appends:** finish → `## Outcome` + timestamp; cancel → `## Cancelled` + timestamp.
**Payloads:** `render::entry` emits owned keys in declaration order, then unknown keys in file
order, then `body` (when asked), then an **absolute** `path`.

Parent: [Section index](README.md).
