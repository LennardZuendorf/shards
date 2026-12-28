# Container Hub Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Cloudflare Worker hub with one native Rust server, `shards-server`, shipped as a Docker image, with no protocol change. The laptop client changes only to lower hub egress (gzip, slower fallback pass).

**Architecture:** The core writes to a disposable working copy; one SQLite transaction commits a redo journal; `/data/vault` follows by replay. One async mutex orders core calls with their commits, and the Todoist exchange releases it for each HTTP request. The behaviour source for every route is `services/shards-hub/src/*.ts` until Phase 5 deletes it.

**Tech Stack:** Rust 1.94.1, `axum` 0.8.9, `tokio` 1.53, `rmcp` 3.17.0, `rusqlite` 0.44 (`bundled`), `ureq` 3, `rustix` 1; TypeScript only for the e2e test and tooling.

**Spec:** `docs/superpowers/specs/2026-12-28-container-hub-design.md`

## Global Constraints

- `rmcp` and `rusqlite` are dependencies of `crates/shards-server` only; the core gets no async runtime and no MCP SDK. Pin `rmcp = "=3.17.0"`.
- `shards-server`: the product version (`0.7.1` today), `#![forbid(unsafe_code)]`, and the clippy denies of `crates/shards-hub/Cargo.toml`.
- One implementation per task rule: the server calls the core and never re-implements merge, scope or claim logic.
- Layering: `src/{mcp,sync,todoist}/` of `shards-server` use only `crate::hub` (the `Hub` type and what it re-exports), their own folder and the core; never each other or `db`.
- Agent keys reach tasks only: their scopes are `tasks:read` or `tasks:write`.
- Never log keys, secrets, request bodies or task text. No `/admin/test/*` route.
- Limits: body 4 MiB; `/sync` 2 MiB and 200 changes; reply page 500 records or 2 MiB (one record always fits); vault 1 GiB (`SHARDS_MAX_VAULT_MB=1024`); 100 members; kept requests and deleted records 30 days; 300 calls per key per minute; 64 waiting calls, the next gets 503 with `retry-after`.
- Admin paths and the `shards_` key format do not change.
- Gzip covers `/sync` and `/mcp` replies only; never `/admin/*`, request bodies or WebSocket messages.
- Laptop fallback pass: 600 loop units (10 minutes) while the stream is up, no change was refused or invalid and the watcher runs; else 60 units.
- Tests cover behaviour, not docs wording or CI shape (the `scripts/changes.ts` rules are the exception).
- `docs/spec` is frozen during implementation; the design's "Shape changes" are written at wrap-up. The one exception is the broken link in Task 18.
- Work on a branch. Commits are `type(scope): subject`, at most 50 characters, with the session's attribution lines. No push or PR unless asked.

## Review Focus

1. A secret file that ends in a newline (the normal Docker secret): accepted, newline ignored. Task 2.
2. A volume with symlinks, `.DS_Store`, swap files or binary files: never followed out of the vault, never deleted, startup succeeds. Task 5.
3. A request body between 2 and 4 MiB on a route other than `/sync`: accepted (`axum`'s own 2 MB default must be off). Task 6.
4. A client that disconnects during a write: the write still commits. Task 8.
5. SQLite or the disk is full during a `/sync`: 507, nothing stored, and the same request succeeds later. Task 9.

The design covers restore order, verdict-only commits, `synchronous=EXTRA`, 429 retries and the WASM default transport.

## Order and parallel work

| Phase | Tasks | In parallel |
|---|---|---|
| 1 Server and storage | 1–8 | 1 and 2 first, together. Then 3 and 7's key functions. Then 4 → 5 → 6 → 7 → 8 |
| 2 Sync | 9–13 | 10, 11 and 12 after 9 |
| 3 Todoist | 14–15 | none |
| 4 Image | 16–17 | none |
| 5 Worker removal | 18–19 | none |

**Phase gate** (end of every phase): `task check` prints `check passed`. In Phases 1–3 also run `pnpm -C services/shards-hub test` (needs `rustup target add wasm32-wasip1`; no CI job runs it); all suites pass.

---

## Phase 1: Server and storage

### Task 1: Todoist exchange seam and the no-lock test (riskiest)

**Files:**
- Modify: `src/todoist/transport.rs`, `src/todoist/transport/native.rs`, `src/todoist/transport/paused.rs`, `src/todoist/client.rs`, `src/todoist/mod.rs`, `src/todoist/sync.rs`
- Test: `tests/todoist_exchange.rs` (new)

**Interfaces (produces):**

```rust
// shards::todoist
pub struct ExchangeReply { pub status: u16, pub retry_after_secs: Option<u64>, pub body: Option<String> }
pub trait Exchange {
    fn exchange(&self, path: &str, payload: Option<&str>) -> std::result::Result<ExchangeReply, String>;
    fn retries(&self) -> u32 { 0 }
}
pub fn sync_with(cfg: &Config, config_path: &Path, options: SyncOptions, exchange: Box<dyn Exchange>) -> Result<SyncOutcome>;
```

`sync()` keeps its signature and behaviour. `sync_with` never resolves or reads a token. `SyncOptions` stays `Copy`, so the exchange is an argument, not a field.

- [x] **Step 1: Write the failing tests** (a fake `Exchange` over a `RefCell<Vec<Task>>`; vault from `tempfile`; no token in the environment):
  - `no_entity_lock_is_held_during_a_todoist_request`: seed three linked tasks by one `sync_with` pull; then edit one title locally, delete one file, and drop one task from the fake. In each `exchange` call of the next run assert that `<vault>/tasks/.locks` holds no file, and that `Server::call_with(cfg, "shards_task_append", …)` on a linked task returns `Ok` in under 1 s. Assert the run posted an update and a close, and fetched one task by ID.
  - `an_injected_exchange_needs_no_token`: `sync_with` returns `Done`.
  - `a_429_from_an_exchange_with_no_retries_fails_at_once`.
- [x] **Step 2:** `cargo test -p shards --test todoist_exchange` → FAIL: `sync_with` not found.
- [x] **Step 3: Implement.** `native::Transport` and `paused::Transport` implement `Exchange` (native reports `client::MAX_RETRIES`); `Client` holds `Box<dyn Exchange>`; `fetch` takes the built `Client`. If the lock assertion fails, fix the holder in the core: release before the request and re-resolve after it.
- [x] **Step 4:** `cargo test -p shards --test todoist_exchange && cargo test -p shards todoist` → PASS, and no existing Todoist test file is edited.
- [x] **Step 5:** `cargo build --locked --release --target wasm32-wasip1 -p shards-hub` → builds. Commit `refactor(todoist): inject the HTTP exchange`.

### Task 2: Crate, environment and dependency guard

**Files:**
- Create: `crates/shards-server/Cargo.toml`, `src/{lib.rs,main.rs,env.rs}`, `tests/env.rs`
- Modify: `Cargo.toml` (workspace members), `scripts/check.ts` (`coreDependencyGuard` regex becomes `/^(tokio|axum|tauri|rmcp|rusqlite) /`; new `serverLayeringGuard`)

**Interfaces (produces):**

```rust
pub struct Env { pub admin_secret: Option<String>, pub todoist_token: Option<String>, pub todoist_url: String,
                 pub port: u16, pub data: PathBuf, pub max_vault_bytes: u64 }
impl Env { pub fn read(var: impl Fn(&str) -> Option<String>) -> Result<Env, String>; }
```

- [x] **Step 1: Write the failing tests:** defaults are port `8080`, data `/data`, `1024 * 1024 * 1024` bytes, URL `https://api.todoist.com`; `ADMIN_SECRET_FILE` and `TODOIST_TOKEN_FILE` are read and trailing `\r\n` is dropped; both forms of one variable is an error that names both; `TODOIST_URL=http://example.com` is an error, `http://127.0.0.1:9` is accepted. An admin secret outside `^[!-~]{32,512}$` is kept as `None` (admin routes answer 503).
- [x] **Step 2:** `cargo test -p shards-server --test env` → FAIL (no such item).
- [x] **Step 3: Implement.** Binary commands: `serve` (default), `health`, `new-epoch`; unknown commands exit 2. Dependencies: `shards`, `serde`, `serde_json`, `toml`, `sha2`, `rustix`, `tokio`, `axum` (feature `ws`), `rusqlite` (`bundled`); add others in the task that first uses them.
  `serverLayeringGuard` runs in `lint()` for `rust`: in each `.rs` file under `crates/shards-server/src/{mcp,sync,todoist}/` (a folder may not exist yet) it fails, naming file and line, on `crate::` not followed by `hub` or the folder's own name (so `use crate::{…}` too), on `super::super` and on `super::{db,mcp,sync,todoist}`.
- [x] **Step 4:** `cargo test -p shards-server && node scripts/check.ts lint && node scripts/release/version.mjs check` → all pass. Prove the guard: add `src/sync/mod.rs` holding `use crate::db::Db;`, see `node scripts/check.ts lint` FAIL, delete it. Commit `feat(hub): add the shards-server crate`.

### Task 3: SQLite schema and records

**Files:** Create `crates/shards-server/src/db.rs`, `tests/db.rs`

**Interfaces (produces):**

```rust
pub struct Db { pub conn: rusqlite::Connection }            // Db::open(&Path) -> Result<Db, DbError>
pub enum Entry { Write { path: String, body: Vec<u8> }, Delete { path: String } }
pub fn record_key(path: &str) -> Option<String>;            // records.ts `recordKey`
pub fn record_paths(key: &str) -> Vec<String>;              // records.ts `recordPaths`
// all take &rusqlite::Transaction (or &Connection) and `now_ms: i64` where time matters
pub fn head(c) -> u64;
pub fn revise(tx, entries: &[Entry], exists: &dyn Fn(&str) -> bool, old_text: &dyn Fn(&str) -> Option<Vec<u8>>, now_ms) -> bool;
pub fn restate(tx, key: &str, sent: Option<&str>, stored: Option<&str>, before: u64) -> bool;
pub fn tombstone(c, key: &str, now_ms) -> Option<(String, Vec<u8>)>;
pub fn page(c, since: u64, read: &dyn Fn(&str) -> Option<String>) -> Page;   // Page { rev, records: Vec<shards::sync::Record>, more }
// text is None only for a row with deleted_at; a live row that `read` cannot give as UTF-8 is left out
```

Tables: `settings`, `tokens`, `requests` as in `vault.ts`; `records(key, rev, path, hash, last, deleted_at)`; `journal(seq INTEGER PRIMARY KEY, path TEXT, body BLOB)` with a NULL body for delete. Pragmas: `journal_mode=DELETE`, `synchronous=EXTRA`. `PRAGMA user_version = 1`; a larger value is an error. `settings.epoch` is 16 random bytes in hex, set once.

- [x] **Step 1: Write the failing tests:** `record_key` table (task in `open/` and `done/`, conflict, `todoist/`, `todoist/deleted/`, notes and dot files give `None`); a move `open`→`done` in one batch is one revision; a delete keeps `last` and `tombstone` returns it for 30 days and not on day 31; `page` returns 500 records then `more`, stops before 2 MiB, and returns one 3 MiB record alone; a live row whose `read` gives `None` is not in the page, and only a deleted row has null text; `restate` bumps only when `stored != sent` and the key was not revised after `before`; a database with `user_version = 2` fails to open.
- [x] **Step 2:** `cargo test -p shards-server --test db` → FAIL.
- [x] **Step 3: Implement** as a port of `services/shards-hub/src/records.ts`.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): add the SQLite bookkeeping`.

### Task 4: Working copy, commit and replay

**Files:**
- Create: `crates/shards-server/src/vault.rs`, `tests/crash.rs`
- Modify: `src/sync/hub.rs` (`apply` fails on I/O and lock errors), `tests/sync_hub.rs`
- Modify: `src/storage/trash.rs` (add `pub fn Policy::vault() -> Policy`), `src/config.rs` (add `pub fn Config::with_trash_policy(&self, Policy) -> Config`)

**Interfaces:**
- Consumes: Task 3.
- Produces:

```rust
pub enum Point { BeforeCommit, AfterCommit, Apply(usize), BeforeClear }
pub type Faults = Arc<dyn Fn(Point) -> std::io::Result<()> + Send + Sync>;   // only tests pass a failing one
pub enum WriteError { Core(shards::ShardsError), Full, Unavailable, Storage }
impl Vault {
    pub fn open(data: &Path, max_bytes: u64, faults: Faults) -> Result<Vault, StartError>;
    pub fn config(&self) -> Result<Config, WriteError>;          // from `settings`, via config::from_table(.., Some(working))
    pub fn write<T>(&mut self, change: impl FnOnce(&Config) -> shards::Result<T>,
                    record: Option<Box<dyn FnOnce(&Records, &T) -> rusqlite::Result<()> + '_>>)
                    -> Result<T, WriteError>;
    pub fn commit(&mut self) -> Result<(), WriteError>;          // diff, journal, apply; used by Todoist
    pub fn head(&self) -> u64;
    pub fn page(&self, since: u64) -> Result<Page, WriteError>;   // db::page; layers never name `db`
    pub fn revs(&self) -> tokio::sync::watch::Receiver<u64>;    // sent by the one commit step
}
pub type SharedVault = Arc<tokio::sync::Mutex<Vault>>;           // owned guards, needed by Task 14
// `Records<'tx>` wraps the commit transaction: `tombstone`, `restate`, `store_verdicts`.
```

The config table is the one `vault.ts` `config()` builds (`builtin` search, device `shards-hub`, collections, `[todoist]`), as a `toml::Table`, not text. Every config gets `Policy::vault()`. The diff covers every regular file except `.locks/`, any `*.lock` at any depth under `.shards/` (the run lock is `.shards/todoist/sync.lock`) and `.shards/trash/`; delete the trash after each call.

- [x] **Step 1: Write the failing tests** (`data` is a `tempfile` dir; "reopen" drops the `Vault` and opens again):
  - `a_crash_at_each_point_keeps_the_write_or_nothing`: for `BeforeCommit` the reopened volume and `head` are unchanged; for `AfterCommit`, `Apply(1)`, `BeforeClear` the volume holds the whole change (a finish: `done/<id>.md` exists, `open/<id>.md` does not), the journal is empty, and `head` advanced once.
  - `a_failed_apply_is_committed_then_refuses_new_writes`: with `Apply` failing, the first write returns `Ok`, the next changing write returns `Unavailable`, a read still sees the first, and the refused write leaves the first write in the working copy. Clear the fault: the next write succeeds and the volume holds both.
  - `a_core_error_or_panic_restores_the_working_copy`.
  - `a_recorded_request_commits_without_a_file_change`.
  - `growth_over_the_limit_is_refused_and_delete_still_works` (`Full`; a change to `.shards/todoist/status.json` alone passes).
  - `an_unchanged_call_writes_nothing` (journal and `head` untouched).
  - `a_full_working_copy_is_full_and_restored`: `change` writes a file, then returns `ShardsError::Io(std::io::Error::from_raw_os_error(28))`. The result is `Full`, the file is gone, the `record` closure never ran (no stored verdicts) and the volume and `head` are unchanged.
  - In `tests/sync_hub.rs`, `an_io_error_fails_the_batch`: put a regular file where `apply` needs a folder; `apply` returns `Err`, not `Ok` with `Invalid`. A kept version that is not UTF-8 stays a per-change `Invalid`.
- [x] **Step 2:** `cargo test -p shards-server --test crash` and `cargo test -p shards --test sync_hub` → FAIL.
- [x] **Step 3: Implement** the design's five write steps. Detect change by inode, size, ctime, then bytes. Apply writes before deletes with `shards::storage::atomic_write`, fsync every parent up to the vault root, and also after removals. Before a new write, retry a pending journal; if it still fails and the call changed files, restore (journal over volume) and return `Unavailable`. Run `change` inside `catch_unwind`. `SQLITE_FULL` and `ShardsError::Io` of kind `StorageFull` or `QuotaExceeded` map to `Full`.
  In `src/sync/hub.rs`, `apply` returns `Err` for `ShardsError::Lock` and for `ShardsError::Io`, except the kinds `InvalidData` and `InvalidFilename`: those belong to one change and would block every later batch. All other errors stay `Verdict::Invalid`. This is shared core code: the Worker reloads its memory on an error reply and answers 500 `nothing_stored`, and the laptop then asks each change alone.
- [x] **Step 4:** `cargo test -p shards-server --test crash && cargo test -p shards trash && cargo test -p shards --test sync_hub --test sync_sim && pnpm -C services/shards-hub test` → PASS. Commit `feat(hub): commit writes through a redo journal`.

### Task 5: Startup check, lock and new epoch

**Files:** Modify `crates/shards-server/src/{vault.rs,main.rs}`; create `tests/startup.rs`

**Interfaces (produces):** `pub enum StartError { Locked, NotWritable { uid: u32 }, NewerSchema, Missing { missing: usize, total: usize }, Io(String) }`; `pub fn new_epoch(data: &Path) -> Result<(), StartError>`.

- [x] **Step 1: Write the failing tests:** a second `open` waits 30 s for `hub.lock` then returns `Locked` (make the wait a parameter and use 100 ms); a file edited while closed gets a new revision; a removed file becomes a delete with its tombstone text absent; 6 of 20 files removed returns `Missing`, 5 of 20 opens; `new_epoch` accepts the volume and changes the epoch; a deleted `hub.sqlite` with files present gives a new epoch; a symlink to a file outside the vault, a `.DS_Store` and a binary file survive open and one write untouched; a task file that is not UTF-8 lets the hub start, stays on the volume, and no `page` reports it as deleted (the page leaves it out and the path, not the content, is logged).
- [x] **Step 2:** `cargo test -p shards-server --test startup` → FAIL.
- [x] **Step 3: Implement** the design's startup order: lock (`rustix::fs::flock`), open and migrate, replay, compare `records.hash`, copy to a fresh temp dir (skip symlinks), then ready. `NotWritable`'s message names the current UID.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): check the volume at startup`.

### Task 6: HTTP outer layer, health and shutdown

**Files:** Create `src/{hub.rs,http.rs}`, `tests/http.rs`, `tests/support/mod.rs`; modify `src/{lib.rs,main.rs}`

**Interfaces (produces):**

```rust
pub struct Hub { /* env: Env, vault: SharedVault, waiting: AtomicUsize, rates, revs: watch::Receiver<u64> from Vault::revs */ }
impl Hub { pub fn open(env: Env, faults: Faults) -> Result<Arc<Hub>, StartError>;
           pub fn reserve(&self) -> Result<Slot, Busy>;                  // one of 64 queue places
           pub async fn call<T: Send + 'static>(&self, slot: Slot, f: impl FnOnce(&mut Vault) -> T + Send + 'static) -> Result<T, Failed>; }  // spawn_blocking
pub async fn serve(hub: Arc<Hub>, listener: tokio::net::TcpListener, stop: impl Future<Output = ()>) -> std::io::Result<()>;
```

`tests/support` produces `TestHub::start()` (port 0, admin secret, temp data) with `request(method, path, bearer, body)`.

- [x] **Step 1: Write the failing tests**, porting the refusal cases of `services/shards-hub/test/hub.test.ts` with the same statuses and bodies: declared size over 4 MiB → 413 before auth; agent/device route without a `shards_` bearer → 401 with `www-authenticate: Bearer realm="shards"`; unknown path → 404; admin without a valid secret → 503, wrong → 401; a chunked body over 4 MiB → 413; a 3 MiB admin body is read; `GET /health` → 200 `ok`, and 503 `unavailable` while an apply fault is active; the 65th waiting call → 503 with `retry-after`; an unknown or revoked key with an unsent body → 401 at once; a stalled header or body upload is closed by its timeout while `/health` still answers; the 257th connection waits; stop returns within the deadline with a stalled upload open; after an apply fault is cleared, `/health` returns to `ok` with no new write.
- [x] **Step 2:** `cargo test -p shards-server --test http` → FAIL.
- [x] **Step 3: Implement** one outer layer in the order: declared size, bearer prefix, route, admin secret, key lookup and rate limit, bounded body, queue slot. The lookup locks the vault briefly outside the queue. Task 7 supplies the lookup; until then the layer takes it as a function. Disable `axum`'s `DefaultBodyLimit`. Serve with `hyper-util` and `.with_upgrades()`: header timeout 10 s, body timeout 30 s, at most 256 connections, shutdown deadline 30 s (a running core call and its commit still finish). A tokio task retries a pending journal every 5 s. Print `shards-server listening on <addr>` once. SIGTERM: stop accepting, then take the vault mutex before exit. `health` command: `ureq` GET on `127.0.0.1:$PORT/health`, exit 0 or 1.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): serve health and refusals`.

### Task 7: Keys and admin routes

**Files:** Create `src/{keys.rs,admin.rs}`, `tests/admin.rs`

**Interfaces (produces):** `pub fn parse_new_token(body: &Value, now_ms: i64) -> Result<NewToken, String>`; `pub fn new_secret() -> String` (`shards_` + 43 base64url characters of 32 random bytes); `pub fn lookup(c, bearer: &str, kind: Kind, now_ms) -> Option<Grant>`; `pub struct Grant { pub id: String, pub name: String, pub scopes: Vec<String> }`; `pub fn principal(c, actor: &str, scopes: &[String]) -> shards::Result<Principal>` (`vault.ts` `principal()`); `Hub::admit(&self, key_id: &str) -> bool`.

- [x] **Step 1: Write the failing tests** from `hub.test.ts` and `limits.test.ts`: each `parseNewToken` refusal message of `tokens.ts`, except that `spaces` accepts only `tasks` (`["notes"]`, `["tasks","memories"]`, `["scratch"]` and `["assets"]` answer 400 `spaces must be a list of tasks`, and no key is stored); default expiry 90 days, `days: null` none; a secret is shown once and only its SHA-256 is stored; device keys fail on `/mcp` and agent keys on `/sync`; revoke → 204 then 401; the 301st call in a minute → 429 with `retry-after: 60`; owner change after tokens exist → 409; 101 members → 400; settings and names are validated by `Principal::new` + `validate_config` before saving.
- [x] **Step 2:** `cargo test -p shards-server --test admin` → FAIL.
- [x] **Step 3: Implement** `GET/PUT /admin/vault`, `GET/POST /admin/tokens`, `DELETE /admin/tokens/{id}` as `vault.ts` `serveAdmin`. Compare the admin secret as SHA-256 digests with `subtle`. Randomness from `getrandom`.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): add keys and admin routes`.

### Task 8: `/mcp` over rmcp

**Files:** Create `src/mcp/mod.rs`, `tests/mcp.rs`; modify `Cargo.toml` (`rmcp = { version = "=3.17.0", default-features = false, features = ["server", "transport-streamable-http-server"] }`)

**Interfaces:** Consumes `Hub::{reserve, call}` (the outer layer puts the `Slot` in the request extensions, so a full queue is HTTP 503 before `rmcp`; the handler cannot set that status), `Grant` and `principal` (re-exported by `crate::hub`), `Principal::{tools, instructions}`, `Server::for_daemon_request(cfg, ToolProfile::All, None).call_in(&CallCtx, name, args)`, `shards::mcp::errors::{success, failure}`.

- [x] **Step 1: Write the failing tests** (JSON-RPC posted with `accept: application/json, text/event-stream`): `tools/list` equals `Principal::tools()` for the key's scopes and has no `host_` name; for a `tasks:write` key it has no note, memory, scratch or asset tool, a `shards_note_new` call is refused, and `shards_search` does not return a note file seeded on the volume; `initialize` instructions start with the `WORKFLOW` text of `crates/shards-hub/src/main.rs` and name the actor; `discover` returns the same text; two concurrent claims give one success and one `claim_conflict`; a body starting `[` → 400; `GET` and `DELETE /mcp` → 405; `host: hub.example.com` is accepted; a 3 MiB call is accepted; a connection closed right after sending `shards_task_new` still leaves the task on the volume; a full queue → 503 with `retry-after`; each `WriteError` is HTTP 200 with an `isError` result of kind `hub_error`, as `vault.ts` answers: `Full` names the limit, `Unavailable` says the volume cannot be written and nothing was stored, `Storage` says the hub failed and nothing was stored; a `tools/list` with `accept-encoding: gzip` answers `content-encoding: gzip` and `vary: accept-encoding`, and `flate2` (dev-dependency) decodes it to the same JSON as without the header; an admin route with the same header answers without `content-encoding`.
- [x] **Step 2:** `cargo test -p shards-server --test mcp` → FAIL.
- [x] **Step 3: Implement** a `ServerHandler`; mount `StreamableHttpService::new(factory, Arc::new(NeverSessionManager::default()), config)` with `.with_legacy_session_mode(false).with_json_response(true).disable_allowed_hosts()`. The layer puts `Grant` in request extensions; read it via `ctx.extensions.get::<http::request::Parts>()`, and error when absent. Override `initialize` (start from `self.negotiate_initialize(&request)`) and `discover` (`DiscoverResult::from_server_info`) to set `instructions`. Add `tower-http` (`default-features = false`, `features = ["compression-gzip"]`) and put `CompressionLayer::new()` on the `/mcp` route only, keeping its default predicate. Move `WORKFLOW` here as a copy; `crates/shards-hub` keeps its own until Task 18.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): serve MCP`.

---

## Phase 2: Sync

### Task 9: `/sync`, restore and Todoist file upload

**Files:** Create `src/sync/mod.rs`, `tests/sync.rs`

**Interfaces:** Consumes `shards::sync::{hub::apply, Change, Outcome, Verdict}`, `Vault::{write, page}` and `Records`, through `crate::hub`. Produces `POST /sync`, `POST /sync/restore`, `PUT /sync/todoist/files`.

- [x] **Step 1: Write the failing tests**, porting every case of `services/shards-hub/test/sync.test.ts` and the sync cases of `limits.test.ts` with the same statuses, `kind` values and messages (`other_hub`, `cursor_ahead`, `nothing_stored`, 413, 507). A write refused for a pending journal is 503 with `kind: "nothing_stored"`. Add: a repeated request ID after a crash at `AfterCommit` returns the stored verdicts and does not append twice; a full database returns 507 and the same request succeeds after space returns.
- [x] **Step 2:** `cargo test -p shards-server --test sync` → FAIL.
- [x] **Step 3: Implement** `vault.ts` `sync`/`merge`/`restore`/`uploadTodoist` and the checks of `sync-body.ts`. Verdict storage, tombstone lookup (`change.deleted`) and `restate` go in the `record` closure. The limit message names the configured MB. Put `CompressionLayer` on `/sync` as on `/mcp`. In the root `Cargo.toml` add `"gzip"` to `ureq`'s features. The feature is crate-wide: the laptop's Todoist transport (`src/todoist/transport/native.rs`) also asks for gzip and decodes it.
  Add to the tests of Step 1 `a_gzipped_reply_round_trips_through_the_real_client` in `tests/sync.rs`: `shards::sync::client::Client` calls `sync` through a forwarding TCP socket in the test that records both heads; assert the request has `accept-encoding: gzip`, the reply has `content-encoding: gzip`, and the decoded `SyncReply` holds the pushed records.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): sync laptops`. Also run `cargo test -p shards todoist` (same `ureq`) and `cargo test --release -p shards --test cli_contract` (cold start under 10 ms with `flate2` linked).

### Task 10: Kill the real process

**Files:** Create `tests/kill.rs`

- [x] **Step 1: Write the test** `a_killed_server_replays_and_applies_each_request_once`: spawn the binary (`env!("CARGO_BIN_EXE_shards-server")`) and send `POST /sync` requests with ids, 200 changes each (creates and appended text), so that applying takes long. SIGKILL at a varying point, restart on the same data, send the same id again; 20 rounds. Assert the stored verdicts match the volume: every accepted task is there exactly once with each appended text once, no task is reported or removed as deleted, and `head` never goes back. MCP replies cannot show this: a reply leaves only after the volume is written.
- [x] **Step 2:** `cargo test -p shards-server --test kill` → PASS. Prove it can fail: skip the replay call locally, see FAIL, restore.
- [x] **Step 3:** Commit `test(hub): kill the server during a sync`.

### Task 11: WebSocket stream and slower fallback pass

**Files:** Create `src/sync/stream.rs`, `tests/stream.rs`; modify `crates/shards-host/src/{lib.rs,sync_loop.rs,bin/shards-host.rs}`, `crates/shards-host/tests/{sync_daemon.rs,watcher.rs}`, `src/sync/pass.rs`, `services/shards-hub/test/e2e.test.ts` (comment)

**Interfaces (produces):** `Timing::interval(up: bool, settled: bool, watching: bool) -> Duration` (600 units when all are true, else 60); `Event::Disconnected` and `Event::Unwatched`; `Connected`, `Disconnected` and `Rev` carry the stream generation; `SyncSignal::unwatched()`; `watch(host, debounce, emit, lost: impl Fn() + Send + 'static)`; `Report` gets `#[serde(skip)] pub invalid: usize`, counted where `outcome()` sees `Verdict::Invalid`; `one_pass` returns `settled` (`Report::refused` is empty and `invalid` is 0).

- [x] **Step 1: Write the failing hub tests:** `{"rev":N}` on connect and after each commit, also when the writing client disconnected before the reply; text `ping` → `pong`, and nothing else in between when nothing changed; non-upgrade → 426; revoke and expiry close with 1008; server stop closes with 1001 and `serve` returns; an open stream gets the new `rev` after `/sync/restore`.
- [x] **Step 2:** `cargo test -p shards-server --test stream` → FAIL (test client: `tokio-tungstenite` 0.28 dev-dependency).
- [x] **Step 3: Implement** `GET /sync/stream` on the `watch` channel; the channel is `Vault::revs()`: the one commit step that `write` and `commit` share sends `head` whenever it moved (also by `record`), and no handler sends; drop the socket when a send fails or blocks for 10 s; check expiry before each send and on a 30 s tick.
- [x] **Step 4:** same command → PASS. Commit `feat(hub): stream revisions`.
- [x] **Step 5: Write the failing client tests.** In `sync_loop.rs`: `interval` for all eight inputs; a disconnect moves `due` to at most 60 units after the last pass and never later; `an_event_from_a_replaced_stream_is_ignored` (a `Connected` with the old generation leaves `up` false). In `lib.rs`, on the two helpers of Step 7: a result holding a `need_rescan()` event without paths, and an `Err` result, both invalidate all; a failed re-watch calls `lost`. In `sync_daemon.rs` with `SHARDS_SYNC_UNIT_MS=20` (60 units = 1.2 s, 600 = 12 s, silence 1.8 s), link and settle, then:
  - `the_fallback_slows_while_the_stream_is_up`: `syncs_during(4 s) == 0`; set `refuse_stream` and `silent`; after the 1.8 s silence, `syncs_during(4 s) >= 2`.
  - `a_refused_change_keeps_the_short_fallback`: the fake hub refuses any request holding one change. One refused pass makes two requests, so count only requests that carry that change: after the first, at least 2 more in 4 s.
  - `an_invalid_change_keeps_the_short_fallback`: the same count when the fake answers `status: "invalid"` for the change.
  - `a_changed_conflicts_folder_syncs_within_the_short_fallback`: with the stream up, put a kept version in `<tasks>/.conflicts`; `syncs_during(3 s) >= 1`.
- [x] **Step 6:** `cargo test -p shards-host --lib` and `cargo test -p shards-host --test sync_daemon` → FAIL.
- [x] **Step 7: Implement** as the design's "Laptop fallback pass". `listen()` sends `Disconnected` when `read()` returns; an aborted or replaced stream task also counts as down. Each new `listen` task gets the next generation, and the loop drops stream events of an older one, which may still be queued after a hub change. In `watch`, move the handling of a debouncer result and the re-watch into two helpers: `need_rescan()` or `Err` sets `invalidate_all` (today both are dropped), and a failed `watcher.watch` calls `lost`. `VaultChange` goes over the wire and gets no new field. The loop keeps `up`, `settled`, `watching`, `last_pass` and the `.conflicts` modification time read before the pass. After a successful pass `due = last_pass + interval(..)`; `Disconnected` sets `due = min(due, last_pass + 60 units)` unless a retry is pending. It sleeps at most 60 units at a time, so config changes and idle-out are seen as today. In `bin/shards-host.rs` clone `sync` before the call: one clone moves into `emit`, one into `lost` (which calls `unwatched()`), and the `watcher disabled` arm calls `sync.unwatched()` on the original. Update the caller in `tests/watcher.rs`. Update the timing comments in `sync_daemon.rs` and `e2e.test.ts`.
- [x] **Step 8:** the commands of Step 6 and `cargo test -p shards-host --test watcher && cargo clippy -p shards-host --all-targets --locked -- -D warnings` → PASS, the older daemon tests included. Commit `feat(sync): slow the fallback on a live stream`.

### Task 12: Keep the Worker's speed assertion

**Files:** Create `tests/timing.rs`; modify `scripts/check.ts`

- [x] **Step 1: Write the test** `a_vault_of_5000_tasks_answers_within_two_seconds`, a port of the case in `services/shards-hub/test/hub.test.ts`: seed 5,000 tasks, then over `/mcp`, sending `accept-encoding: gzip`, run its seven calls (list, next, get, append, new, search, get) and assert each succeeds in under 2 s, printing each time. Mark it `#[cfg_attr(debug_assertions, ignore)]`, as `crates/shards-host/tests/timing.rs` does, and add the release run beside that one in `check.ts` `e2e()`.
- [x] **Step 2:** `cargo test --release -p shards-server --test timing -- --nocapture` → PASS. Add no lock-free read path. Commit `test(hub): hold call time on a large vault`.

### Task 13: e2e on the native binary

**Files:** Modify `services/shards-hub/test/{harness.ts,e2e.test.ts}`

**Interfaces (produces):** `hub(storage)` returns the native backend when `SHARDS_HUB_BIN` is set: same members, `files()` reads `<data>/vault` without lock files, plus `runs(): Promise<string>` on both backends (Worker: `test/runs`; native: `last_started` of `.shards/todoist/status.json`, or `""`). `SHARDS_BIN_DIR` (default `target/debug`) locates `shards` and `shards-daemon`. Callers compare `runs()` with `!==`.

- [ ] **Step 1:** Add the backend; start with `PORT=0` and read the `listening on` line.
- [ ] **Step 2:** Run `cargo build -p shards -p shards-host -p shards-server --bins && SHARDS_HUB_BIN=$PWD/target/debug/shards-server node --test --test-skip-pattern='Todoist|linked task' services/shards-hub/test/e2e.test.ts` → all pass.
- [ ] **Step 3:** `pnpm -C services/shards-hub lint && pnpm -C services/shards-hub test:e2e` → Worker backend still passes. Run the phase gate. Commit `test(hub): run e2e on the native hub`.

---

## Phase 3: Todoist

### Task 14: Hub exchange

**Files:** Create `src/todoist/mod.rs`, `tests/todoist.rs`, `tests/support/todoist.rs` (fake server, after `test/fake-todoist.ts`)

**Interfaces:**
- Consumes: Task 1 `sync_with`, `Exchange`; `SharedVault`; `shards::todoist::status::{record_ok, record_error, record_off, record_next_due}`.
- Produces: `pub fn run(hub: &Hub, next_due: Option<DateTime<Utc>>)` (blocking). The turn is `Rc<RefCell<Option<tokio::sync::OwnedMutexGuard<Vault>>>>`, shared by the run and its exchange.

- [ ] **Step 1: Write the failing tests**, porting `test/todoist.test.ts` and `todoist-core.test.ts`, plus: while the fake holds a request, an MCP append on that task and another claim both succeed within 1 s; a `429` with `retry-after: 2` delays the run, not an MCP call; three retries then an error; a redirect is not followed; a path outside `/api/` is refused; a reply over 8 MiB stops the run; switch-off during a held request stops after recording that reply and records no error; after switch-off, a failed commit or a timeout, with several linked tasks left, the fake gets no further request, uncommitted files are back to the committed state, the reason is in the status file (nothing for switch-off), and an MCP write made meanwhile survives; a kill at the held request loses no committed step; an open `/sync/stream` gets the new `rev` after a commit in the middle of a run, while the fake holds the next request; `sync.lock` is never on the volume.
- [ ] **Step 2:** `cargo test -p shards-server --test todoist` → FAIL.
- [ ] **Step 3: Implement** `exchange`: `commit()`, drop the guard, `ureq` request (token added here; 30 s, `max_redirects(0)`, 8 MiB, retries as `http-file.ts` `todoistSend`), `blocking_lock_owned()`. A sent request's reply is returned; the next call checks before sending. Report `retries() == 0`. A stop (Todoist off, failed or pending commit, timeout or other transport failure, refused path, oversize reply) is sticky: `src/todoist/sync.rs` `run()` and `removals()` record a per-task error and go on, so every later `exchange` returns `Err` without sending. Retake the lock before every `Err`. After a stopped run, restore uncommitted files and record the reason (nothing if switched off). Otherwise, commit and publish `next_due` as `crates/shards-hub/src/main.rs` `todoist()` does. A missing token records `Todoist: set TODOIST_TOKEN on the hub`.
- [ ] **Step 4:** same command → PASS. Commit `feat(hub): run Todoist sync`.

### Task 15: Schedule, routes and full e2e

**Files:** Modify `src/{todoist/mod.rs,hub.rs,lib.rs}`, `tests/todoist.rs`

- [ ] **Step 1: Write the failing tests:** `PUT /sync/todoist` and `POST /sync/todoist/run` behave as `vault.ts` `setTodoist` (409 for a second device while the first has a live key, 409 `Todoist is off`); interval `0` runs once, `1..59` runs every 60 s; the next time is stored before the run, survives a restart, and a missed run starts once; two runs never overlap; switch-off returns only after the run ended.
- [ ] **Step 2:** `cargo test -p shards-server --test todoist` → FAIL.
- [ ] **Step 3: Implement** one tokio task, woken by a `Notify` on `Hub`, with `settings.todoist_next` read and written through `Vault`. The `todoist` layer serves both routes.
- [ ] **Step 4:** tests PASS; then `SHARDS_HUB_BIN=$PWD/target/debug/shards-server node --test services/shards-hub/test/e2e.test.ts` → every scenario passes. Run the phase gate. Commit `feat(hub): schedule Todoist sync`.

---

## Phase 4: Image

### Task 16: Dockerfile, compose and image e2e

**Files:** Create `crates/shards-server/{Dockerfile,compose.yaml,Caddyfile,README.md}`, `.dockerignore`; modify `services/shards-hub/test/harness.ts`

- [ ] **Step 1:** Add the `SHARDS_HUB_IMAGE` backend: `docker run --rm --network host --user $(id -u):$(id -g) -v <temp>:/data` with `PORT` set to a free port (`TODOIST_URL` must stay loopback, hence host networking; Linux only).
- [ ] **Step 2:** `SHARDS_HUB_IMAGE=shards-server node --test services/shards-hub/test/e2e.test.ts` → FAIL: no such image.
- [ ] **Step 3: Implement.** Stage 1 `rust:1.94.1` (`cargo build --release --locked -p shards-server`); stage 2 Debian slim with the binary and `ca-certificates`; both pinned by digest; `USER 10001`; `/data` owned by 10001; `HEALTHCHECK` runs `shards-server health`. `.dockerignore` is an allow list: `*`, then `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `src/`, `crates/`, `apps/desktop/src-tauri/{Cargo.toml,build.rs,src/}` (Cargo refuses a member without its targets), and `plugins/shards/skills/` (compiled in by `src/mcp/guide.rs`). The README holds the design's "Image and operation" text.
- [ ] **Step 4:** `docker build -f crates/shards-server/Dockerfile -t shards-server .` → builds; step 2's command → PASS; with a named volume, `docker run -d … -v smoke:/data shards-server` reports `healthy` and `docker stop` exits 0; `-v <root-owned dir>:/data` exits with a message naming UID 10001. Commit `build(hub): add the container image`.

### Task 17: CI

**Files:** Modify `scripts/changes.ts`, `scripts/changes.test.ts`, `scripts/check.ts`, `.github/workflows/ci.yml`

- [ ] **Step 1: Write the failing cases:** `crates/shards-server/src/lib.rs` → `['rust','image']`; `.dockerignore` → `['image']`; `crates/shards-server/Dockerfile` includes `image`; `Cargo.lock` → all parts; `src/lib.rs` has no `image`; `jobsFor(['image']).e2e === true`.
- [ ] **Step 2:** `node --test scripts/changes.test.ts` → FAIL.
- [ ] **Step 3: Implement.** Add part `image` with its rules above the general `crates/` rule. In `e2e()`: for `rust`, install `services/shards-hub` and run its e2e with `SHARDS_HUB_BIN` (release build, `SHARDS_BIN_DIR=target/release`); for `image`, build the image and run the e2e with `SHARDS_HUB_IMAGE`. The desktop and binary checks stay behind `rust || web`. In `ci.yml`: add the hub lockfile to the `e2e` pnpm cache paths and raise its `timeout-minutes` to 45 (cold image build). No new job.
- [ ] **Step 4:** `node --test scripts/changes.test.ts && node scripts/check.ts e2e && actionlint` → PASS. Commit `ci: check the hub server and image`.

---

## Phase 5: Worker removal

### Task 18: Move the e2e and delete the Worker

**Files:**
- Move: `services/shards-hub/test/{e2e.test.ts,harness.ts,fake-todoist.ts}` → `crates/shards-server/e2e/`, with its own `package.json`, `tsconfig.json`, lockfile
- Delete: `services/shards-hub/`, `crates/shards-hub/`, `src/todoist/transport/paused.rs`, `src/storage/lock/single.rs`
- Modify: `Cargo.toml`, `scripts/check.ts`, `.github/workflows/ci.yml`, `.dockerignore`, `docs/spec/decisions/hosted-hub.md` (link only, through the `spec` skill), every `target_family = "wasm"` site (`grep -rn 'target_family' src Cargo.toml`)

- [ ] **Step 1:** Move the three files; drop the Worker backend and `wrangler`; `lint` runs `tsc` (strict) and `check.ts lint` runs it for `rust`.
- [ ] **Step 2:** Delete the Worker, the hub crate and the WASM branches; `test/wrangler.jsonc` goes with the folder.
- [ ] **Step 3:** Through the `spec` skill, turn the link to `services/shards-hub/README.md` in the decision into plain text; change nothing else. `vibe spec validate --strict` → no errors.
- [ ] **Step 4:** `grep -rniE 'wasm|wrangler|shards-hub/' src crates scripts .github Cargo.toml` → no hit except the hub's device name `shards-hub`.
- [ ] **Step 5:** `node scripts/check.ts --all` → `check passed`. Commit `refactor(hub): remove the Worker`.

### Task 19: Docs

**Files:** `AGENTS.md`, `README.md`, `docs/sync.md`, `docs/configuration.md`

- [ ] **Step 1:** Replace Worker text with the container; end the TypeScript hub exception; say in `docs/sync.md` that replies are gzipped and that with a live stream the daemon's fallback pass is every 10 minutes (60 s otherwise), so `sync status` can show a last success that old; say that nothing is deployed and next is deployment and hub acceptance on the owner's host.
- [ ] **Step 2:** `vibe spec validate --strict && node scripts/check.ts --all` → no errors, `check passed`. Commit `docs: move the hub guide to the container`.
