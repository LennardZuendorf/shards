---
updated: 2026-12-28
---

# Container hub: the Shards hub as one Rust server in a Docker image

## Context

- **Serves:** [the hosted hub decision](../../spec/decisions/hosted-hub.md), roadmap arc 16h. Cloud
  agents and laptops share tasks through a server that the owner can run on any Docker host.
- **Constrained by:**
  - The decision: `crates/shards-server`, `rmcp` on `axum`, one API key per agent, one instance per
    vault, Markdown on a volume, SQLite for keys and sync bookkeeping only, tasks-only sync.
  - `AGENTS.md` §3: no async runtime and no MCP SDK in the core. §5: one implementation per rule.
    §6: atomic writes, validated identity, record sync and never git sync.
  - [CI](../../spec/tech/ci.md): one pull request workflow and a fixed set of job names.
- **Replaces** the Shape, Workers and limits parts of the
  [2026-12-22 hub design](2026-12-22-shards-hub-design.md). Its merge table, lost-reply, epoch, claim,
  Todoist and streaming rules stay in force. This document does not repeat them.

## Goals and non-goals

- The laptop client works with the hub with no protocol change. It changes only to lower hub egress: it
  accepts gzip and runs its fallback pass less often. `docker run` with a volume and a secret gives a
  working hub.
- A crash at any moment loses no acknowledged write and applies no `/sync` request twice.
- Not included: OAuth, accounts, several vaults, several instances, notes or memories sync,
  `shards setup`, and the removal of `services/shards-remote` and `crates/shards-gateway`.
  No data moves from the Worker: it was never deployed.

## Approaches considered

| Approach | Verdict |
|---|---|
| The core writes to the volume, then SQLite records what changed | Rejected. After a crash between the two, a repeated `/sync` request merges again and can duplicate appended text |
| SQLite holds the tasks and exports Markdown | Rejected. It contradicts the decision |
| **The core writes to a working copy; one SQLite transaction commits a redo journal; the volume follows** | Chosen. One commit point, and recovery is a replay |

## Crate layout

`crates/shards-server` builds one binary, `shards-server`. It uses the product version,
`#![forbid(unsafe_code)]` and the workspace clippy denies.

| Module | Owns |
|---|---|
| `main`, `env` | Commands `serve` (default), `health` and `new-epoch`; environment parsing |
| `http` | Router, authentication, body limits, rate limit |
| `hub` | The `Hub` type, the only door into the server for the three layers below |
| `mcp/` | `rmcp` handler over the existing tool table |
| `sync/` | `/sync` protocol checks and pages; `stream`, the WebSocket |
| `admin`, `keys` | Admin routes; key creation, hashing, lookup, revocation |
| `vault` | Working copy, diff, commit, replay, startup check |
| `db` | SQLite schema and queries |
| `todoist/` | HTTP exchange, schedule, status, its two `/sync/todoist` routes |

`mcp/`, `sync/` and `todoist/` use only the `Hub` type (with what `hub` re-exports) and the core. They
never import each other or `db`. `scripts/check.ts` fails when they do.

The operations in `crates/shards-hub/src/main.rs` become plain function calls. `Config` comes from
`config::from_table`. New dependencies are `rmcp` 3.17, `rusqlite` (`bundled`) and `tower-http`
(`compression-gzip`, which brings `async-compression`), only in this crate. `coreDependencyGuard` in
`scripts/check.ts` also bans `rmcp` and `rusqlite` in the core. The core changes twice for the hub's writes and
egress. `sync::hub::apply` returns an error for an I/O or lock failure instead of marking the change
invalid, except when the fault is in that one file (bad text or name). The Worker shares this code and
then stores nothing. `ureq` gets the `gzip` feature, which adds `flate2`: no async runtime, nothing run at
startup, and not in the WASM build. It also applies to the laptop's Todoist requests.

## HTTP

One outer layer runs before every handler, in the Worker's order: declared size, key, route, admin
secret, then key lookup and rate limit, then the bounded body read (chunked bodies too) and a queue place.
The key is looked up before the body is read, unlike the Worker. Status codes and bodies stay the same.
Headers have 10 s and a body 30 s; at most 256 connections are open.

| Credential | Routes |
|---|---|
| Agent key | `POST /mcp` |
| Device key | `POST /sync`, `GET /sync/stream`, `POST /sync/restore`, `PUT /sync/todoist`, `PUT /sync/todoist/files`, `POST /sync/todoist/run` |
| Admin secret | `GET` and `PUT /admin/vault`, `GET` and `POST /admin/tokens`, `DELETE /admin/tokens/{id}` |
| None | `GET /health` (new); returns only `ok` or `unavailable` |

The admin paths and the `shards_` key format stay, because the CLI uses them.

`/sync` and `/mcp` replies are gzipped with `tower-http`'s `CompressionLayer` when the request accepts it.
Its default predicate leaves out bodies under 32 bytes and `text/event-stream`, so an SSE stream is never
held back. Request bodies are not compressed (ingress), nor are WebSocket messages (tiny). `/admin/*` is
never compressed: `POST /admin/tokens` returns a new key, and compressed secrets invite BREACH-style
length attacks. `/sync` and `/mcp` replies carry task text but no key. The laptop's `ureq` 3 `gzip` feature
sends `accept-encoding` and decodes; its 64 MiB reply limit counts decoded bytes.

### MCP with rmcp 3.17

Checked in the crate source:

- `StreamableHttpService::new(factory, Arc<NeverSessionManager>, config)` is a tower service. Mount it
  with `route_service("/mcp", …)`. Features: `server` and `transport-streamable-http-server`, no macros.
- Config: `with_legacy_session_mode(false)` and `with_json_response(true)`. Every request stands
  alone, and `GET` and `DELETE` return 405.
- The default host list accepts loopback only and would refuse a public name with 403. Call
  `disable_allowed_hosts()`. Every MCP request needs a bearer key and the hub uses no cookies, so DNS
  rebinding gains nothing.
- The outer layer puts the grant in the request extensions. The handler reads it from
  `ctx.extensions.get::<http::request::Parts>()`. A missing grant is an error, never a default.
- `list_tools` and `call_tool` convert the existing JSON with `serde_json::from_value`; the tool table
  stays the only schema source. `CallToolResult` converts into `CallToolResponse`.
- `get_info` has no request context. Override `initialize` and `discover` to return the instructions
  of the caller's `Principal`.
- Reject JSON-RPC batches with 400 before `rmcp` sees them, as today.

Tool calls use `Server::call_in` with the caller's `Principal`. The core keeps every authorization rule.

## Keys

The rules of `services/shards-hub/src/tokens.ts` move, with one change: agent keys reach tasks only.

- 32 random bytes; only the SHA-256 is stored; the key is shown once.
- Kinds `agent` and `device` never pass for each other. An agent key's scope is `tasks:read` or
  `tasks:write`; key creation refuses any other space. The core's `Principal` enforces it on every
  call: no note, memory, scratch or asset tool, and cross-space tools such as search return tasks only.
- Expiry is 90 days by default. Revocation takes effect on the next request and closes open streams.
- Each key may send 300 requests per minute. The counter lives in memory.
- The admin secret has 32 to 512 printable characters and is compared in constant time. Without a
  valid one, `/admin/*` returns 503 and the other routes work.

- The hub never logs keys, secrets, request bodies or task text.

## Storage and crash consistency

```
/data/vault/        tasks/…  .shards/todoist/…     the Markdown truth
/data/hub.sqlite                                   keys, settings, revisions, journal
/data/hub.lock                                     flock: a second instance refuses to start
<temp dir>/vault/                                  disposable working copy
```

SQLite tables: `settings`, `tokens`, `requests`, `records` as in the Worker, plus `journal`. The
`files` table goes away; `records` gains a content hash. SQLite uses a rollback journal and
`synchronous=EXTRA`, so it is one file on disk between transactions. `FULL` does not sync the folder
after the rollback journal is removed, so a power loss could undo an acknowledged commit. `PRAGMA user_version` holds the
schema version. A server that finds a newer schema refuses to start.

**One write:**

1. Take the vault mutex. Run the core call on the working copy.
2. Find changed files by inode, size and ctime, then by bytes. A call with no file change
   commits nothing, except a `/sync` request with an ID: its verdicts and restated revisions always commit.
3. In one SQLite transaction, store the journal (path and new bytes, or a delete), the new revisions,
   and the verdicts of the request ID. **This transaction is the commit point.**
4. Apply the journal to `/data/vault` with the core's atomic write and sync the parent folders. Clear
   the journal.
5. Release the mutex, reply, and wake the streams.

| Failure | Result |
|---|---|
| Core error or panic before step 3 | Restore the changed files in the working copy, from a pending journal first and then the volume. Nothing is stored |
| Step 3 fails | Same restore. `/sync` returns 500 `nothing_stored`, or 507 when space is out |
| I/O or lock error inside a `/sync` change | The whole batch fails and no verdict is stored: 500, or 507 when the working copy is full |
| Crash after step 3 | Startup replays the journal. Replay writes whole files, so repeating it is safe |
| Step 4 fails | The write is committed, so reply with success. Keep the journal, refuse new writes, report unhealthy, retry in the background until health recovers |
| Reply lost | The client repeats the request ID and gets the stored verdicts |

A refused or failed write is 503 (pending journal) or 500 on `/sync`, both marked `nothing_stored`, and
507 when space is out. On `/mcp` the status stays 200 and the tool result is a `hub_error`, as in the
Worker: the `rmcp` handler cannot set 503.

A lost MCP reply still has an unknown outcome, as today: the agent reads the task before it tries again.

**Startup:** take the lock, open and migrate SQLite, replay the journal, compare the volume with
`records`, build the working copy, then listen.

- A file edited while the hub was stopped gets a new revision.
- A file that is not UTF-8 is never sent as deleted: only a deleted record has null text. The hub skips
  such a record, leaves the file and logs its path.
- A missing file becomes a delete. If more than 5 files and more than 20% are missing, the hub refuses
  to start, because a missing mount looks the same (the laptop's rule). The owner restores the files or
  runs `new-epoch`, which accepts the volume as it is.
- A new or lost database with files present starts a new epoch. Keys must be created again.
- Editing `/data/vault` while the hub runs is not supported. The hub does not watch it.

**What SQLite holds:** the text of a write until step 4 ends, and the last text of deleted records for
30 days, which delete-versus-edit merges need. Live tasks exist only as files.

## Concurrency

- One mutex covers the core call and its commit, for reads too. Two claims run in order, so one wins
  and the other gets the core's conflict error.
- Calls run in `spawn_blocking`. A client that disconnects does not stop a started call.
- At most 64 calls wait; the next gets 503 with `retry-after`, decided before `rmcp` runs. As in the
  Worker, seven calls on 5,000 tasks each answer within 2 s, tested on a release build.

## Todoist

The core chooses its transport at compile time today (`native.rs` or `paused.rs`). Replace that choice
with an exchange that the caller passes in. The CLI passes the current `ureq` transport. The WASM build
keeps `paused.rs` as its default until phase 5, so the Worker keeps working. The hub passes one that:

1. commits the vault and releases the mutex;
2. does the HTTP request with the Worker's rules: `/api/` paths only, no redirects, 30 s, 8 MiB. It waits
   and retries a 429 itself, up to three times, and tells the core client to do no retries, because that
   client would sleep while the mutex is held;
3. takes the mutex again, also on failure, and returns the reply of a request it sent.

A stop (Todoist switched off, seen before a send; a failed commit; a timeout or other transport failure)
is final for the run, because the core records a per-task error and goes on: every later exchange
refuses, uncommitted files are restored, and the reason is recorded (nothing if switched off).

- The hub adds the token at step 2. The core never sees it.
- Native entity locks are real files, unlike in WASM. A run must hold none across an HTTP request, or
  an agent's call on that task would fail. The plan starts with a test for this.
- The run lock stays in the working copy and is never recorded.
- **Schedule:** one tokio task. SQLite stores the next time before a run starts, so a restart keeps the
  schedule. A run missed during downtime starts once. Two runs never overlap.
- Status, ownership by one device, and the switch-off rules stay as in the Worker.

## WebSocket stream

`axum` serves `GET /sync/stream`. A `tokio::sync::watch` channel carries the newest revision, so a slow
client skips to it. The hub sends `{"rev":N}` on connect and after each commit, and answers `ping` with
`pong`. The laptop already pings every 30 s, which keeps proxies open. Revocation and expiry close with
code 1008. Shutdown closes with 1001, and the laptop reconnects. The revision is published by the one
commit step inside the vault, so sync, restore, MCP and each Todoist commit all announce, also when the
client has left. A failed send, or one blocked for 10 s,
drops the socket: the laptop must not believe in a stream that lost a revision.

## Laptop fallback pass

Today the daemon runs a pass every 60 s even with a working stream. It now waits 10 minutes, but only
while all of these hold; otherwise it stays at 60 s:

- the stream is connected;
- the last pass had no change refused or marked invalid by the hub (only a later pass sends it again);
- the file watcher runs: it started and every later re-watch worked (without it, local edits are found
  only by the fallback).

The watcher treats a lost-events notice (`need_rescan`) or an error as a change to everything. Stream
events carry a generation, so a late one from a replaced connection is ignored.

`Report::skipped` does not count: a file that can never sync would keep 60 s for ever. When the stream
ends, the next pass is due no later than 60 s after the last one, and a reconnect does not push it back.
A silent half-open socket is found after 90 s, as today. Failed passes keep their retry backoff, and
`rev` on connect and after commits still starts a pass at once.

The loop still wakes every 60 s to read the config. The watcher ignores dot folders, so on that wake it
also compares the modification time of `<tasks>/.conflicts` with the value from before the last pass and
runs a pass if it differs. A dropped conflict copy (`sync conflicts resolve`) still syncs within 60 s.

While healthy, `shards sync status` can show a last success up to 10 minutes old.

## Limits

| Limit | Value |
|---|---|
| Request body | 4 MiB; `/sync` 2 MiB and 200 changes |
| Reply page | 500 records or 2 MiB; one record always fits |
| Vault | 1 GiB, configurable (the Worker had 40 MiB). Growth is refused with 507; deletes and admin still work |
| Members; kept requests and deleted records | 100; 30 days |

## Configuration

| Variable | Default | Purpose |
|---|---|---|
| `ADMIN_SECRET` or `ADMIN_SECRET_FILE` | none | Admin routes |
| `TODOIST_TOKEN` or `TODOIST_TOKEN_FILE` | none | Todoist sync |
| `PORT` | `8080` | Listen port, on all addresses |
| `SHARDS_DATA_DIR` | `/data` | Volume |
| `SHARDS_MAX_VAULT_MB` | `1024` | Vault limit |

The `_FILE` forms read Docker secrets; setting both forms is an error. `TODOIST_URL` exists for tests
and accepts loopback only. Owner, members, timezone and Todoist settings stay in `/admin/vault`. There
is no config file.

## Image and operation

`crates/shards-server/Dockerfile` has two stages: `rust:1.94.1` builds with `--locked`; Debian slim runs.
Both bases are pinned by digest. The image holds the binary and CA certificates and runs as UID 10001. A
root `.dockerignore` lists only what the build needs (including the sources of every workspace member,
which Cargo requires), so no secret or `target/` enters the context.

```bash
docker build -f crates/shards-server/Dockerfile -t shards-server .
docker run -d --name shards-hub -p 127.0.0.1:8080:8080 -v shards-data:/data \
  --env-file hub.env --restart unless-stopped --stop-timeout 60 shards-server
```

- **TLS:** the platform or a reverse proxy terminates HTTPS. The guide has a compose example with
  Caddy. Never publish port 8080 directly.
- **Platforms:** any host with a persistent disk and one replica. A deploy that overlaps two instances
  waits 30 s for the lock, then exits with a clear message.
- **Permissions:** if `/data` is not writable, the server exits and names the UID it needs.
- **Health:** `/health` returns 503 when a commit cannot reach the volume or SQLite cannot be read.
  `HEALTHCHECK` runs `shards-server health`.
- **Shutdown:** SIGTERM stops new requests and drops open connections after 30 s; it always finishes the
  running call and its commit, then exits.
- **Upgrade:** back up, rebuild or pull, restart. Migrations go forward only; going back needs the backup.
- **Backup:** stop the container and copy `/data`, or take an atomic volume snapshot.
- **Restore:** put `/data` back and run `shards-server new-epoch` before the start. Laptops then compare
  everything instead of trusting an old cursor. Check the key list: a key revoked after the backup
  works again.

## Tests and CI

- **Rust tests** in `crates/shards-server/tests/` replace the Worker suites for HTTP, keys, limits, sync
  and Todoist. They start the server on a free port with a temporary data folder and a fake Todoist.
- **Crash tests** stop at each point of the write path, restart, and check files, revisions and repeated
  requests. A second test kills the real process during `/sync` requests and repeats their IDs. Fault hooks exist only in
  test code; the image has no `/admin/test/*` route.
- **MCP tests** compare `tools/list` with the tool table and cover scopes, batches, instructions and gzip.
- **Egress tests:** a gzipped `/sync` reply goes through the real client. The fallback interval is tested
  as a function, and in the daemon with `SHARDS_SYNC_UNIT_MS`, so no test waits minutes. The watcher's
  rescan, error and failed re-watch paths are tested on their handlers.
- **The e2e test** (`services/shards-hub/test/e2e.test.ts`) stays TypeScript with the real CLI and
  daemon. Its harness gains a second backend: the native binary, or an image when `SHARDS_HUB_IMAGE` is
  set. It reads files from the data folder. In phase 5 it moves to `crates/shards-server/e2e/`.
- **CI:** `cargo test --workspace` already covers the crate. The `e2e` job runs the hub e2e; today no CI
  job runs it. The image build and its smoke test run when the Dockerfile, `Cargo.lock` or the server
  crate changes, and on every release. Rules in `scripts/changes.ts` get cases in `changes.test.ts`.

## Delivery phases

Each phase leaves `task check` green and the Worker working until phase 5.

1. **Server and storage.** Todoist exchange seam in the core, crate, working copy, journal, startup
   check, keys, admin, health, `/mcp`. Done when seam, crash and MCP tests pass.
2. **Sync.** `/sync`, restore, stream, limits, gzip, the slower fallback. Done when the e2e cases without
   Todoist pass on the binary.
3. **Todoist.** Hub exchange, schedule, status. Done when the full e2e passes on the binary
   and the Worker suites still pass.
4. **Image.** Dockerfile, compose example, guide, CI. Done when the full e2e passes on the image.
5. **Worker removal.** Delete `services/shards-hub`, `crates/shards-hub`, `wrangler.jsonc` and the
   `target_family = "wasm"` branches in `src/`. Update `AGENTS.md`, `README.md`, `docs/sync.md` and
   `docs/configuration.md`. End the TypeScript hub exception. The one `docs/spec` edit before wrap-up is
   the decision's link to the Worker README, which would otherwise fail validation.

Deployment and hub acceptance need the owner's host and come after phase 5.

## Risks

- A bug in the working copy or the journal affects every write. The crash tests come before `/sync`.
- `rmcp` changes quickly. Pin the exact version and keep it inside `mcp`.
- Some network filesystems do not honour `flock` or `fsync`. The guide asks for a local or block volume.
- The exchange seam touches the laptop's Todoist code. Its current tests must pass unchanged.
- A revision lost on a socket that stays open now waits up to 10 minutes. The new hub drops such sockets.
  The Worker only logs a failed send, so a laptop still linked to it can be that late.

## Open questions

1. **Publish an image?** Default: build from source. Publishing to a registry for amd64 and arm64 makes
   the hub easier for others to run, but adds a release step and a security-update duty.
2. **Vault limit.** Default: 1 GiB.
3. **Non-root image.** Default: UID 10001. Some platforms mount volumes as root; there the owner must set
   the volume's owner or run the container as root.
4. **Image e2e on every pull request?** Default: only when image inputs change, and on releases.

## Shape changes

- `decisions/hosted-hub.md`: container built, transition ends, SQLite journal and deleted text stated.
- `tech/architecture/tech-tech-stack.md`: `shards-server` stack; WASM and Workers removed.
- `tech/architecture/tech-overview.md`: the server is no longer reserved.
- `tech/architecture/tech-architecture-overview.md`: container, volume and SQLite replace the Worker.
- `tech/architecture/tech-security-model.md`: API keys, admin secret, TLS boundary, volume contents.
- `tech/ci.md`: hub e2e and image checks.
- `plan.md`: arc status.
- `flows/delivery/plan-current-focus.md`: next step is deployment and hub acceptance.
- `flows/delivery/plan-feature-sequence-1.md`: 16h status and evidence.
