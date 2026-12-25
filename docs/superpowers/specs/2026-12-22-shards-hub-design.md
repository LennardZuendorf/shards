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
- A lost claim returns `claim_conflict` and the holder's name. The
  hub shows the holder only if the token can read the task.
- `host_*` tools are never present.

### Sync

Tasks only in the first release. Records travel as whole Markdown documents, keyed by
frontmatter id, never by path. The types are in `src/sync/mod.rs`, the keys in
`src/sync/record.rs`.

| Key | Record | Direction |
|---|---|---|
| `t-XXXX` | A task | Both |
| `conflict/<name>.md` | A kept version in `<tasks>/.conflicts/` | Hub to laptop; laptops send only deletes |
| `todoist/<stem>` | A file in `.shards/todoist/`. `<stem>` may start with `deleted/`, the marks of linked tasks that were deleted on either side, so that no import brings one back | Hub to laptop |

**Hub state.** Every commit that changes one of these files gives its record the next revision
number. Writes by agents, by sync and by Todoist all pass that one place. A deleted record keeps its
last text for 30 days so it can be restored. The hub does not keep `.shards/trash/`.

**Laptop state.** `.shards/sync/` holds one base per record: the text and revision both sides last
agreed on. Local changes are the difference between files and bases, so there is no queue to lose.

**One pass.** The laptop sends each changed record with its base text. The hub merges it into the
current text, then returns one verdict per change and every record newer than the laptop's cursor.
The laptop writes a record only if its file still holds what this pass read. Otherwise it leaves
the file, keeps its cursor before that record, and the next pass sends the newer edit.

**Lost replies.** A reply can be lost after the hub stored the change. Before the laptop sends
changes, it saves the exact request with a random `request` id. If it finds such a saved request at
the start of a pass, it sends that one again first, unchanged, and records its verdicts. Only then
does it look for local changes. The hub stores the request id and verdicts in the same
transaction as the changes, for 30 days and by device name, and answers a repeated id with the
stored verdicts without applying anything. Kept copies are still named by their content, and the new id of a colliding task
is derived from its old id and `created`.

**The answer always settles the record.** When the hub keeps a text that differs from the one sent,
it gives that record a new revision, even if its own file did not change. Otherwise the laptop would
keep a different text and believe that it is synced.

**Refused requests.** When the hub stored nothing, it says so with `kind: "nothing_stored"` (500) or
507 for full storage, and the laptop drops the saved request. It then sends that batch's changes one
by one, deletes first, so that one bad change or a full hub never holds up the rest. A change that
is refused alone is reported by id, stays local and is tried again on the next pass. Receiving
records never depends on sending.

**Another hub.** Each hub has a random `epoch`, made with its storage. The laptop stores it beside
the cursor and sends it with every request. If it does not match, or the cursor is ahead of the hub,
the hub answers 409 and applies nothing. The laptop then forgets its bases, cursor and saved request
and uploads everything again. So a hub that lost its data is refilled from every laptop.

| Case | Result |
|---|---|
| Different fields changed | Both changes are kept |
| Tags and dependency lists | Additions and removals from both sides are kept |
| Same field changed | The later edit wins and the other version is kept |
| Both sides only added text at the end | Both additions are kept, the hub's first |
| Different body lines changed | Three-way line merge |
| Same body lines changed | The later edit wins and the other version is kept |
| Edit against delete | The edit wins, unless it is the text that was deleted. A task sent without a base is new or brought back, and always wins |
| Same id, different `created` | The incoming task gets a new id |
| The merge is not a valid task | The hub's version stays and the incoming one is kept |

Edit time is the later of `updated` and the file's modification time, limited to hub time.
`updated` becomes the later of the two. `line_digest` is recomputed, never merged.
`status`, `claimed_by`, `completed` and the claim session fields change together as one unit.

A laptop counts a task as deleted only if its file is gone from the path the base remembers and no
unreadable file could be it. It never overwrites or removes a file that is not the record's own, and
what it removes goes to the Trash. When a task gets a new id, tasks here that were never synced
before are changed to refer to the new id.

A kept version is a file in `.conflicts/`, the folder the app already shows. `shards sync resolve`
puts it back or drops it.

New ids in a synced vault have at least 8 characters and include the device id in the hash.
Existing ids do not change.

### Streaming

The daemon holds one WebSocket to `GET /sync/stream`. After each commit the hub sends
`{"rev": N}`, and the daemon runs a pass at once. The app already follows the vault folder, so
results of cloud agents and Todoist appear there without a second path. Without a connection the
daemon runs a pass every 60 seconds and reconnects with backoff. The Durable Object can sleep
while the socket stays open. A linked daemon does not stop when idle.

### Sync API

All routes take a device token. Agent tokens and the admin secret are refused.

| Route | Body and reply |
|---|---|
| `POST /sync` | `{since, epoch, request, changes: [Change]}` gives `{rev, epoch, results: [Outcome], records: [Record], more}`. `epoch` is null on the first request, `request` is null without changes. At most 200 changes and 2 MiB. Records are in revision order |
| `GET /sync/stream` | WebSocket. Text `ping` gets `pong` |
| `POST /sync/restore` | `{key}` stores a deleted record's last text again. 404 when there is none |
| `PUT /sync/todoist/files` | `{files: {stem: text}}` stores bases from the laptop. Refused while Todoist is enabled |
| `PUT /sync/todoist` | `{enabled, projects, interval_secs}`. Never accepts a URL. 409 when another device turned it on and still has a working token; after `shards sync token revoke`, setup on another laptop takes it over |
| `POST /sync/todoist/run` | Starts a run now, 202. 409 while Todoist is off |

`POST /admin/tokens` with `{"device": "laptop"}` creates a device token. Setup asks for one without
an expiry, and stops when another live token has that device name, because the name is the laptop's
identity on the hub. When the hub refuses the token, the laptop says to run setup again.
`shards sync unlink --force` removes the link without the hub; it says what is left behind there. `PUT /admin/vault` also
takes `members`, the identities the laptop's tasks already use.

### Claims

- **Online:** a laptop claim is written and synced at once, with a 3 second limit. If another agent
  holds the task on the hub, the hub's holder replaces the claim and the command fails with
  `claim_conflict`.
- **Offline:** the claim stays and the reply says `claim: tentative`. If another agent claimed the
  task first, the next sync replaces the claim and reports who holds it.
- **Closed meanwhile:** when the pass shows that the task is finished, cancelled or deleted, the
  claim fails and names that state.
- **Merge:** when both sides changed the claim, the hub's holder wins. A finished or cancelled task
  beats a claim. A takeover from the laptop loses if the holder itself wrote since the laptop's base.
- **Abandoned:** the existing two-day `takeover` rule applies. There is no automatic
  expiry in this release, because an agent can work for an hour without writing to its task.

### Todoist

- Only the hub syncs with Todoist once a vault is linked. The laptop refuses to run it, and "sync
  now" on the laptop asks the hub.
- Linking first stops the laptop's sync, then uploads the existing Todoist bases, then enables the
  hub. A crash between the steps leaves neither side running. Without the bases the hub could
  duplicate or overwrite linked tasks. Without a linked task it would take the task for deleted and
  close its item, so setup stops before the bases while the hub lacks a task, and names it.
- One device turns Todoist on. Linking a second laptop leaves the settings as they are, and
  unlinking it leaves Todoist running. A laptop that imported the same Todoist items under other ids
  cannot be linked: setup stops before it uploads anything and names the tasks.
- A linked task that was deleted on one side and edited on the other comes back, by the merge rules or
  by `shards sync restore`. It comes back without its Todoist link, as a normal task, and the mark
  keeps its item from being imported again. The item is closed or deleted, or left open in a pull-only
  project.
- A Durable Object alarm starts each run. The engine is the laptop's, unchanged. Its blocking HTTP
  call reads a special file, and the WASM instance pauses there while the Worker fetches
  (JavaScript Promise Integration). Other calls run during the pause, as other processes do
  on a laptop.
- Vault changes are committed at every pause. A crash therefore loses no more than it does on a
  laptop, and the next run recovers from the stored bases.
- If memory is reloaded during a pause, that run stops.
- The Todoist token is a Worker secret. The core never sees it, and the Worker sends it only to the
  configured Todoist address.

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
| Laptop file cannot be parsed, or two files share an id | It is skipped and reported, never treated as a delete |
| More than 20% of tasks (and more than 5) missing in one pass, or the folder is gone | No delete is sent until `shards sync --once --allow-deletes`. An unmounted vault must not delete everything |
| Hub data lost | The laptop vault is complete, and linking again uploads it |

## Security

- The hub runs in the owner's Cloudflare account and every call needs a token. Cloudflare
  encrypts the data at rest and in transit, but as the host it can technically read it.
- Agent tokens cannot call `/sync`, and the device token cannot call `/mcp`.
- Setup uses the admin secret once and does not store it. Token commands ask for it again.
- Tokens never appear in logs, repository files or command arguments.
- Request bodies are limited to 4 MiB. Each token has a rate limit.
- Task text is data. The hub never executes it.

## Limits

- A Worker isolate has 128 MB of memory, and the hub holds the whole vault in it. It refuses changes
  that grow the vault past 40 MiB. Deletes and the admin routes still work then.
- One vault runs one call at a time. So a search query has at most 1,000 characters on every
  surface, and a remote call names at most 1,000 dependencies.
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
