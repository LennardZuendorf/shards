---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Invariants

## Invariants

The eleven core invariants are detailed in [tech-core.md](../core/README.md) § Invariants. Status
after the Shards pivot ([product.md](../../concepts/product/README.md) § Non-goals, principle reversals 1–8):

| # | Invariant | Status |
|---|---|---|
| 1 | No daemon | **Amended.** No command *requires* a background process. The core is demand-spawned by the consumer that needs it, exits after 120 s idle, caches nothing, and `shards init` installs no supervisor, login item or service unit; a core that is down is restarted inside the next command. `[core].mode = off` links the library in-process. Scope: [core service](tech-core-service-decision.md) |
| 2–6, 8, 9, 11 | Spaces, derived state, canonical frontmatter, one walk, atomic single-entity writes, no panics, inert content, minted-name ownership | **Hold.** Recurring finish rewrites only the task's own file. Remote sync applies changes through the same lock + rename. The CLI `main` catches panics; the host has no `catch_unwind` yet (a panic in a blocking call surfaces as HTTP 500 `unknown`) |
| 7 | Identity is a spelling check | **Amended.** Still true locally; `shards-server` enforces identity from the token |
| 10 | Sync/versioning is the vault owner's job | **Amended.** Shards owns record sync (never git sync), and undo is still app-level via `host_restore`. Every core, CLI and host delete **moves** the file to the platform Trash — the XDG trash on Linux, so `mv ~/.local/share/Trash/files/<file> <vault>/tasks/open/<id>.md` puts it back, and the Finder's Trash on macOS. When no Trash is reachable the file moves to `<vault>/.shards/trash/<the path it had>` and the command names that path; `SHARDS_TRASH=off` refuses the delete instead of unlinking. Sync tombstones stay sync-layer records |
| + | No async runtime, no MCP SDK | **Scoped** to the root crate. Host, app and server use tokio; the server uses `rmcp`; stdio MCP stays hand-rolled |
| + | **New:** UI-only tools stay UI-only | `host_*` never appear in any agent MCP `tools/list`, local or remote |
| + | **New:** one resident core per vault, on demand | `crates/shards-host --service` is the only process that serves verbs and runs background loops: one instance per (user, vault) under a `flock`, spawned by the first consumer that needs it, idle-exiting after 120 s with no work. Every surface is a client; `[core].mode = off` links the same library in-process. It may cache nothing the vault cannot reproduce. Scope: [lifecycle](tech-core-service-lifecycle.md) |

Parent: [Section index](README.md).
