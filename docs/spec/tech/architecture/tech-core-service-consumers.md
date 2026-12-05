---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — consumers

Every surface becomes a client of the one core. What each one does when the core is absent, wedged or a different version follows the [lifecycle](tech-core-service-lifecycle.md); this note fixes which consumer switches, and what never travels.

## Consumer switch

| Consumer | Today | Target | Notes |
|---|---|---|---|
| `shards` CLI | linked core; `SHARDS_HOST_URL` opt-in for one read verb | connects by default, spawning the core; `[core].mode = "off"` / `SHARDS_CORE=off` links | `--help`, `--version`, `completion`, `init` and human rendering stay in-process and never touch the core |
| `shards-mcp` (stdio) | linked core | connects like the CLI | the MCP transport stays stdio in-process; only the call inside it goes to the core |
| Desktop app | supervises its own `shards-host` over IPC/HTTP | attaches to the resident core; spawns it when absent; keeps `shards_call` as the one entry point | `host_*` still work: they are served on the **local** listener only. Change events come from `/api/events` over the socket, and Tauri IPC still relays them to the webview as `vault://changed` |
| `shards-harness` | linked core | connects | one writer per receipt: a harness that cannot reach the core fails the hook, it does not link |
| `shards watch` | foreground watcher + `indexed` update | the core with idle exit disabled (`--service --no-idle`) | `shards watch` becomes an alias that keeps serving after the last call |
| `shards-gateway` (tailnet MCP) | links the core | calls the network listener with the bearer token | per-actor authorization stays the gateway's job; the core does not learn actors from the token |
| `shards-server` | reserved | not a consumer | unchanged |

## Which of a verb's two lives moves

A verb has one implementation in `src/domain`; the transport picks who runs it. What moves to the core is **dispatch plus data**; what stays in the calling process is argv parsing, human rendering, prompts and anything that needs a terminal. Concretely, these stay local and must never become core calls: `--help`/completion, `--version`, `init` (writes config, not vault), the dashboard, and every non-`--json` output.

## Rules the switch fixes

- **No per-call fallback, for reads and writes.** `auto` means "the core answers this call", `off` means "this process answers it". A read that fell back would hide a broken core; a write that fell back is the split brain a resident core exists to prevent. The spike's write rule becomes the general rule, with `off` as the operator's explicit mode rather than a rescue.
- **Same answer, one transport difference.** For every request the vault accepts, `auto` and `off` return byte-identical output. Only transport refusals have no linked analogue — the 16 MiB wire cap (`payload_too_large`), the queue deadline (`core_busy`) and a protocol/version mismatch — and they keep the linked code's exit (2 for too-large, 1 for capacity and version). The 16 MiB cap sits above the 4 MiB document limit, so no legal write diverges.
- **A failed write is reported, never retried.** Only a connection that failed before the body was sent may be retried, once, by any consumer.
- **MCP session loss is one reconnect per call.** A stdio session that loses the core re-runs the spawn protocol on the next call; the failed call itself returns its error envelope to the agent. No buffering, no queue across a core restart.
- **The app may spawn, never kill.** If the app exits while the core is serving another consumer, the core keeps serving until idle. If the core exits, the app respawns on its next call like anyone else.
- **One version per process group.** A consumer whose binary version differs from the core's fails `version_mismatch` instead of calling it; after an upgrade the old core retires on idle, so the window is bounded by the idle timeout, not by a manual restart.
- **The harness is the strict case.** A hook has no interactive user to fix a core, so its failure message must name the socket, the pid and the exact command to run; it never silently links, because a second writer under a receipt is a correctness bug, not a fallback.

Parent: [Section index](README.md).
