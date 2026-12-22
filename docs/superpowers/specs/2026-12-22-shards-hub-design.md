# Shards hub: always-on MCP, task sync and one-command setup

**Date:** 2026-12-22
**Status:** direction approved by the owner on 2026-12-22 (always-on hub, ahead of the dogfood
gate, `shards sync` and `shards setup`, Todoist on the hub, a TypeScript service on Cloudflare
Workers). The owner also confirmed the setup default and no automatic claim expiry that day.
**Plan:** [implementation plan](../plans/2026-12-22-shards-hub.md)
**Decision:** [hosted hub](../../spec/decisions/hosted-hub.md)
**Evidence:** [spike receipt](../../research/shards-hub-spike.md)

## Goal

Cloud coding agents use Shards while the laptop is closed. The laptop uses Shards while it is
offline. Both see the same tasks after the next sync. One command installs all of it.

This replaces the designs that forward remote calls to the vault machine, because they stop
when that machine sleeps.

## Shape

```
cloud agents --HTTPS /mcp, token--> Worker --> Durable Object "vault" <--HTTPS /sync-- shards-daemon
                                    (TypeScript)  Rust core as WASM      (laptop, outbound only)
                                                  Markdown in SQLite     full local vault
                                                  Todoist sync
```

- **Worker (TypeScript):** HTTP, MCP framing, token check, routing. It holds no task rules.
- **Durable Object:** one per vault. It stores Markdown documents in SQLite, loads them into
  an in-memory filesystem and runs one core call at a time.
- **Rust core (WASM):** the existing dispatcher, `Server::call_in` with a `Principal`. Every
  verb, validation rule and scope check is the code the laptop runs.
- **Laptop daemon:** keeps the complete local vault and syncs in the background.

### Why not write the hub in TypeScript alone

Recurrence, readiness, claims, frontmatter and authorization would exist twice and drift. A
throwaway spike showed that the core compiles to WASM and passes its calls in the Workers runtime.

### Why not a VPS

It also works, and needs a server, TLS, updates and backups. The hub core does not depend on
Cloudflare, so a VPS remains the fallback if a Workers limit blocks delivery.

## Behaviour

### Remote MCP

- `POST /mcp`, stateless Streamable HTTP with JSON responses.
- One token per agent. The token fixes the actor, spaces, read or write access, and expiry. The
  hub stores only its hash. A revoked token fails on the next call.
- Tools come from `Principal::tools`, so listing and dispatch use the same scopes.
- Identity arguments that differ from the token's actor are refused.
- A lost claim returns `claim_conflict` and the holder's name. Today `safe_error` hides both.
  The hub shows the holder only if the token can read the task.
- `host_*` tools are never present.

### Sync

Tasks only in the first release. Records are keyed by frontmatter id, never by path.

- `POST /sync` carries the device id, last cursor and changed documents with the revision each
  was based on. It returns one result per change and all later revisions.
- The hub orders revisions and performs every merge. The laptop never merges two remote states.
- The laptop keeps one base per task in `.shards/sync/`, following `src/todoist/base.rs`.
  Local changes are the difference between files and bases, so there is no queue to lose.
- Retrying a request with the same request id returns the stored result.

| Case | Result |
|---|---|
| Different fields changed | Both changes are kept |
| Tags and dependency lists | Additions and removals from both sides are kept |
| Same field changed | The later edit wins and the other version is kept |
| Different body sections changed | Three-way line merge |
| Same body lines changed | The later edit wins and the other version is kept |
| Edit against delete | The edit wins |
| Same id, different task | The hub assigns the incoming task a new id |

Edit time is the later of `updated` and the file's modification time, limited to hub time. The
losing version is listed by `shards sync conflicts` and restored by `shards sync resolve`.
`line_digest` is recomputed after a merge and is never merged itself.

New ids in a synced vault have at least 8 characters and include the device id in the hash.
Existing ids do not change.

### Claims

- **Online:** a laptop claim goes to the hub first, with a 3 second limit. The hub's answer is final.
- **Offline:** the claim is written locally and marked tentative. If another agent claimed the
  task first, the next sync replaces the claim and reports who holds it.
- **Abandoned:** the existing two-day `takeover` rule applies. There is no automatic
  expiry in this release, because an agent can work for an hour without writing to its task.

### Todoist

- Only the hub syncs with Todoist once a vault is linked. The laptop's Todoist tick refuses to run.
- Linking moves the existing Todoist bases to the hub before its first run. Without them, the
  hub could duplicate or overwrite linked tasks.
- A Durable Object alarm starts each run. The engine makes blocking HTTP calls, which WASM
  cannot do. The hub therefore records and replays: the core runs until it needs a response,
  the Worker fetches it, and the core runs again with the recorded responses. Vault changes are
  committed only by the run that needs nothing more.
- The Todoist token is a Worker secret.

### Setup

`shards setup` configures every agent it finds, prints each change, and supports `--dry-run`
and `--undo`.

1. Create the config and vault if they are missing.
2. Install the daemon as a login service (launchd or systemd user unit).
3. Install the Shards plugin in every agent found. The plugin carries the MCP connection and the
   skills that explain when and how to use the tools.
4. With `--hub URL`, link the vault, upload tasks and move the Todoist bases.
5. Create one token per chosen cloud agent and print its cloud configuration. The cloud plugin has
   the same skills and points at the hub instead of the local binary.
6. Read and write one test task through every configured path, then delete it.

It edits only entries it owns, keeps a backup of each changed file, and can run again safely.
Claimed-task enforcement hooks stay off unless `--enforce` is given for a project.

## Cloud clients

| Client | Connection | State |
|---|---|---|
| Claude Code cloud | Repository `.mcp.json`, token as an environment network secret | First target. Token injection for MCP requests is unproven |
| Claude Code cloud, project threads and multi-repository sessions | claude.ai connector, because these can skip `.mcp.json` | Needs OAuth or the request-header beta |
| Claude.ai | Custom connector | Needs OAuth or the request-header beta |
| Codex cloud | Not confirmed | Check before promising support |

OAuth uses Cloudflare's `workers-oauth-provider`. It follows static tokens.

## Failure handling

| Failure | Result |
|---|---|
| Laptop offline or asleep | Cloud agents continue. The laptop syncs when it returns |
| Hub unreachable | Local work continues. Status shows the number of unsynced tasks |
| Core call traps, or its commit fails | Nothing is stored. The object discards memory and reloads from SQLite |
| Reply lost after a remote write | The outcome is unknown. The caller reads the task before retrying |
| Laptop file cannot be parsed | It is skipped and reported, never treated as a delete |
| More than 20% of tasks missing in one pass | Sync stops and asks. An unmounted vault must not delete everything |
| Hub data lost | The laptop vault is complete, and linking again uploads it |

## Security

- The hub runs in the owner's Cloudflare account and every call needs a token. Cloudflare
  encrypts the data at rest and in transit, but as the host it can technically read it.
- Agent tokens cannot call `/sync`, and the device token cannot call `/mcp`.
- Tokens never appear in logs, repository files or command arguments.
- Request bodies are limited to 4 MiB. Each token has a rate limit.
- Task text is data. The hub never executes it.

## Limits

- A Worker isolate has 128 MB of memory.
- The free plan allows 10 ms of CPU per request. The spike needed more, so the hub needs the
  paid plan.
- Every call scans all tasks. At 5,000 tasks, the slowest measured tool took about 0.7 seconds.
- Search on the hub uses the built-in engine, not `indexed`.
- WASM has no local time zone. The hub needs `[core].timezone` before "today" and recurring
  tasks are correct.

## Out of scope

Notes, memories, scratch and assets sync, accounts, billing, teams, encryption and a web UI.
Memories and notes come next, using the same records.

## What this retires

After hub acceptance: `services/shards-remote`, `crates/shards-gateway`, the 6 December
daemon design and the Tailscale route in #112 and PR #234. Nothing is removed before then.

## Open for review

Hub location: an EU-restricted Durable Object is assumed until the first deployment.
