---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — consumers
Default is: connect to the core; spawn it if it is absent. Fallback to the linked core is allowed only when no core can exist. A core that exists but
is unhealthy, mismatched or unauthorized is a hard error — falling back there would create a second writer. [Lifecycle](tech-resident-core-lifecycle/README.md).
## Consumer matrix
| Consumer | Default | Core absent | Core wedged (>5 s) | Version mismatch |
|---|---|---|---|---|
| `shards` CLI | connect, demand-spawn | spawn; if no core can exist, linked once | exit 1, no fallback | exit 1, name both versions and the fix |
| stdio MCP | connect at `initialize` | spawn; else linked for that session | tool error, no fallback | calls error, no fallback |
| Desktop | connect; spawns when absent, passes `--pin` | start it on launch | restart once, then banner | banner, `shards core stop` |
| `shards-harness` | connect, demand-spawn | **fail the hook**, never link | exit 1 within 5 s | exit 1 |
| `shards watch` | today standalone, never spawns; target an alias over `--service --no-idle` that keeps serving | n/a | n/a | n/a |
| `shards-gateway` (tailnet MCP) | calls the network listener with the bearer token | connection refused | client timeout | 409 `protocol_mismatch` |
| `shards-server` | reserved, not a consumer | n/a | n/a | n/a |
| Tailnet HTTP | listener answers | no listener: connection refused | client timeout | 409 `protocol_mismatch` |
## Rules
- **Which of a verb's two lives moves.** A verb has one implementation in `src/domain`; what moves to the core is **dispatch plus data**, while argv
  parsing, human rendering, prompts and anything that needs a terminal stay local: `--help`/completion, `--version`, `init` (writes config, not vault),
  the dashboard and every non-`--json` output. A new verb needs a spec change and explicit sign-off.
- **`SHARDS_CORE=off`** forces the linked core everywhere: it is the operator's mode, not a rescue, and no new global flag is added. **`SHARDS_HOST_URL`**
  keeps its meaning as an explicit core URL for one release; it pins the URL and suppresses discovery and spawn, then retires.
- **Absent means no core can exist.** The spawn failed, `shards-host` is not installed, or a `shards watch` process owns the vault's watch lock, which
  the core needs to be the one watcher: one stderr notice, then the linked core runs normally. This is the only fallback and it preserves invariant 1.
- **Present but broken fails closed.** Wedged (5 s wall clock), 401/403, 409 or a vault mismatch exits 1 (2 for a refused scope) naming the fix; the
  vault is never read locally in that state.
- **Same answer, one transport difference.** For every request the vault accepts, `auto` and `off` return byte-identical output. Only transport refusals
  have no linked analogue — the 16 MiB wire cap (`payload_too_large`, exit 2), the queue deadline (`core_busy`, exit 1) and a protocol or version
  mismatch (exit 1) — and they keep the linked code's exit.
- **A failed write is reported, never retried.** Only a connection that failed before the body was sent may be retried, once, by any consumer; a write
  whose outcome is unknown is reconciled by re-reading, never by sending it twice.
- **No mid-session switch, and one reconnect per call.** A stdio MCP that started linked stays linked until the session ends, and a core appearing later
  never takes over an open session; a stdio session that loses the core re-runs the spawn protocol on the next call, whose failed call returns its error
  envelope to the agent. No buffering, no queue across a restart.
- **The app may spawn, never kill.** If the app exits while the core is serving another consumer, the core keeps serving until idle; if the core exits,
  the app respawns on its next call like anyone else. `--pin` means "no idle exit", not "killed with the app": a pinned core is shared, so stopping it
  on quit would cut a CLI or MCP call in flight.
- **One version per process group.** A consumer whose binary version differs from the core's fails with a version refusal (`protocol_mismatch` or
  `core_version_mismatch`) instead of calling it; after an upgrade the old core retires on idle, so the window is bounded by the idle timeout, not by a
  manual restart.
- **The harness is the strict case.** One writer per receipt: a harness that cannot reach the core fails the hook — naming the socket, the pid and the
  command to run — and never silently links, because a second writer under a receipt is a correctness bug, not a fallback. Hooks inherit the 5 s deadline,
  so a spawn race never blocks an agent turn; the desktop never runs the linked core, because the app process would become a second writer.
- **`shards watch`.** Today it is a standalone foreground watcher that never spawns; the target is an alias over `shards-host --service --no-idle` that
  keeps serving after the last call. It no longer shares the core's lock — the core holds `core.lock`, `watch` holds the watch lock
  ([locks](tech-resident-core-lifecycle/spawn.md)) — and `watch --once` stays a one-shot maintenance path.
- **Exit codes.** Unreachable, wedged or mismatched stays 1 (environment); domain and validation errors keep their existing codes; a network scope
  refusal is 2 `scope_denied`; a version mismatch is never a domain error.
- **Desktop transport.** Production uses the Unix socket; the browser dev build may use loopback TCP through the existing Vite proxy, which is a dev
  path, not a second protocol. `shards_call(tool, args)` stays the one Tauri entry point and `vault://changed` the one change event.
## Rollout order
CLI first (it proves the client and the spawn), then stdio MCP, then the harness, then the desktop. Each switch is gated on the previous one's race,
stale-lock and idle-exit tests: [rollout plan](../../flows/delivery/plan-resident-core-rollout.md).
