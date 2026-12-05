---
type: flow
updated: 2026-12-05
---

# plan: Resident core rollout
Implements [the decision](../../tech/architecture/tech-core-service-decision.md) and
[the design](../../tech/architecture/tech-resident-core-design.md). No phase starts before the
previous phase's verification passes. The card is plan approval; implementation is a separate
dispatch, and no product code is part of this spec change.

| Phase | Work | Verification |
|---|---|---|
| 0 | Shared client: UDS connect, `x-shards-protocol`, version/health parsing, one error mapping | unit tests for peer refusal, token, 409 and 5 s timeout; `cargo test -p shards` |
| 1 | Server: `shards-host` listens on the per-vault socket; JSON health, protocol, graceful shutdown; TCP unchanged | `cargo test -p shards-host`; manual `curl --unix-socket` health |
| 2 | Lifecycle: demand-spawn, `core.lock` flock for the process lifetime, stale reclaim, idle exit, log rotation, `core status/stop` | N concurrent first calls yield one core; SIGKILL recovery; idle test leaves no files |
| 3 | CLI: connect by default, spawn when absent, `SHARDS_CORE=off`, fallback only when no core can exist | parity of linked vs core on a mutating vault; `cargo test -p shards` |
| 4 | stdio MCP + harness: connect at initialize, no mid-session switch, 5 s hook deadline | `cargo test -p shards --test mcp_cli`; harness fixtures |
| 5 | Desktop: `--pin`, shared client, restart once then banner, never kills the core on quit | `cargo test -p shards-host`; `pnpm -C apps/desktop test`; real-host e2e |
| 6 | Network: opt-in listener, token/scopes/actor, refusals, audit, 16 MiB and rate caps | tests for wildcard/LAN/public bind, no token, `host_*`, identity args, read-only write, 409; threat-model checklist |
| 7 | Distribution + docs: ship `shards-host` with the CLI; correct the no-daemon absolutes; soak | installer test; 24 h soak with idle exits; release notes |

## Gates
- **Network is last.** Phase 6 starts only after phases 0–5 pass and the owner reviews the
  exposure contract and threat model. A network-visible write-capable core is a different threat
  model from a local one; a passing local suite is not evidence for it.
- **Desktop switch** needs UDS stability plus a proven idle-exit/reclaim cycle; a desktop that
  falls back to linked-core would be a second writer.
- **Distribution.** Demand-spawn needs `shards-host` beside `shards`. Shipping it in the CLI
  installer/homebrew formula is a release-pipeline change for the owner, not an assumption here.
- **Protected docs.** `AGENTS.md` still states "No daemon" as an absolute; it is owner-protected,
  so the implementation PR must request that edit rather than make it.

## Out of scope
Sync, OAuth, per-user identity, multi-user grants, caching, streaming/tailing and `host_*` over the
network. Those stay with `shards-server` (features 18–19) or a later decision.
