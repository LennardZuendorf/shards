---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — consumers
Default is: connect to the core; spawn it if it is absent. Fallback to the linked core is allowed
only when no core can exist. A core that exists but is unhealthy, mismatched or unauthorized is a
hard error — falling back there would create a second writer.

## Consumer matrix
| Consumer | Default | Core absent | Core wedged (>5 s) | Version mismatch |
|---|---|---|---|---|
| `shards` CLI | connect, demand-spawn | spawn; if impossible, linked once | exit 1, no fallback | exit 1, name both versions |
| stdio MCP | connect at `initialize` | spawn; else linked for that session | tool error, no fallback | calls error, no fallback |
| Desktop | connect; app pins core | start it on launch | restart once, then banner | banner, `shards core stop` |
| `shards-harness` | connect, demand-spawn | spawn; else linked once | exit 1 within 5 s | exit 1 |
| `shards watch` | standalone, never spawns | n/a | n/a | n/a |
| Tailnet HTTP | listener answers | no listener: connection refused | client timeout | 409 `version_mismatch` |

## Rules
- **`SHARDS_CORE=off`** forces the linked core everywhere. It is the opt-out; no new global flag is
  added. **`SHARDS_HOST_URL`** keeps its meaning as an explicit core URL for one release; it pins
  the URL and suppresses discovery/spawn, then retires.
- **Absent means no core can exist.** The spawn failed, `shards-host` is not installed, or
  `shards watch` holds the lock. One stderr notice, then the linked core runs normally. This is
  the only fallback and it preserves invariant 1.
- **Present but broken fails closed.** Wedged (5 s wall clock), 401/403, 409 or a vault mismatch
  exits 1 (2 for a refused scope) naming the fix. Never read the vault locally in that state.
- **No mid-session switch.** A stdio MCP that started linked stays linked until the session ends;
  a core appearing later must not take over an open session. The desktop never runs linked-core,
  because the app process would become a second writer.
- **Harness is bounded.** Hooks inherit the 5 s deadline and never block an agent turn on a spawn
  race; a sandbox that cannot spawn sets `SHARDS_CORE=off`.
- **`shards watch` and a core cannot coexist.** Both take the same lock. The core owns freshness;
  a long-running watch exits 4 with the core's pid. `watch --once` stays a one-shot maintenance
  path and is refused while a core holds the lock.
- **Exit codes.** Unreachable/wedged/mismatch stays 1 (environment); domain and validation errors
  keep their existing codes; a network scope refusal is 2 `scope_denied`; a version mismatch is
  never a domain error.
- **Desktop transport.** Production uses the Unix socket. The browser dev build may use loopback
  TCP through the existing Vite proxy; that is a dev path, not a second protocol.

## What the desktop must stop doing
`apps/desktop` currently supervises `shards-host` as its child. It keeps supervision but passes
`--pin`, uses the shared client, and stops the core on quit. The Tauri command surface stays
`shards_call(tool, args)`; no frontend transport changes beyond the Rust side choosing the socket.

## Rollout order
CLI first (it proves the client and the spawn), then stdio MCP, then the harness, then the desktop.
Each switch is gated on the previous one's race, stale-lock and idle-exit tests:
[rollout plan](../../flows/delivery/plan-resident-core-rollout.md).
