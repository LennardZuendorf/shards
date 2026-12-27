---
type: tech
applies: "**"
updated: 2026-12-27
---

# tech: Host Tool Contract (1/2)

## Host Tool Contract

Delivered contract (code: `crates/shards-host/src/{lib,tools}.rs`, `bin/shards-host.rs`; tests:
`crates/shards-host/tests/{host_tools,host_todoist,host_task_link}.rs`). Planned parts that are not built are listed at the end
of this section and in [plan.md](../../flows/delivery/README.md) § Spec vs Implementation.

`Host::call(tool, args) -> Result<Json, CallError>` (blocking; transports run it on a blocking
thread). Success is `{value, list}` on both transports: `value` is the core's raw result (an
object, or a bare array for list tools) and `list` says which. `shards_*` names go to
`mcp::tools::Server::call` unchanged (43 tools; v2 adds parameters, not tools; `shards_task_list` `all: true` lifts the `limit` cap and ignores `limit`, as `task list --all` does), except that `shards_task_list` and `shards_task_get` replies gain `source` and `sync_state` ([features/todoist-sync/tech.md](../../features/todoist-sync/tech.md)). `host_*` names go
to the UI-only table. Failure is `CallError`, serialised as `{kind: "domain", message}`, where
`message` is the core's JSON error envelope as a string (`kind`, `message`, `next_action`,
structured fields), or `{kind: "unknown", message}` for a host fault. Tauri: command
`shards_call(tool, args)` (async + `spawn_blocking`). HTTP: `POST /api/call/{tool}`, body = args.

`HOST_TOOLS` has 20 names: 19 tools plus one alias. Every tool is UI-only (pinned by
`agent_mcp_never_dispatches_a_host_tool`).

| Tool | Args → returns |
|---|---|
| `host_status` | `{}` → `{vault, config_path, me, version, spaces: {name: root\|null}, counts: {notes, tasks, memories, scratch, assets}, obsidian_vault}`. `obsidian_vault` = the nearest folder at or above the vault that holds a `.obsidian/` folder, else `null` |
| `host_notes_browse` | `{}` → list of `{path, abs_path, folder, title, id, tags, modified}` for **every** Markdown file in the notes space (the one walk: nested space roots, dot components, > 4 MiB and non-UTF-8 files skipped; the browser also skips `node_modules` folders), Shards notes and foreign files alike, newest `modified` first. `title` = frontmatter `title`, else the file stem; `id` = the Shards id or `null`; `folder` = notes-relative parent (`""` at the root); `modified` = RFC 3339 mtime |
| `host_note_read` | `{path}` (as `host_notes_browse` returns it) → the browse row plus `body` (frontmatter stripped). Only a file `host_notes_browse` would list resolves; anything else is `not_found`. Read-only |
| `host_members` | `{}` → list of `{id, kind: human\|agent, name, color, avatar?}` (`avatar` is a `data:` URL built from the member's optional PNG): `[[members]]` rows, then `me`, `[tasks].collections`, then every owner, claimer, memory author and scratch agent on disk (kind heuristic for undeclared ids) |
| `host_projects` | `{}` → list of `{id, title, slug, color, icon, sections, stored_sections, open_count, archived}`. Project notes first (by `order`, then title), then project ids only tasks reference. `sections` = the note's stored `sections:` order, then sections only tasks use; `stored_sections` = the stored part alone, so the app can pin a column order before writing |
| `host_project_update` | `{id, title?, color?, icon?, archived?, sections?, renames?}` → the `host_projects` row plus `renamed_tasks: [ids]`. `color` = `red orange yellow green teal sky blue violet pink gray` (+ `purple`, `grey`) or `#rgb`/`#rrggbb`/`#rrggbbaa`, stored lowercase, `""` removes; `icon` = one of the eight shard names (`whole scar split flake facet cluster edge chip`) stored in the project note frontmatter, `""` removes, any other value is a validation error on write and reads back as absent (the UI then falls back to the hash default); `archived: false` removes the key; `sections` trimmed, de-duplicated, no control characters, ≤ 120 chars, `[]` removes the key; `renames` `{old: new}` (`""` removes) rewrites `section` on every task of the project, done ones included, one atomic write per task, then one frontmatter write (`notes::set_meta`). Everything is validated before the first write. No `id` → validation error (the UI's feature probe) |
| `host_dashboard` | `{}` → `{agents, tasks: {ready, blocked, claimed}, activity, health}` from the dashboard `DashFrame` |
| `host_task_delete`, `host_note_delete`, `host_memory_forget` | `{id}` → `{id, path, content, trash: {path, system}}`. The bytes are read inside the entity lock, then the file is **moved** to the platform Trash (`storage::trash`), never unlinked; a failed move refuses the delete and leaves the file. `trash.system` is `false` when the file went to `<vault>/.shards/trash/` |
| `host_scratch_clear` | `{name, agent?}` (agent defaults to the acting identity) → `{id, path, content, trash: {path, system}, agent}`, moved rather than unlinked like the three above |
| `host_restore` | `{path, content}` → `{path}`. Create only, never overwrite. `path` must resolve inside an enabled space root, without `..`, no dot component, `.md`, and in a shape a delete returns (task `open\|done/<t-id>.md` with matching frontmatter id; `m-` memory; `n-` note; `<agent>/<name>.md` scratch; never an asset) |
| `host_task_set_body` | `{id, body, expect_sha256?}` → `{id, updated, body_sha256}`. Replaces the task description, keeps frontmatter, bumps `updated`. With `expect_sha256` (the `body_sha256` the caller last read) a stale description is refused with the `conflict` kind and the draft kept under `tasks/.conflicts/`; absent, it overwrites. The reply's `body_sha256` is the next checked write's baseline |
| `host_note_set_body`, `host_memory_set_body` | `{id, body, expect_sha256?}` → `{id, updated, body_sha256}`. Replaces the body, keeps frontmatter, bumps `updated`, with the baseline rule of `host_task_set_body` (the draft is kept under that space's `.conflicts/`). `host_memory_update_body` is an alias of `host_memory_set_body` (the DECISIONS spelling) |
| `host_todoist_status` | `{}` → the sync status file (`state` idle\|running\|error\|no_token\|off, `last_started`, `last_ok`, `last_error`, `consecutive_failures`, `next_due`, `last_report {pulled, pushed, conflicts, failed}`, `source` watch\|cli\|host; absent fields `null`) plus `token {present, source}` (source env\|keychain\|file\|dotenv\|none) and `config {configured, interval_secs, background, allow_list}`. A `running` state with no live lock reads as `error`; a corrupt status file reads as `error` with the fault in `last_error`. Never the token. Writes nothing |
| `host_todoist_token_set` | `{token}` → `{present, source}`. Stores through the core `SecretStore` (keychain, else the 0600 file), trims, refuses empty, control-character and over-long values with `validation`, echoes nothing. Works without a `[todoist]` section |
| `host_todoist_token_clear` | `{}` → `{present, source}` of what is left (an env or `.env` token outlives a clear). Idempotent |
| `host_todoist_sync` | `{}` → `{busy: false, report: {pulled, pushed, conflicts, failed}}` after one blocking non-dry sync (`source = host`, lock and status as the CLI), or `{busy: true, report: null}` when another sync holds the lock. No token → error kind `todoist_no_token`; no `[todoist]` section → `todoist_not_configured`; any other failure is `validation` text that never holds the token |

`path` is vault-relative, or absolute when the space root sits outside the vault.

**Envelope** = core envelope ([tech-core.md](../core/README.md) § Error kind registry). An unknown
tool is `validation`. Over HTTP every `CallError` is status 422; the guard answers 401
`unauthorized` and 403 `forbidden` with `{kind, message}`.

**Events in the current host.** One watcher (`shards_host::watch`, 150 ms debounce, observer only: no lock, no
reconcile) emits `{spaces: [..], paths: [..]}` with **absolute** paths. It skips non
create/modify/remove events, directories and any dot component below a root. Tauri: event
`vault://changed`. HTTP: SSE `event: vault-changed` on `GET /api/events`; a subscriber that lags
gets one event naming every space.

The target [daemon](tech-resident-core-design.md) owns this watcher and delivers invalidations to all subscribed local UI clients.

Parent: [Section index](README.md).
