---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — design

One demand-spawned core per vault answers every local consumer, and the same core can answer calls
from inside the tailnet. The core stays `crates/shards-host` over the existing `Host::call`
dispatcher: this changes lifecycle and transport, not a verb.
## Shape

```text
CLI, MCP, harness, app ── Unix socket (same uid) ──┐
browser dev (Vite)     ── loopback TCP + token ───┼── shards-host ── Host::call ── vault
tailnet client         ── WireGuard ── tailscaled ─┘        (only writer while running)
```

Bounded contexts are unchanged from [the decision](tech-core-service-decision.md): the vault domain
is the only writer; transports call verbs and never touch `storage`; the graph stays
`app → host → core`. The core caches nothing the vault cannot reproduce.
## Five decisions

| # | Question | Chosen |
|---|---|---|
| 1 | Lifecycle | [Demand-spawn](tech-resident-core-lifecycle/README.md), one per vault, 300 s idle exit |
| 2 | Local transport | [Unix socket](tech-resident-core-transport.md) with peer credentials plus token |
| 3 | Network transport | [Opt-in tailnet bind](tech-resident-core-transport.md), bearer token, [threat model](tech-resident-core-network-threat-model.md) |
| 4 | Consumers | [All connect by default](tech-resident-core-consumers.md); fail closed, link only when no core can exist |
| 5 | API | [One call endpoint](tech-resident-core-api.md), agent verbs only, streaming deferred |

Build order: [rollout plan](../../flows/delivery/plan-resident-core-rollout.md); designed 2026-12-05, not built.
## Why the shape holds

- **One writer.** While a core runs, linked-core commands are clients. Only "no core can exist"
  falls back (decision 4); a second writer would reintroduce the split brain.
- **Truth stays on disk.** No warm index, no in-memory authority; a crash loses the idle timer.
- **The network is additive.** Loopback and the Unix socket work with the network listener off.
- **One client implementation.** `src/cli/forward.rs` becomes the shared sync client for CLI,
  stdio MCP and harness; the desktop uses the same protocol. No transport re-maps errors.
## Non-goals (now)

A cache or warm index; `host_*` tools over any network transport; streaming/tailing over the
network (`/api/events` stays local); per-user OAuth or multiplayer identity — that is
`shards-server` (features 18–19). The tailnet API is one operator principal with a bearer token.
## Success criteria

- A cold consumer reaches health in one spawn (spike: 17.9 ms start, 6.6 ms first call,
  4.6–5.0 ms steady). The first core-backed command pays that spawn once; process cold start
  stays under 10 ms and the first-call budget is ≤ 30 ms ([budgets](tech-performance-budgets.md)).
- Concurrent first calls produce one core and one lock owner.
- `SIGKILL` leaves no wedge: the next call reclaims the stale lock and socket.
- No traffic means exit with no process, socket, token or lock left.
- A network bind refuses wildcard, LAN, public and non-Tailscale addresses; unauthenticated
  calls, `host_*` names and mismatched actors are refused before dispatch.
