---
type: tech
applies: "**"
updated: 2026-12-31
---

# tech: Tech Stack

## Tech Stack

| Layer | Choice (pinned major/minor) |
|---|---|
| Core | Rust 1.94.1 toolchain, edition 2021, sync, no MCP SDK → [tech-core.md](../core/README.md) § Stack |
| Local daemon (existing host crate) | `axum` 0.8.9, `tokio` 1.53, `tokio-stream` 0.1, `futures-util` 0.3, `toml` 0.9 (reads `[core].me` / `[[members]]`), `notify` 8 + `notify-debouncer-full` 0.6 (shared with core) |
| Desktop shell | `tauri` 2.13.1 / `tauri-build` 2.8.1 / `@tauri-apps/api` 2.13.0 / CLI 2.13.1. **Never v3** (alpha, MSRV 1.95, edition 2024). Plugins delivered: single-instance 2.5, window-state 2.5, dialog 2.9, opener 2.7. Planned (app-polish): global-shortcut, notification, deep-link, store, updater, autostart, log. No `plugin-fs` (research: tauri §1, §2, §6) |
| Frontend | React 19.3, Vite 8.4, TypeScript 7.1, Tailwind 4.3 (`@tailwindcss/vite`), shadcn CLI 4.24 (base-nova) + `@base-ui/react` 1.10, TanStack Query 5.109, TanStack Table 8.21.3 (`@tanstack/react-table`, exact pin, task views), dnd-kit core 6.3 / sortable 10, cmdk 1.1, chrono-node 2.10, date-fns 4.4, sonner 2.0, lucide-react 1.97, react-markdown 10 + remark-gfm 4, react-day-picker 10, locally bundled Newsreader, Hanken Grotesk and JetBrains Mono; routing is a hand-written hash router (`src/lib/router.ts`), UI state small `useSyncExternalStore` stores; TanStack Virtual 3.15.6 for long lists; no TanStack Router or zustand; lint oxlint; tests vitest 5; pnpm |
| Build targets | macOS ≥ 13.3, Vite `build.target: safari16.4` (Tailwind 4 floor); Linux best-effort; Windows blocked on core POSIX shims |
| Server (`shards-server`) | Native Rust: `rmcp` 3.17.0 (official SDK, Streamable HTTP), `axum` 0.8.9 (with WebSocket), `tokio` 1.53, SQLite through `rusqlite` 0.44 (bundled) for keys, settings, revisions and the redo journal, `ureq` 3 for Todoist, Markdown on a persistent volume, the existing core for rules and merge, a Docker image (Debian runtime, non-root). TypeScript only for its end-to-end test. Later scope: OAuth 2.1 and multi-user storage ([decision](../../decisions/hosted-hub.md)) |

Recurrence (task model v2) is a hand-rolled RRULE-subset evaluator in core; the `rrule` crate is
rejected because it pulls `chrono-tz` into the CLI binary.

Private MCP adds an independent TypeScript/Node package using MCP server/client 2.4.0 and
Node adapter 2.1.2, with Node 24.15.0 and Tailscale 1.104.4 images pinned by manifest digest.
The local `shards-gateway` crate uses axum/tokio around the synchronous core. Built places
(+code:): [adapter](../../../../services/shards-remote/), [gateway](../../../../crates/shards-gateway/),
[policy](../../../../src/mcp/remote.rs), [CallCtx](../../../../src/ctx.rs) and shared
[`call_in` / `call_with` dispatcher](../../../../src/mcp/tools.rs). Detailed ownership and rules live
in [tech-surfaces.md](../surfaces/tech-surfaces-private-remote-mcp-1.md#private-remote-mcp). These dependencies
do not enter the core CLI. See [runtime evidence](../../../research/private-remote-feasibility.md);
image execution and Vercel/Tailscale acceptance remain unverified.

The owner approved the TypeScript/Node private cloud adapter exception on 2026-10-30.
Rust retains native domain, authority and harness behavior; this exception adds no activation approval.

Parent: [Section index](README.md).
