---
type: feature-tech
feature: desktop-app
sibling: product.md
parent: ../../tech/architecture/README.md
updated: 2026-12-26
---

# Feature: Desktop App — Architecture

The embedded host described below is the desktop implementation baseline. The [daemon design](../../tech/architecture/tech-resident-core-design.md) moves vault calls and the watcher into the shared process. Tauri forwards UI calls and change events. Closing a window releases its subscription while other clients keep working.

Three new pieces over the synchronous core. **`crates/shards-host`** is a library whose
`Host::call(tool, args)` dispatches every `shards_*` tool through the existing MCP dispatcher
(`shards::mcp::tools::Server`) and adds 13 UI-only `host_*` tools (plus one alias) and a passive
vault watcher; its binary `shards-host` serves the same calls over axum on 127.0.0.1
(`POST /api/call/{tool}`, `GET /api/events` SSE) for browser mode, behind a Host/Origin/token
guard. **`apps/desktop/src-tauri`** (package `shards-desktop`) is a thin Tauri 2.12 shell exposing
one async command `shards_call` and forwarding watcher events as `vault://changed`.
**`apps/desktop/src`** is the React 19 app; it talks to whichever transport is present
(`isTauri()`), keeps server state in TanStack Query, and invalidates by space on change events.
A few additive core seams (raw delete, body replace, `notes::set_meta`, `write_new`) make this
possible; the 40-tool MCP table is untouched. This document describes the delivered code
(2026-10-16); § Designed, not built keeps the rest of the design.

**Parent:** [../../tech.md](../../tech/architecture/README.md)
**Requirements:** [product.md](product.md)
**Design:** [design.md](design.md)
**Plan:** [plan.md](plan.md)
**Research:** [research.md](research.md)

---

## Files

Delivered tree (2026-10-16). Planned files that do not exist yet are in § Designed, not built.

```
Cargo.toml                       # [workspace] members [".", "crates/shards-host", "apps/desktop/src-tauri"], default-members ["."]
src/domain/{tasks,notes,memories,scratch}.rs  # + delete_raw / forget_raw / clear_raw, set_body; notes::set_meta (additive)
src/storage/raw.rs               # + write_new (no-clobber atomic create)
src/cli/dashboard.rs             # snapshot() reused by host_dashboard
src/mcp/schema.rs                # shards_scratch_list description names the default scope
.github/workflows/ci.yml         # changes, spec, lint, test, test (macos), e2e, ci
crates/shards-host/
  Cargo.toml                     # shards (path), axum 0.8.9, tokio 1.53, tokio-stream, futures-util, toml 0.9, notify
  src/lib.rs                     # Host, CallError, adopt_configured_identity, VaultChange, interesting(), watch()
  src/members.rs                 # [core].me + [[members]] reader, guess_kind()
  src/tools.rs                   # HOST_TOOLS (16) and every host_* tool
  src/bin/shards-host.rs         # flags, Host/Origin/client/token guard, token file, SSE, /api/health
  tests/host_tools.rs            # 25 tests: every host tool, restore sandbox, project_update, scratch scopes
  tests/identity.rs              # the host acts as [core].me
apps/desktop/                    # pnpm package: dev | build | lint | test (+ @tauri-apps/cli: pnpm tauri)
  vite.config.ts                 # /api proxy to $SHARDS_HOST_URL, adds x-shards-token from the token file
  src/main.tsx src/App.tsx src/index.css
  src/app/{AppShell,Sidebar,CommandPalette,QuickAdd,QuickAddForm,DetailPane,ShortcutsDialog,routes,…}.tsx
  src/lib/transport.ts           # call(), onVaultChanged(): invoke | fetch + EventSource
  src/lib/api/{tasks,notes,memories,scratch,host,util}.ts   # the only place tool args are named
  src/lib/{query,hooks,router,hotkeys,dates,recur,patch,priority,status,color,safe-url,errors,types}.ts
  # planned (desktop-app/34–41): lib/{ui-contract,nav,view-options,motion.test}.ts, components/animate-ui/**, views/notes/tree.ts
  src/lib/quickadd/{parse,suggest}.ts (+ tests)
  src/components/{ui,shared,task,agent,memory,scratch,note}/
  src/views/{tasks,agents,memories,scratch,notes,settings}/
  src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json,icons/,src/{main.rs,lib.rs}}
scripts/demo-vault.sh            # demo vault + config through the shards CLI (--force, --empty)
```

---

## Contract / API

### Core seams (delivered state)

| Seam | Delivered | Not built |
|---|---|---|
| S0 operator identity | `shards_host::adopt_configured_identity` reads `[core].me` from the config file and sets `$SHARDS_AGENT` once at process start (host `main`, Tauri `run`) | `[core].me` in the core `Config`, `Config::operator()`, `config set core.me`; with no `me` the host inherits the shell's `$SHARDS_AGENT` |
| S1 dispatch with a given config | Core `Server::call_with` and principal-aware `call_in` with immutable `CallCtx` (private MCP, 2026-10-30) | Host adoption/caching: the host still builds `Server::new(config, vault)` and reloads config on every call |
| S2 body replace | `{tasks,notes,memories}::set_body(cfg, target, body)`: under the entity lock, keep frontmatter, bump `updated`, skip an identical body. Task bodies also take a baseline: `tasks::set_body_checked` / `host_task_set_body { expect_sha256 }` refuse a stale write with the `conflict` kind and keep the draft in `tasks/.conflicts/` | the baseline on note and memory bodies; replace-as-write for scratch |
| S3 remove returning content | `tasks::delete_raw`, `notes::delete_raw`, `memories::forget_raw`, `scratch::clear_raw` → `(id, path, content)` inside the entity lock | one generic `entity::remove_returning` |
| S4 restore | host-side `restore_target` + `storage::raw::write_new` (create only) | replace with `expected_sha256`, the `@<space>/` path form |
| S5 project meta | `notes::set_meta(cfg, target, &[(key, Option<Value>)])` (any non-core key; one locked atomic write); `host_project_update` validates `title`, `color`, `archived`, `order`, `sections`, `renames`; `host_projects` returns the note's `order` so the app can plan a drag, and `from_note` (false for an id only a task names), which keeps a row with no note out of a reorder plan | the baseline on note and memory bodies (S2) |
| S6 watch filter | — | shared `storage::watch`; the host keeps its own `interesting()` copy |
| S7 agent signalling | the app reads `needs-input`/`awaiting-input` and `error`/`agent-error`/`failed` labels (`src/lib/status.ts`) | the text in `mcp::instructions` and SKILL.md, and its `tests/bundle.rs` pin |

### Host library

```rust
// crates/shards-host/src/lib.rs
pub fn adopt_configured_identity(config: Option<&Path>) -> Option<String>; // sets $SHARDS_AGENT = [core].me
#[derive(Clone)] pub struct Host { /* Arc<Server>, config, vault */ }
#[derive(Serialize)] #[serde(tag = "kind", rename_all = "camelCase")]
pub enum CallError { Domain { message: String }, Unknown { message: String } } // message = envelope JSON text
impl Host {
    pub fn new(config: Option<PathBuf>, vault: Option<PathBuf>) -> Host;
    pub fn call(&self, tool: &str, args: &Json) -> Result<Json, CallError>;   // blocking; Ok = {value, list}
    pub fn config_path(&self) -> PathBuf;
    pub fn vault_root(&self) -> Option<PathBuf>;
    pub fn roots(&self) -> Vec<(String, PathBuf)>;                           // enabled spaces, deduplicated
}
#[derive(Serialize)] pub struct VaultChange { pub spaces: Vec<String>, pub paths: Vec<String> } // absolute paths
pub fn watch<F: Fn(VaultChange) + Send + 'static>(host: &Host, debounce: Duration, emit: F) -> notify::Result<Watcher>;
pub const HOST_TOOLS: [&str; 14];
```

### Transports

| Transport | Request | Success | Failure |
|---|---|---|---|
| Tauri | `invoke("shards_call", { tool, args })` | `{ value, list }` | rejects with `{ kind: "domain" \| "unknown", message }` |
| HTTP | `POST /api/call/{tool}`, body = args (no body = `{}`; a body needs `content-type: application/json`, else 415), headers `x-shards-client: 1`, `x-shards-token` | `200` `{ value, list }` | `422` `CallError`; `401` / `403` `{kind, message}` from the guard; `500` `{kind: "unknown"}` on a join error |
| Events (Tauri) | `listen("vault://changed")` | `VaultChange` | — |
| Events (HTTP) | `GET /api/events` with `x-shards-token` (added by the Vite proxy) | SSE `event: vault-changed`, `data: VaultChange`; axum default keep-alive; a lagging subscriber gets one all-spaces event | `401` / `403` |
| Health | `GET /api/health` (loopback `Host` only) | `200` text `ok` | `403` |

The frontend `CallError` parses the envelope out of `message`, so `kind` is the core kind
(`validation`, `not_found`, …) and `offline` is true for `kind: "network"` (fetch failed or the
proxy could not reach the host).

### Host tools (UI-only; never in any agent MCP `tools/list`)

Delivered exactly as root [tech.md](../../tech/architecture/README.md) § Host Tool Contract lists them (16 names: 15
tools plus the `host_memory_update_body` alias). `host_notes_browse` and `host_note_read` sit on
two core reads, `notes::browse(cfg) -> Vec<BrowseEntry>` and `notes::read_path(cfg, path) ->
Result<(BrowseEntry, String)>`, which reuse the notes walk; the read resolves only paths the walk
yields, so the walk is the sandbox. Arguments use `id` for tasks, notes and memories,
and `name, agent?` for scratch. `shards_*` tools keep their schema names: `shards_task_get` and
`shards_note_get` take `id`; `shards_memory_get`, `shards_note_update|append|claim|release` and
`shards_memory_update|append` take `target`; the other task verbs take `task_id`; scratch verbs
take `name` and an optional `agent`.

### `shards_*` tools the app uses

| Screen | Calls |
|---|---|
| Task views | `shards_task_list { status: "open,claimed", limit: 2000, … }`; project completed `{ status: "done,cancelled", project, since: "30d" }`; agents done `{ status: "done", since: "2d" }` |
| Detail | `shards_task_get { id }`; `shards_task_update { task_id, … }` (`""` clears a v2 field; `order` a number or `""`); `shards_task_append { task_id, text, … }`; `shards_task_block` / `shards_task_unblock`; `shards_task_new` for subtasks |
| Complete / reopen | `shards_task_finish { task_id, outcome? }` (`next_due` on recurring); reopen = `shards_task_update { task_id, status: "open" }` |
| Delegation | `shards_task_claim { task_id, claimer? }`; `shards_task_release { task_id, owner }` |
| Notes | `shards_note_list { limit: 500 }`, `shards_note_get { id }`, `shards_note_new`, `shards_note_update|append|claim|release { target }`, `shards_note_adopt { paths }` |
| Memories | `shards_memory_list { limit: 500 }`, `shards_memory_get { target }`, `shards_memory_new`, `shards_memory_update|append { target }`, `shards_memory_recall { query, limit: 30 }`, `shards_asset_*` |
| Scratch | `shards_scratch_list { all_agents: true }`, `shards_scratch_get { name, agent }`, `shards_scratch_set`, `shards_scratch_append` |
| Search, agents | `shards_search { query, limit: 50, … }`; `shards_recent_activity { limit: 50 \| 300, since? }`; `shards_session_start`; `shards_build_context`, `shards_graph`, `shards_project` |
| Projects | `host_projects`, `host_project_update` (feature-probed with `{}`); fallback derives projects from task `project` ids and `note_type: project` notes when the host lacks the tool |

The app does not send `expected_due` on finish yet, and it never retries a failed finish (it
retries only `offline` errors, twice).

---

## Implementation Detail (delivered)

### Host

1. **Identity.** `adopt_configured_identity` runs before any thread exists and sets
   `$SHARDS_AGENT` to `[core].me`. The binary logs `shards-host acting as <me> ([core].me)` or
   that it acts as the agent identity.
2. **Dispatch.** `Host::call` sends `host_*` to `tools::call` and everything else to
   `Server::call`; both return `(value, list)`, wrapped as `{value, list}`. Errors become
   `CallError::Domain { message: mcp::tool_error(&e) }`.
3. **Blocking.** Transports run `Host::call` on `spawn_blocking`
   (`tauri::async_runtime` / `tokio::task`). The core keeps no async runtime.
4. **No limit injection.** The app passes its own `limit` (task lists 2000, notes, memories and
   assets 500, search 50).

### Undo (delivered, client-side)

- Deletes (`host_task_delete`, `host_note_delete`, `host_memory_forget`, `host_scratch_clear`)
  return the raw bytes; the undo calls `host_restore { path, content }` (create only, so a path
  someone re-created since is refused with a `validation` error).
- Field edits keep the old values in the mutation and undo by sending them back through
  `shards_task_update` (`""` for fields that were unset, `src/lib/patch.ts`). A recurring finish
  undoes with `{ status: "open", due: <old>, deadline: <old> }`; a one-off finish undoes with
  reopen.
- One undo slot (`src/lib/query.ts`): the toast's Undo button or ⌘Z within 30 s; a used entry
  cannot run twice; every undo invalidates all queries. Undo is not hash-guarded: it overwrites
  any write made since.

### Watcher

- `shards_host::watch`: `notify-debouncer-full` at 150 ms, recursive. The host creates nothing:
  it watches roots that exist and covers each missing root through its nearest existing ancestor.
  Descendant watch targets are deduplicated, and emitted paths must sit inside a configured space
  root.
- Filter (`interesting`): create/modify/remove only, no directories, no dot component below the
  deepest matching root, so `.locks/` and `.shards/` never fire.
- One `VaultChange` per tick: absolute paths, deduplicated, each mapped to the space whose root
  prefixes it. Observer only: never takes the `shards watch` lock, never reconciles.
- A vault switch (`host_pick_vault`) rebinds the desktop bridge and emits an all-spaces event.

### HTTP binary

```
shards-host [--port <PORT>] [--config <PATH>] [--vault <PATH>]
shards-host 127.0.0.1:<PORT>        # legacy form, port only
```

- Port: `--port` > `$SHARDS_HOST_PORT` > 7878. Always binds `127.0.0.1`; a non-loopback legacy
  address is refused at parse time.
- Config and vault: `--config` > `$SHARDS_CONFIG_PATH` > default; `--vault` > `$SHARDS_VAULT` >
  `[core].vault_path`.
- Token: written after the bind succeeds (a second host that failed to bind never replaces the
  running host's token), 0600, to `$SHARDS_HOST_TOKEN_FILE` or `~/.shards/run/host-<port>.token`.
- Guard order: `Host` → `Origin` → `x-shards-client` (calls) → `x-shards-token` (calls, events).
  Rules in root [tech.md](../../tech/architecture/README.md) § Security Model.
- No static file serving: browser mode is always Vite + proxy.

### Vite proxy (browser mode)

`vite.config.ts` proxies `/api` to `$SHARDS_HOST_URL` (default `http://127.0.0.1:7878`), reads the
token file for that port (or `$SHARDS_HOST_TOKEN_FILE`) on every request and sets
`x-shards-token`. For SSE it flushes headers at once and destroys the downstream stream when the
upstream closes, so the browser sees the host go away. Dev server port 5173, `strictPort`.
Override it with `pnpm -C apps/desktop dev --port N --strictPort`, with no `--`: pnpm passes
`-- --port N` through to `vite` as positional text, and Vite then binds 5173 anyway (seen
2026-10-16: `vite -- --port 5293 --strictPort` → `Local: http://localhost:5173/`).

### Tauri shell

- `tauri ~2.12`; plugins: `single-instance` (registered first; a second launch focuses `main`),
  `window-state`, `dialog`, `opener`. No `plugin-fs`, no global shortcut, no tray.
- Commands (each granted in `capabilities/default.json`): `shards_call(tool, args)` (async + `spawn_blocking`; `SHARDS_DESKTOP_TRACE=1` logs one
  stderr line per call), `shards_open(path, with)` (R41: `with` = `obsidian` →
  `obsidian://open?path=<percent-encoded absolute path>`, `default` → `open_path`, `reveal` →
  `reveal_item_in_dir`, all through the opener plugin's Rust API after the path is canonicalised
  and checked against the host's space roots),
  `shards_set_unsaved`, `shards_setup_status` and `shards_setup` (first run: write the first
  config, never over an existing file), `shards_pick_folder` (system folder dialog) and
  `host_pick_vault` ("Change folder…": writes `core.vault_path`, rebinds, restores the old file
  if the rebind fails). It refuses when the config links the vault to something outside the
  folder (sync, Todoist, `[search].collection`, or a space outside the vault) or `$SHARDS_VAULT`
  is set.
- Startup: `$SHARDS_CONFIG_PATH`; vault = `$SHARDS_VAULT`, else the config. The app no longer
  reads or writes `desktop.json`.
- Capability `capabilities/default.json` and CSP: root [tech.md](../../tech/architecture/README.md) § Security Model.
- `tauri.conf.json`: identifier `app.shards.desktop`; window `main` 1280×820, min 760×520,
  `titleBarStyle: "Overlay"`, `hiddenTitle`, traffic lights at (16, 20); devUrl
  `http://localhost:5173`; `beforeDevCommand: pnpm dev`; bundle target `app` only, unsigned,
  `minimumSystemVersion: "13.3"`.

### Frontend data layer

- **Transport** (`lib/transport.ts`): `call<T>(tool, args): Promise<T>` returns `value`.
  `onVaultChanged(cb, onState)`: Tauri `listen`; browser `EventSource('/api/events')` with a
  watchdog that probes `/api/health` every 10 s while the stream looks open, and reconnect backoff
  1, 2, 4, 8, 15 s; states `connecting | live | offline`.
- **Query client** (`lib/query.ts`): `staleTime` 30 s, `refetchOnWindowFocus: false`, retry only
  offline errors (max 2). Keys: `tasks`, `notes`, `memories`, `scratch`, `assets`, `search`,
  `activity`, `host/{status,members,projects,dashboard,caps}`.
- **Invalidation map** on `VaultChange` (coalesced): tasks → tasks, host projects, members,
  status, search, activity; notes → notes, host projects, status, search, activity; memories →
  memories, host members, status, search, activity; scratch → scratch, host members, status,
  activity; assets → assets, host status, search; an empty or unknown space list → everything; an
  SSE reconnect after the first open → everything.
- **Optimistic updates** for complete, reopen, priority, schedule, section/order moves:
  `patchTaskCaches` patches every cached list and detail; `onError` restores the snapshot.
- **Routing** (`lib/router.ts`): a hand-written hash router. Routes: `#/inbox`, `#/today` (default),
  `#/upcoming`, `#/project/:id`, `#/label/:name`, `#/search`, `#/agents/:id?`, `#/memories/:id?`,
  `#/scratch/:agent?/:name?`, `#/notes/:id?`, `#/settings`. Views are lazy chunks preloaded on
  sidebar hover.
- **Per-device prefs** in `localStorage` (theme, sidebar, layouts), every access in try/catch.
  Project sections live in the project note (`host_project_update`), not in browser storage.

### Keyboard (delivered, `lib/hotkeys.ts` registry; `?` lists every described shortcut)

| Group | Keys |
|---|---|
| General | `⌘K` command menu · `?` shortcuts · `⌘Z` undo last action · `[` toggle sidebar · `Esc` close detail |
| Navigation | `g i` Inbox · `g t` Today · `g u` Upcoming · `g a` Agents · `g m` Memories · `g s` Scratchpads · `g n` Notes · `g ,` Settings · `/` Search |
| Tasks | `q` quick add · `j`/`k` or arrows move · `Enter` open · `e`/`x` complete (reopen when done) · `1`–`4` priority · `t` today · `Shift+T` tomorrow · `r` rename · `⌘⌫`/`⌘Del` delete |
| Tasks (designed, R36) | `x` or `⌘`-click toggles selection · Shift-click range · `Shift+↓`/`Shift+↑` extend · `Esc` clears. Delivered `x` completes, against the root map; desktop-app/27 moves `x` to selection and keeps `e` for complete |
| Notes | `j`/`k` · `n` new · `f` filter · `e` edit · `a` append |
| Memories | `j`/`k` · `n` new · `f` filter · `r` recall playground · `e` edit body · `Shift+S` supersede · `⌘⌫` forget · `Esc` back |
| Scratchpads | `j`/`k` · `n` new · `e` edit · `v` raw / rendered · `a` leave a note for the agent · `Esc` back |

Plain keys never fire while typing; `mod+…` combos do. Sequences time out after 1 s.

---

## Designed, not built

Kept as the target design; each item is a row in [plan.md](plan.md) § Spec vs Implementation.

- **Undo tokens.** `Host::call_undoable` returns `Undo { tool, args, label }`; edits restore the
  exact pre-image through `host_restore { rel_path, content, id, expected_sha256 }` (replace when
  the current file hash matches, else `conflict`; a moved copy unlinked by `(dev, ino)` CAS);
  creates undo through the matching delete; `task_block`/`unblock` undo through the edges the call
  changed; calls that write `blocks`/`blocked_by` mirrors return no undo. Undo stack of 50.
- **Body preconditions for task bodies (built 2026-11-23).** `host_task_set_body { id, body,
  expect_sha256? }`; a stale baseline → the `conflict` kind (exit 4; over HTTP a `422` `CallError`
  like every domain failure, no kind-to-status map yet) naming `updated` and
  holder, with the refused draft kept under `tasks/.conflicts/`; identical body → no write. The
  desktop autosave sends the `body_sha256` it read and shows Reload / Overwrite on conflict.
  Still designed, not built: the same precondition on `host_note_set_body` and
  `host_memory_set_body`, and body replace for scratch.
- **Operator dispatch.** `Server::call_with(cfg.with_agent(operator), …)` with a cached
  `Arc<Config>` reloaded on config events; `$SHARDS_AGENT` ignored by construction.
- **More host tools.** `host_config_set { key: core.me | core.vault_path, value }`,
  `host_memory_list { …, all_scopes }`, `host_memory_recall_as { agent, … }`.
- **HTTP.** Kind → status map (root [tech-core.md](../../tech/core/README.md) § Error kind registry),
  `Retry-After` on `lock_conflict`, `--static DIR`, `{ok, version, vault}` health, a `catch_unwind`
  panic guard.
- **Events.** Vault-relative paths, `seq`, `config: true` on a config file change, watching the
  nearest existing ancestor instead of creating space folders.
- **Shell.** `global-shortcut` (`CmdOrCtrl+Shift+Space` quick add), a `quickadd` window and its
  capability, `dmg` bundle (app-polish).
- **Frontend.** Hash-guarded editors, change flash on external edits, ≥ 60-phrase quick-add corpus
  with a 95 % gate, token disable and `\` escape in quick add, list virtualisation for 5k rows.
- **Delete to the OS Trash (R25, D6 amended 2026-10-16; built 2026-11-23).** All four host
  deleters read the raw bytes under the entity lock as today, then move the file to the platform
  Trash through `storage::trash` — the same helper the core and CLI use, so the core now trashes
  too and no delete verb unlinks. Linux writes the XDG `files/` + `info/` pair, so a file manager
  can put the item back; macOS moves it into `~/.Trash`, where the Finder shows it. No `trash`
  crate is linked: a move is a rename, or a copy plus remove across filesystems. When the
  platform Trash cannot be reached the file moves to `<vault>/.shards/trash/<its old path>`
  instead, and `SHARDS_TRASH=off` refuses the delete rather than unlinking. The response keeps
  `{id, path, content}` and adds `trash: {path, system}`, so in-session undo still goes through
  `host_restore` (create-only) while the app can say where the file went.
- **Completed log (R34).** One query `shards_task_list { status: "done", since: "30d", limit:
  2000 }` plus the loaded active set filtered client-side on `completed` (recurring tasks stay
  `open`); grouped by local day. Reopen sends `shards_task_update { status: "open" }`.
- **Archived projects (R35, built 2026-12-05).** The exclusion is one boundary, not a filter per
  projection: `workingSetOf(tasks, projects, view)` with `archivePolicyFor(view)` in
  `apps/desktop/src/lib/archive.ts`, bound once as `useWorkingSet(view)` in `lib/hooks.ts`, hands
  every view and every count that badges it its rows. The policy is per `ViewId`: `today`,
  `upcoming`, `waiting` and `label:*` drop an archived project's rows; `inbox`, `project:*` and
  `view:*` keep them, because the operator selected that project — possibly from the archived
  list — or saved that query. Search, Completed and the palette task jump are routes, not views:
  they read the raw pool on purpose. The picker rule is separate and stays in `selectableProjects`
  ("may this be chosen?", not "is it in the working set?"). No component may re-derive the rule
  (`archivedProjectIds` and `inArchivedProject` are module-private, and the pure builders take no
  archived parameter). A new view id records its policy in `ARCHIVE_POLICY`, in the § 4 table of
  `docs/design/archive-working-set.md`, and in `EXPECTED_IDS`; `lib/archive.test.ts` walks every
  `VIEW_IDS` entry and `VIEW_ID_PREFIXES` family and names those three places when one is missing.
- **Bulk actions (R36).** A selection set in the list store; each action maps to N single-entity
  calls through `lib/api/*` with bounded concurrency (4); the undo entry holds N inverse calls
  and reverses only the calls that succeeded.
- **Waiting on me (R39).** A pure `waitingOnMe(activeSet, operator)` in `src/lib/status.ts`
  that applies the R16 rule directly, not the delivered `sessionState` (which also returns
  `awaiting` for a claimed task blocked by another agent): a `needs-input` or `agent-error`
  label, or an open blocker assigned to a human member, plus any open task with an open blocker
  assigned to the operator. Wait start = the newest body stamp whose author is not the operator,
  else `updated`. Unit-tested.
- **Reminders (R40).** In-window only. A pure scheduler (`src/lib/reminders.ts`) is mounted by
  `src/app/Reminders.tsx` on the shared minute clock (`lib/now.ts`), so it starts no timer of its
  own and needs no host tick or tool. Each due occurrence raises one `sonner` toast with the task
  title and its project; the toast's "Open" action brings the task up. The minute tick bounds the
  lateness under 60 s. An occurrence is keyed `id + due`, so it fires once and a reschedule or the
  next recurrence re-arms; dismissing the toast, or completing, cancelling, deleting or
  rescheduling the task, clears it. **Timezone:** `due` is floating local time (`YYYY-MM-DDTHH:MM`;
  `lib/dates.ts` `parseDue` builds the Date from local fields, never through UTC), so the
  comparison is the viewer's local wall clock; an offset-suffixed or `Z` value is absolute, honoured
  as that instant and still shown in local time. **Window closed:** the baseline is the window's
  open time, so a due time that passed while the app was closed raises nothing on reopen (Today's
  Overdue group covers it); only times after launch fire. OS notification permission, tray and
  delivery while the window is closed are app-polish (AP1).
- **Locale (R38).** `Intl.Locale(...).weekInfo` (fallback Monday) and `Intl.DateTimeFormat`
  `hourCycle` for defaults; overrides in per-device prefs; date-fns `weekStartsOn` and the
  chrono-node locale (`en` month-first, `en-GB` day-first) follow them.
- **Accessibility (R37).** The `a11y` script uses `@axe-core/playwright` with fixture data to scan
  Tasks list, Tasks board, Tasks table (`tasks-table`, a seeded table layout on a project),
  saved-view Table (`tasks-view-table`, a seeded saved view in the table layout), Memories and the
  command palette in light and dark themes. CI fails on any serious or critical violation. The
  200 % zoom check keeps the wide Table scroller on its allowlist attribute.

## Planned: notes trees, sidebar sections, view options, monochrome (desktop-app/34–41)

Added 2026-10-16, approved by the owner 2026-10-16. Frontend only: no new `host_*` tool, no new config
key, no new task field. Every write goes through the existing `shards_task_update`,
`shards_task_cancel` and `usePatchMany` paths with undo.

**Shared contract file first.** `apps/desktop/src/lib/ui-contract.ts` (desktop-app/34) is
written before the parallel tracks start (lesson 2026-10-16, "A contract written in parallel with its
implementation drifts"). It exports types and constants only, no React:

```ts
export type NavSectionId = "tasks" | "agents" | "library";
export const NAV_SECTIONS: readonly { id: NavSectionId; label: string; routes: readonly RouteName[] }[];
export function navRoutes(): RouteName[];          // titles, icons, hotkeys stay in app/routes.tsx
export type GroupBy = "default" | "none" | "due" | "priority" | "project" | "section" | "status" | "assignee" | "label";
export type SortBy = "manual" | "due" | "priority" | "title" | "created" | "updated";
export type Density = "comfortable" | "compact";
export interface TaskFilters { priority?: Priority[]; due?: DueBucket[]; labels?: string[]; assignees?: string[]; hasDeadline?: boolean; blocked?: boolean }
export interface ViewOptions { group: GroupBy; sort: SortBy; dir: "asc" | "desc"; density: Density; filters: TaskFilters }   // v1 shape, still parsed
export const DEFAULT_VIEW_OPTIONS: ViewOptions;    // group "default" = the view's delivered TaskGroupSpec
export type ViewId = "inbox" | "today" | "upcoming" | "waiting" | `project:${string}` | `label:${string}` | `view:${string}`;
export interface ViewStateV2 { v: 2; layout: "list" | "table" | "board"; grouping: GroupBy[]; sorting: { by: SortBy; dir: "asc" | "desc" }[]; query: string; density: Density; columns: { visibility; order; sizing; pinned? } }
export function viewOptionsKey(view: ViewId): string;   // "shards.view." + view
export interface TreeNode { key: string; name: string; count: number; children: TreeNode[] }
export const PREF_KEYS: { sidebarOpen; navMore; notesTree };   // shards.sidebar.open, shards.sidebar.more, shards.notes.tree
```

**Track ownership** (no file is owned by two tracks):

| Track | Units | Owns |
|---|---|---|
| Contract | 34 | `lib/ui-contract.ts` |
| Redesign foundation | 35 | `src/index.css`, `components.json`, `components/animate-ui/**`, `components/ui/{dialog,sheet,tooltip,dropdown-menu,popover,alert-dialog,switch,toggle-group}.tsx` re-exports, `lib/color.ts`, `components/memory/badges.tsx`, `App.tsx` (`MotionConfig`), `lib/motion.test.ts` |
| Sidebar | 36 | `app/Sidebar.tsx`, `app/AppShell.tsx` (nav + sidebar cookie only), `app/CommandPalette.tsx` (nav list only), `lib/nav.ts` (+ test) |
| Notes trees | 37 | `views/notes/**` (`NotesView.tsx`, `tree.ts` + test, `NotesTree.tsx`, `filter.ts`) |
| Task view options | 38–40 | `views/tasks/**`, `components/task/{TaskList,TaskBoard,TaskRow,DisplayMenu,FilterMenu,FilterChips}.tsx`, `lib/view-options.ts` (+ test), `components/task/hooks.ts` |
| Redesign sweep | 41 | every remaining file with a raw `oklch()`, `entityColor` avatar fill or `primary`-as-accent class |

**New dependencies** (exact versions pinned at install, recorded in `package.json` and AGENTS.md
§ 3): `motion` and `react-use-measure` 2.1.7 (both pulled by animate-ui items; the latter by `sliding-number`), `@tanstack/react-virtual` 3.x (notes list; task
lists keep dnd-kit and stay unvirtualised until desktop-app/21; virtualisation is out of scope for
task-table-views), `@tanstack/react-table` 8.21.3 (task views; exact pin). animate-ui items install with
`pnpm dlx shadcn@latest add @animate-ui/<item>` from `apps/desktop` (registry already in the
shadcn index); the CLI's overwrite prompts for existing `components/ui/*` are answered No, never
`--overwrite`. Two items need a type-only import fix under `verbatimModuleSyntax`.

**Notes trees** (`views/notes/tree.ts`, pure): `buildFolderTree(rows)` splits `folder` on `/`;
`buildTagTree(rows)` splits each tag on `/`, counts a file once per node through a per-node
`Set` of paths; both sort children by name with `localeCompare(…, "en")` (lesson: locale-
independent comparison). Built once per browse result with `useMemo`; filtering is a pure
predicate over `{folder, tags}`. The list renders with `useVirtualizer` (fixed 52px rows,
overscan 8).

**View options** (`lib/view-options.ts`, pure): `applyViewOptions`, `filterTasks`, `groupTasks`,
`sortTasks`, `dropPlan` and `parseViewOptions` stay exported as adapters over the pure modules
below. Each view passes its delivered `TaskGroupSpec` as the default. Stable sorts only, ties
broken by manual order then id; null sorts last in both directions and title uses the shared
numeric collator. A drop between groups maps to a patch through the dimension's drop plan:
priority → `priority`, project → `project`, section → `section`, assignee → `owner`, due bucket →
`due` (today, tomorrow, next Monday, none), status → the `statusDrop` actions; label → refuse.
Persisted with `usePersistentState(viewOptionsKey(view))`; invalid stored JSON falls back to the
default.

## Task table views (task-table-views)

Amended 2026-11-29, owner-approved. Frontend only, inside `apps/desktop`: no `host_*` tool, no
config key, no task field, no vault write. Durable notes:
[engine decision](../../decisions/task-views-engine.md), [view state](../../concepts/view-state-v2.md),
[rules](../../tech/task-view-rules.md).

- **Engine seam.** `components/task/useTaskTable.ts` wraps a fully controlled `useReactTable` over
  the rows of the pure pipeline (`runPipeline`) with `manualFiltering`, `manualSorting`,
  `manualGrouping` and `manualExpanding`. TanStack Table owns the column and header model, sort
  state and header handlers (Shift adds a key), visibility, order, sizing, pinning and row
  identity; the pipeline owns filter, grouping, subtask trees, sort and collapse, because
  built-in grouping cannot express empty drop-target groups, label-duplicated tasks
  (`${taskId}@${groupKey}`) or subtask trees built after filtering. Every controlled slice derives
  from the view state on each render.
- **Pure modules** (no React): `lib/task-dimensions.ts` (dimensions, `DropPlan`, `mergeDrops`),
  `lib/task-columns.ts` (column specs, sort keys, collator), `lib/task-query.ts` (lexer, parser,
  evaluator, printer, suggester, `chipsToQuery`, `queryToChips`, `filtersToQuery`),
  `lib/task-pipeline.ts` (pipeline, `flattenVisible`, `rowPlaces`, `containers`),
  `lib/view-state.ts` (state, migration), `lib/saved-views.ts` (saved views store, JSON
  import and export), `lib/collapse.ts` and
  `components/task/group-def.ts` (`GroupDef`, with `TaskGroupSpec = GroupDef & GroupDecor`).
- **View state.** `ViewStateV2` keeps the key `shards.view.<ViewId>`; `ViewId` gains
  `view:<savedId>`. A v1 value upgrades field by field on read, an invalid field resets alone,
  `section` is valid only in project views and v1 `filters` migrate into `query`. Legacy
  `group`, `sort` and `dir` are dual-written for one release. Saved views live under
  `shards.views` as `{v:1, order, views}` with `{id, name, state}` entries; an unknown version
  falls back to empty. State is keyed by `ViewId` and re-read synchronously on navigation, so
  project A to B never leaks sizing or visibility.
- **Board layout key.** `shards.project.<id>.layout` seeds `layout` on first read: a legacy board
  value always seeds grouping level 0 (`board-section` becomes `section`, `board-status` becomes
  `status`). A stored v1 grouping that is not default or none is kept as the following levels
  (each once, at most three, for example `[status, label]`); a legacy `list` value changes
  nothing. The key is dual-written for one release, left untouched when level 0 is another
  dimension, and stays readable for the a11y suite. The Board is a projection of the same row model: columns are grouping
  level 0, section drops write `{section}` plus `planReorder`, status drops run `statusDrop`.
  Filters and sort apply to the cards. A label level is refused as a column dimension (a task may
  carry several labels), and `boardCaption` in `board-model.ts` tells the operator which
  dimension the columns use instead and that levels beyond 0 apply to List and Table only.
  A layout switch beside the View button offers List, Table and Board on Inbox, Today, Project, Label and saved views.
  Upcoming, Waiting, Search and Completed stay List only. The first grouping level in View
  controls project board columns. The Filter menu offers Save as view, including on an empty query.
- **Drops in nested List levels.** A drop whose merged plan changes status is refused with
  "Use the board to change status"; the board owns status moves.
- **Saved views UI.** `components/views/` holds the dialogs (new, rename, edit query, delete,
  manage with JSON export and import), `ViewMenu` (Move up and Move down, no drag reorder) and the
  `SavedViewPage` route `view:<id>`. The sidebar lists them after the projects with a count and a modified
  dot, and the `g v` chord opens the first view (the manager when none exist). The palette adds
  "Go to view" and "Save current view".
- **Query matching.** Label, project and assignee names in a query and in filter chips match
  case-insensitively; `me` is the configured acting human. Saved-view scope bakes the project id
  (`#<id>`), and assignee and held-by references are written as ids when a display name is
  ambiguous; the suggester, chips, filter menu and evaluator share one member resolver
  (`memberDirectory`). Stored view state is read only through the shared `lib/view-storage.ts`
  adapter.
- **Task-surface tokens.** `styles/flint.css` defines `--task-row-h` (48px comfortable),
  `--task-row-h-compact` (36px), `--task-gutter`, `--task-row-inset`, `--task-cell-px`,
  `--task-head-h`, `--task-gh1-h`, `--task-gh2-h`, `--task-query-h` and `--task-popover-pad`;
  values are in [design tokens](../../tech/design-system/design-tokens.md). Focus rows use
  `max(48px, var(--task-row-h))`.
- **Selection.** `components/task/selection.ts` gains `setVisibleOrder` and `registerTasks`; the
  DOM walk over `[data-task-row]` stays as the fallback (Waiting renders its own rows). The Table
  puts `data-task-row` on `<tr>`.
- **Focus.** `canFocus(route, layout)` is true only for the List layout on Inbox, Today,
  Upcoming, project and label routes; Board, Table and saved views are never eligible.
  `TaskView` takes the layout as a prop (default Board when `wide`, else List).
- **Performance.** Rows stay unvirtualised (desktop-app/21 owns that). The 2,000-task timing pin
  stays at most 8 ms for the pure pipeline; row-creation cost at 2k and 5k is measured in the
  engine spike and escalated to the owner if it breaks the first-render budget.

**Reduced motion guard.** `App.tsx` wraps the tree in `<MotionConfig reducedMotion="user">`. The
animate-ui dialog, alert-dialog, sheet and tabs files are patched to drop `filter: blur` and 3D
`transform` under `useReducedMotion()`. `lib/motion.test.ts` (node env) reads every file under
`components/animate-ui/**` and fails on every `filter:`, `rotateX`/`rotateY` or `layoutId` use
that does not sit under a ternary on a `useReducedMotion()` variable (per use, not per file), so a
re-install that drops one patch turns CI red. Only the vendored files the app imports are kept
(unused `components/**` wrappers and the floating-ui tooltip are deleted).

## Implementation Detail (pure helpers)

### Session state and activity (pure, unit-tested)

- Delivered `sessionState(task, kindOf?)` (`src/lib/status.ts`) →
  `done | error | awaiting | working | queued | idle`, first match:
  1. status `done` or `cancelled` → `done`
  2. a label in `error`, `agent-error`, `failed` → `error`
  3. a label in `needs-input`, `awaiting-input` → `awaiting`
  4. status `claimed`: an unready `blocked_by` → `awaiting`, else `working`
  5. open, unclaimed, and `kindOf(owner) === "agent"` → `queued`
  6. otherwise `idle`

  `kindOf` answers "is this identity an agent?" for the owner; the row and the detail both pass
  only what the host's member list confirms (`members.get(id)?.kind`), never the name heuristic,
  so a human-owned task cannot read "Queued" while that list is loading. A task queued for an
  agent therefore names that agent on the row and reads "Queued" in the detail, and `idle` stays the answer for a
  caller that holds no member map.
- The Agents board (`components/agent/agent-utils.ts`, `buildBoard`) also counts an open task as
  awaiting a human when an open blocker is owned or claimed by a human (`isAwaitingHuman`).
- Not built: the "blocked by an open task assigned to a human → Needs input" row of R16's table
  (the per-task helper would need the whole-task map in the row; `isAwaitingHuman` on the Agents
  board is per-identity and does see it), and the S7 agent text.
- Comments: the detail pane appends with `shards_task_append { task_id, text, section:
  "Comments", timestamp: true }` and parses stamped entries back out of the body
  (`components/task/model.ts`, `parseComments`).

### Manual order

`order` is a float (`components/task/model.ts`). Sort: `order` ascending (unset last), then
`created`. A drop between neighbours with a usable gap writes one midpoint; a missing neighbour
extends by `ORDER_STEP` (1024). When a gap falls to `MIN_GAP` (1e-6) or a neighbour has no
`order`, `planReorder` renumbers the group 1024, 2048, … and writes only the rows whose value
changes, one single-entity update each.

### Quick-add parser (`lib/quickadd`)

Delivered (`parse.ts`, 51 cases in `parse.test.ts`; autocomplete in `suggest.ts`):
`parseQuickAdd(input, { now?, known? }) -> ParsedTask` with `ParsedTask = { title, project,
section, labels[], priority, due, recur, recur_from, deadline, owner, tokens: Token[] }` and
`Token = { kind, start, end, text, value }`. `known` lists project titles, section names,
labels and member names per sigil. Passes run in this order; each consumed span is masked with
spaces so indices stay valid:

1. **Braces** `{…}` → chrono (`forwardDate`) → `deadline` (date only).
2. **Recurrence** `every` / `every!` (first match): `day|week|month|year`, `N days|weeks|…`,
   `other week|…`, `weekday|workday`, `weekend`, day lists (`mon, wed and fri`), `15th` /
   `1st of the month`, `month on the 15th`. `every!` → `recur_from: "completion"`, else `"due"`.
3. **Sigils** at a token boundary, in order `#` project, `/` section, `@` label, `+` owner: a
   quoted name (`#"Q4 Planning"`), else the longest known name followed by a boundary, else one
   word (`\p{L}[\p{L}\p{N}_.-]*`). The value is the known spelling when one matched. An unknown
   name is still consumed; the form resolves it (`No project "…"` warning, unknown owner left
   unset).
4. **Priority** `p1`–`p4` (case-insensitive, standalone) → `urgent | high | normal | low`.
5. **Date**: chrono on the rest, first result whose day, weekday or hour is certain (a bare
   month name is ignored). A time → `YYYY-MM-DDTHH:MM`, else `YYYY-MM-DD`. With a recurrence and
   no certain day, the rule picks the day and chrono the time ("every mon at 9am"). With a
   recurrence and no date, `due` = the rule's first occurrence from today.
6. **Title** = the remaining text, whitespace collapsed.

The form shows the highlighted segments and a chip per field; context defaults (current project,
section, Today) fill only fields the input left unset. Not built: `warnings[]`, token disable,
`\` escape.

### Demo vault

`scripts/demo-vault.sh [--force] [--empty] [DIR]` (default `/tmp/shards-demo`) needs a built
`shards` (`target/debug` or `target/release`, or `$SHARDS_BIN`) and refuses a folder it did not
make. It runs `shards init` (owner `lennard`, collections `lennard, maya, claude-code,
flights-agent, ops-agent`, builtin search), appends `me = "lennard"` and five `[[members]]` rows,
then drives the CLI with per-actor `SHARDS_AGENT` so every file is canonical: projects, sections,
tasks relative to today (overdue, today, upcoming, recurring, deadlines, subtasks, blockers,
agent claims, done), memories, scratch pads for `claude-code`, `flights-agent` and `ops-agent`,
and notes. `--empty` stops after the config (the first-run onboarding state). It unsets
`SHARDS_*` and `MESH_*` identity variables first and prints the host and Vite commands.

---

## Performance Budget

Aligned with root [tech.md](../../tech/architecture/README.md) § Performance Budgets (5k-task fixture: 5,000 tasks,
60% done, 2,000 notes, from a scaled demo vault; `scripts/demo-vault.sh --scale` is not built).

| Path | Budget | Measured by |
|---|---|---|
| `Host::call` active-set `shards_task_list` | p95 ≤ 50 ms | release-mode timing test in `crates/shards-host/tests/`, 50 runs |
| `Host::call` `shards_task_get` / single-entity write | p95 ≤ 10 ms / ≤ 25 ms | same |
| External write → row updated | p95 ≤ 500 ms (150 ms debounce + FSEvents + refetch) | 50 CLI writes, event-to-render timestamps logged in browser mode |
| Launch → Today interactive | ≤ 1.5 s | release build, M-series Mac |
| 5k-row list | first render ≤ 100 ms after data; ≤ 80 rows mounted; filter change ≤ 50 ms | React Profiler in browser mode |
| Quick-add parse | < 2 ms per keystroke | vitest bench |
| Notes trees + filter, 1,000 files | build both trees ≤ 8 ms; filter ≤ 4 ms; ≤ 40 list rows mounted | `views/notes/tree.test.ts` timing pin (min of 10 runs, lesson 2026-09-26) + React Profiler |
| Group + sort + filter, 2,000 active tasks | ≤ 8 ms per change | `lib/view-options.test.ts` timing pin (min of 10) |
| animate-ui + motion | ≤ 50 KB gzip added to initial JS | `pnpm -C apps/desktop build` report before/after |
| Initial JS | ≤ 400 KB gzip; Markdown editor lazy-loaded | `pnpm -C apps/desktop build` report |
| Idle | < 1% CPU with the watcher running | Activity Monitor, 5 min |
| `shards` CLI cold start | unchanged; `shards` links no tokio, axum or tauri | `cargo test -p shards`; the CI guard on `cargo tree -p shards -e normal` |

---

## Testing

**Delivered (2026-10-16):**

- **Core** (`cargo test -p shards`, passed): the raw delete / set_body / set_meta seams are
  covered through the host suite; `set_meta` key preservation has a core test.
- **Host** (`cargo test -p shards-host`, passed): `tests/host_tools.rs` covers the
  `{value, list}` wrap, every delete returning exact bytes and restoring, restore refusing
  overwrite, escapes, symlinks and non-delete shapes, body replace, status/members/projects/
  dashboard shapes, `host_project_update` (probe, frontmatter writes, section order, renames,
  validate-before-write), the scratch list scopes, a missing config as a per-call error, and that
  agent MCP never dispatches a host tool; `tests/identity.rs` (1) the host acts as `[core].me`;
  binary unit tests (7) the arg parser, loopback Host/Origin rules, constant-time token compare,
  the guard matrix (401/403), the lagging-subscriber event and the 0600 symlink-safe token file;
  lib unit tests (3) members parsing and the kind heuristic.
- **Frontend** (`pnpm -C apps/desktop test`, 14 files, 148 tests): quick-add parse (51) and
  suggest, dates, color, task model (ordering, tree, comments), patch/undo inverses, project
  actions, onboarding, agent/memory/scratch helpers, wikilinks, safe Markdown, render reset.
- **CI** (`.github/workflows/ci.yml`, locally `task check`): `lint` (fmt, clippy, core dependency
  guard, `tsc`, oxlint), `test` (Rust under coverage with the 80 % core floor, Vitest), `test
  (macos)` (the workspace including `shards-desktop`), `e2e` (release binaries, desktop workflows,
  the axe-core scan, host health, 401 without the token and 200 with it).
- **Manual browser verification**: `scripts/demo-vault.sh`, `shards-host` and Vite on distinct
  ports, driven with the villain-layer browser tools.
- **Native smoke**: `pnpm -C apps/desktop tauri build --debug --bundles app`, then an 8 s launch
  with `SHARDS_DESKTOP_TRACE=1` showing `shards_call` lines and a re-run after an external CLI
  edit.

**Target, not built:** parity of every `shards_*` tool through `Host::call` vs
`Server::call_with`; undo round trips per tool family; watcher tests (one event per external
write, none for `.locks/`, no folder creation, `config: true`); kind → status map; SSE frame
delivery; release-mode timing budgets; a ≥ 60-phrase quick-add corpus with a 95 % gate; a
`session()` table that includes member kinds.

---

## Risks

| Risk | Mitigation |
|---|---|
| O(n²) readiness on `ready`/`blocked` lists at 5k tasks | The app never requests those filters; detail uses one `task_get`. The index-once fix sits in the core's task paths (task-model-v2/5) |
| `cargo add tauri` pulls the 3.0 alpha | `~2.12` pin; plugins pinned `2.x`; JS `@tauri-apps/api ~2.12.4` |
| Dropped FSEvents on iCloud or Dropbox vaults | SSE reconnect invalidates everything. Gap: `refetchOnWindowFocus` is off |
| Human and agent edit the same body | Task bodies: `expect_sha256` refusal, the `conflict` kind and the kept draft (landed 2026-11-23). Gap: note and memory bodies still last-write-wins |
| Undo overwrites a write made since | Gap: undo is not hash-guarded; delete undo is create-only, so it cannot clobber |
| `[workspace]` makes a bare `cargo test` build the desktop crate | `default-members = ["."]`; CI excludes `shards-desktop` from `check` and runs it in `desktop` |
| No agent sets `needs-input` or `agent-error`, so Awaiting input and Error rarely show | S7 text not built; the app also reads `awaiting-input`, `error`, `failed` |
| Other local processes reach the host | Loopback only, per-launch 0600 token, `Host`, `Origin` and client-header checks. Gap: any loopback `http` origin passes the `Origin` check, so a page on another localhost port could use the Vite proxy (which adds the token) |
| task-model-v2 argument names drift | `lib/api/*` is the single place that names arguments |
| Windows (POSIX locks) | Unsupported in this feature |
| animate-ui licence is MIT + Commons Clause ("do not sell or redistribute the components themselves in their original form"); Shards is under the Sustainable Use License (see LICENSE) and public | **Owner decision** at the plan gate: vendor animate-ui files (patched, with its notice kept in `components/animate-ui/LICENSE`), or depend on `motion` (MIT) only and write thin wrappers in its style |
| animate-ui ignores `prefers-reduced-motion`; upstream last commit 2025-12-31 | Root `MotionConfig`, patched files and the `lib/motion.test.ts` guard; files are vendored, so upstream silence does not block |
| Motion blur and 3D transforms are slow in WebKit (Tauri) | Patched out of dialog and sheet; budget row above |

---

## Open Questions

1. **Body precondition beyond task bodies.** Answered for tasks: `host_task_set_body { expect_sha256 }`
   refuses a stale write with `conflict` and keeps the draft, and the desktop autosave sends the
   `body_sha256` it read (task-model-v2/tech.md). Still open: note and memory bodies have no
   precondition — add the same baseline there before those editors are used on a vault agents
   write to.
2. **Origin allowlist.** The spec asked for the host's own origin plus the Vite dev origin; the
   code accepts any loopback `http` origin so parallel worktrees can each run Vite on their own
   port. Options: pass the allowed Vite origin to the host (`--allow-origin`), or keep it and rely
   on the token. Owner decision.

## Flint presentation slice (desktop-app/42–47)

**Status:** implemented 2026-10-28; final acceptance evidence is recorded in [verification](../../../design/flint-verification.md). The scope is frontend presentation and local state. The host,
core models, transport response shapes and 40-tool MCP table are unchanged. Reference bytes live
at `docs/design/shards-flint.html`; SHA-256: `c3c44683a282651da35195d2118c31e6f4f490b1fdeeb7bf3f1f7aec832f32da`.

### React and component quality

- Use the installed Vercel React best-practices skill for applicable client React guidance;
  retain TanStack Query and the current router rather than importing Next.js/server patterns.
- Compose shared typed components for repeated visual/interaction patterns. Reuse existing
  Radix/animate-ui primitives, semantic HTML, accessible labels and keyboard behavior.
- Keep static styling in Tailwind variants and shared token CSS. Do not copy the reference's
  inline style objects into JSX. Inline styles are restricted to genuine runtime values such
  as drag transforms, measured virtual positions or user-selected colors, with a local reason.
- Derive render values from props/query data. Effects synchronize external systems; they do
  not mirror derivable state. Use stable entity keys, preserve immutable query data and keep
  local editor state with its actual owner. Memoize only where the dependency/work warrants it.
- Review component boundaries, effect dependencies, repeated markup, accessibility, static
  inline styling and consumer behavior before the verify-to-ship gate.

### Visual correction pass (desktop-app/48)

- TaskRow reserves an in-flow action column in list mode; board-card actions keep their overlay
  composition. Metadata wraps within the remaining width. No transparent overlay is used to
  hide underlying task content. Verify actual hover and keyboard-focus rectangles and images.
- NotesTree composes existing Radix Tabs with a single visible tree per panel. NotesView
  persists `mode: folders | tags` alongside existing expansion and folder/tag preferences;
  missing mode derives from the current tag selection, and tab changes do not clear filters.
- The sidebar Highlight container owns the 10px tray gap. Nested groups have no extra
  horizontal inset, so project and label rows align with primary navigation.
- A repository-owned icon SVG generates native Tauri variants; the favicon uses its same
  facet geometry. Verify the generated ICNS/ICO/PNG assets and actual browser delivery.

### Appearance and assets

- Extend `app/theme.ts` and `app/ThemeControls.tsx` and `public/theme-boot.js` together. Keep `shards-theme` and its
  `system | light | dark` semantics. Add `shards-stone`, validated against exactly
  `flint | jade | moonstone | sandstone`; invalid/missing values resolve to Flint.
- New pure `lib/appearance.ts`: `Stone`, `STONES`, `parseStone(value: unknown): Stone`.
  Theme hooks expose the active stone and `setStone(stone: Stone)`. Bootstrap and runtime share
  the same allowlist contract, verified through boot-script execution tests.
- Port raw `--sh-*` values from root design into `index.css`; keep the existing Tailwind/shadcn
  aliases and map due, status and priority utilities onto the new semantics. Extend the existing
  contrast tests to resolve base + dark + stone overrides and actual occupied surfaces.
- Bundle Newsreader regular/medium/italic, Hanken Grotesk regular/medium/semibold and JetBrains
  Mono regular/medium WOFF2 under `public/fonts/`, with OFL notices. Use local `@font-face` and
  font-display swap. No remote font imports or dependency-version upgrade is required.
- Extract the three unique embedded WebP images into `src/assets/agents/` only during approved
  implementation. New `lib/identity.ts` supplies `agentArt(id: string): string | null` for
  `claude-code`, `flights-agent`, `ops-agent`, and `projectShape(id: string)` returning exactly
  `diamond | square | ring | triangle`. Use the current deterministic id hash or an explicit
  bytewise hash; never locale-dependent ordering. Unknown agents use the current bot fallback.
- Keep `ProjectDot`'s existing call signature as a compatibility wrapper for the new geometric
  mark; project color stays available in project metadata editing without tinting navigation.

### Shell, Focus and selection

- Focus keeps the task list and editor mounted; preserve query/event hooks, renderer registry
  and URL detail state. `DetailPane.tsx` currently changes the renderer's parent at 1100px, so
  local editor state alone cannot satisfy draft retention across a resize.
- New `app/detail-drafts.tsx` owns a `DetailDraftProvider` above both responsive detail branches,
  keyed by `kind:id`, and `useDetailDraftState<T>(fieldKey: string, initial: T)` returning the
  state/setter pair. Move the complete editable field state (draft, editing flag and source
  snapshot) above the adaptive wrappers; do not restore text alone into a non-editing field.
  `app/detail-draft-state.ts` contains the store/context/hooks; the TSX module exports only the provider. The controller also retains focused field, text selection and detail scroll. Clear it on
  explicit target change/close, not on a breakpoint or theme/Focus transition. Library readers
  use the same controller where their editable detail can remount.
- Snapshot interaction state before changing a responsive wrapper and restore it after mount.
  Suppress layout-induced blur saves; preserve ordinary user blur/save behavior. Track dirty
  source snapshots so external updates display a changed-on-disk warning without replacing
  drafts. `SourceConflictNotice` gives task and memory titles explicit keep/latest choices;
  ordinary blur sends no update after a conflicting rename or from an untouched editor. This UI indication does not add the still-missing host hash precondition.
- New `app/focus-mode.ts`: session-scoped `focusModeStore` with `use(): boolean`, `set(boolean)`
  and `toggle()`, plus `useEligible(): boolean` and
  `registerView(routeKey: string, allowed: boolean): () => void`. Registration tokens prevent
  an old view's cleanup from clearing a newer registration. `set(true)` and `toggle()` refuse
  entry without an eligible registered view; `set(false)` always works.
- New `canFocus(route: RouteName, layout: ViewLayout): boolean` allows the List layout on Inbox,
  Today, Upcoming, project and label. `TaskView` registers its current route and layout through
  a layout effect keyed by `route.path` and eligibility; each view passes its layout.
  Pass `route.path` as `routeKey`, not `route.name`: changing project or label ids is a new
  destination even when the React view stays mounted. Query-only filter/detail changes retain
  the same destination and do not exit Focus. Changing to a Board or Table layout immediately
  clears Focus. Changing route unregisters the old view and clears Focus without changing the
  saved sidebar preference. The shell and palette read this registered eligibility.
- Register `mod+\` in `TaskView`, with `allowInInput: false` and eligible-view enablement, not
  as an unconditional shell shortcut. Preserve the Notes tree's existing `mod+\`, `[`, and
  other sidebar shortcuts. Toolbar and palette use the same guarded store. Add explicit exit
  control and shortcut help; keep task selection, list DOM and editor state across mode changes.
- Docked navigation and detail widths start at 224px and 372px and are independently adjustable. The wide breakpoint stays
  1100px; below 768px detail occupies available width and sidebar uses its existing drawer.
  Focus controls must not enter the native drag region. Preserve Tauri capability/CSP settings.

### Contextual actions and source-backed data

- `TaskDetail.tsx` and `CommandPalette.tsx` consume existing `useTaskActions()`. Assignment calls
  `setOwner(task, member.id)` for an open unclaimed task. It never calls claim for the target.
- Resolve context from an open task detail, otherwise `useSelectedId()`, `visibleRowIds()` and `rowTask(id)`. The selected row must still
  be visible and registered; a populated task query must still contain it.
  Invalid, missing, terminal or stale context has no assignment results. Only configured/current
  members appear; do not invent an identity from query text. Claimed context exposes release
  rather than a multi-write release-and-assign transaction.
- Take back calls existing `release(task)` only when `task.owner === me` and another worker
  holds the claim. Reuse its pending/error behavior. No custom force-release mechanism.
- Agents reuse `buildBoard`, `isAwaitingHuman`, `sessionState`, existing memory/scratch hooks and
  current detail/comment navigation. Exact elapsed runtime and recall history are unavailable;
  do not synthesize them from `updated`. A needs-input item without a recorded question shows
  its task title and Open task. Reply focuses the existing comment field without auto-posting.
- New pure `lib/handoff-context.ts` computes action availability from a task and operator; it
  performs no writes. The palette and detail consume it to prevent drift.
- Handoff entries give cmdk explicit `hand`, `handoff`, `assign`, member-id and display-name
  search keywords. Supply a deterministic group-priority filter/order so query `hand` places
  eligible targets before task-title matches even after cmdk ranks items. Test the rendered
  command consumer, not a standalone duplicate of the search predicate.

### Verification and scope limits

Use the existing Vitest and accessibility harness; extend it for appearance/Focus interactions.
The harness is a fixture test, not proof of a live host connection: also run Yab against a seeded
demo host for writes, Undo, events and screenshots. Do not weaken accessibility baselines to
accept new violations. Capture Quiet/Focus and the six reference compositions in Flint dark and
light, every existing route at least once, all eight token combinations, 1280px/900px/720px
widths and the existing zoom harness. No live vault writes, deployment, commits or PRs are part
of this slice. Existing desktop core-seam and acceptance gaps retain their current owners.
