---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — design

One demand-spawned core per vault answers every local consumer, and the same core can answer calls
from inside the tailnet. It stays `crates/shards-host` over the existing `Host::call` dispatcher:
lifecycle and transport change, not a verb. This page owns the shape and the reasons for it; every
path, budget, lock rule, refusal and exit code lives in the contract that owns it. Each heading
states, in one line, why its section survives.
## Shape — the only picture of the three listeners against the one dispatcher

```text
CLI, MCP, harness, app ── Unix socket (same uid) ──┐
browser dev (Vite)     ── loopback TCP + token ───┼── shards-host ── Host::call ── vault
tailnet client         ── WireGuard ── tailscaled ─┘        (only writer while running)
```

Bounded contexts are unchanged from [the decision](tech-core-service-decision.md): the vault domain
is the only writer, transports call verbs and never touch `storage`, the graph stays
`app → host → core`, and the core caches nothing the vault cannot reproduce.
## Five decisions — the index from question to owning contract

| # | Question | Chosen |
|---|---|---|
| 1 | Lifecycle | [Opt-in demand-spawn](tech-resident-core-lifecycle/binding-contract.md), one core per vault; lock-loser and readiness rules in [spawn](tech-resident-core-lifecycle/spawn.md), idle exit and recovery in [exit](tech-resident-core-lifecycle/exit-and-recovery.md) |
| 2 | Local transport | [Unix socket](tech-resident-core-transport.md); the state-dir layout, socket path, permissions and authenticator are that file's to state |
| 3 | Network transport | [Opt-in tailnet bind](tech-resident-core-transport.md), bearer token, [threat model](tech-resident-core-network-threat-model.md) |
| 4 | Consumers | [All connect by default](tech-resident-core-consumers.md); fail closed, link only when no core can exist |
| 5 | API | [One call endpoint](tech-resident-core-api.md), agent verbs only, streaming deferred |

Build order: [rollout plan](../../flows/delivery/plan-resident-core-rollout.md). Designed 2026-12-05;
phases 0–1 are merged (shared client, server), phases 2–7 are not built.
## Why the shape holds — the invariants behind the choices, which no contract argues

- **One writer.** While a core runs, linked-core commands are clients; only "no core can exist"
  falls back ([consumers](tech-resident-core-consumers.md)). A second writer is the split brain.
- **Truth stays on disk.** No warm index, no in-memory authority; a crash costs the idle timer.
- **The network is additive.** The socket and loopback paths work with the listener off.
- **One client implementation.** `src/core_client.rs` is the shared sync client for the CLI, stdio
  MCP and harness; `src/cli/forward.rs` stays the transitional `SHARDS_HOST_URL` TCP path, and no
  transport re-maps errors.
## Non-goals — the slice boundary a reviewer checks before phase 6

A cache or warm index; `host_*` tools over any network transport; streaming/tailing over the
network (`/api/events` stays local); per-user OAuth or multiplayer identity — that is
`shards-server` (features 18–19). The tailnet API is one operator principal with one bearer token.
## Success criteria — the acceptance list the rollout plan verifies against the budgets

- A cold consumer reaches health in one spawn and pays it once; the numbers are
  [performance budgets](tech-performance-budgets.md).
- Concurrent first calls produce one core and one lock owner
  ([spawn](tech-resident-core-lifecycle/spawn.md)).
- `SIGKILL` leaves no wedge: the next call reclaims the stale lock and socket.
- No traffic means exit: no process, socket or lock left to reclaim.
- A network bind refuses wildcard, LAN, public and non-Tailscale addresses; unauthenticated calls,
  `host_*` names and mismatched actors are refused before dispatch.
