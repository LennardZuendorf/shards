---
type: flow
updated: 2026-12-28
---

# plan: Feature Boundaries

## Feature Boundaries

```
core (delivered)  ── owns ──>  src/** (storage, fm, search, lenses), tests/**, plugins/shards
shards-rebrand    ── owns ──>  tree-wide rename + compat fallbacks (src/config.rs), README, AGENTS.md, docs/spec/
task-model-v2     ── owns ──>  src/model, src/domain/tasks.rs, src/domain/recur.rs, src/cli, src/mcp
shared daemon     ── owns ──>  vault service lifecycle, client transports, distribution and cutover
desktop-app       ── owns ──>  apps/desktop, UI capabilities and core seams S0–S6
                               (src/config.rs [core].me, Server::call_with, src/domain/entity.rs,
                               notes project meta, storage::watch, the `conflict` kind)
shards-hub        ── owns ──>  crates/shards-server (container hub, not built)
sync, billing,    ── extend ─>  crates/shards-server (later scope)
remote-mcp, capture
```

| Layer | Owns | Does not own |
|---|---|---|
| **shards-rebrand** | Renames in every path; `MESH_*` env and `~/.mesh/` fallbacks; README, AGENTS.md, root `docs/spec/` | New surface of any kind; `mesh_*` tool aliases (D1: not aliased) |
| **task-model-v2** | Task fields (`priority: urgent`, `due`, `deadline`, `recur`, `recur_from`, `parent`, `section`, `order`, `completed`), recurrence advance on finish, filters (`--due-before`, `--due-after`, `--overdue`, `--parent`, `--section`), task MCP schemas, `[[members]]` config | Host-only tools; any UI; sync; other spaces' models |
| **shared daemon** | `shards-daemon` lifecycle, one vault dispatcher built from `crates/shards-host`, change notifications, common client, local distribution and surface cutover | Hosted MCP endpoint, sync, billing and application views |
| **shards-hub** | [Single-owner hub](../../decisions/hosted-hub.md) in `crates/shards-server`; until removal, `services/shards-hub` and `crates/shards-hub` | OAuth, accounts, teams, billing; task rules outside the core |
| **desktop-app** | UI-only `host_*` behavior, Tauri shell and React UI as a daemon client, core seams S0–S6 ([features/desktop-app/tech.md](../../features/desktop-app/tech.md) § Core seams) | Task schema and existing verb behaviour (read through `Host::call` only); `crates/shards-server`; tray and closed-window reminders, importers and signing (feature 17) |
| **sync** | Sync beyond the hub in `crates/shards-server`; client in the vault daemon, app and CLI controls; `.shards/sync/`, `.shards/conflicts/`, tombstones | Local command behaviour: CLI commands never depend on sync; billing |
| **billing (18b)** | Checkout (Paddle as merchant of record), plans, trial, server-side entitlement checks on sync and MCP endpoints, cancellation and downgrade, dunning, invoices; later Team seat counting | Prices (product-roadmap.md § Pricing); sync and MCP protocol |
| **remote-mcp** | OAuth 2.1 AS, PATs and account scopes for the Streamable HTTP MCP endpoint in `crates/shards-server` | Local stdio adapter and local lifecycle |
| **private-remote-mcp** | `services/shards-remote`, `crates/shards-gateway`, shared remote policy/context and core filtering, private daemon declaration | UI, sync, public OAuth, `crates/shards-server`, core CLI network dependencies |
| **capture (19b)** | Email-to-task (per-user inbox address), iOS Shortcut recipe, the capture + review PWA served by `shards-server` from the desktop React app (Today, Upcoming, Inbox read-only; complete, reschedule, quick add) | Full web editing and native mobile apps (web-mobile) |

---

Parent: [Section index](README.md).
