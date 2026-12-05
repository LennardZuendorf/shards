---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core service — decision
Owner direction (2026-12-05), verbatim: "one server running in the background as soon as one
consumer needs it and then all others connect to it too. Benefit of this is also we can add a API
that can be deployed or called from anywhere within the tailscale network."

This supersedes recommendations 2 and 4 of the 2026-12-02 decision; 1 and 3 stand. Evidence is
unchanged: [the spike](tech-core-service-spike.md). Design: [resident core](tech-resident-core-design.md).
**Canonical set: `tech-resident-core-*`, the only resident-core spec set, full stop.** It owns every
row below; `tech-core-service-*` was a parallel draft (PR #172, closed unmerged) now folded in —
[provenance](../../decisions/resident-core-spec-sets.md).

## Decision (2026-12-05)
| # | Question | Chosen | Detail |
|---|---|---|---|
| 1 | Lifecycle | Demand-spawn one core per vault under the existing watch lock; 300 s idle exit | [lifecycle](tech-resident-core-lifecycle/README.md) |
| 2 | Local transport | HTTP over a per-vault Unix socket with peer credentials, token kept | [transport](tech-resident-core-transport.md) |
| 3 | Network transport | Loopback by default; opt-in Tailscale CGNAT bind, bearer token, read-only unless write is granted | [transport](tech-resident-core-transport.md), [threat model](tech-resident-core-network-threat-model.md) |
| 4 | Consumers | CLI, stdio MCP, desktop and harness connect by default; fail closed except when no core can exist | [consumers](tech-resident-core-consumers.md) |
| 5 | API | One `POST /api/call/{tool}`; agent verbs only; network streaming deferred | [API](tech-resident-core-api.md) |

## Superseded (2026-12-02)
- **Recommendation 2 — "CLI and MCP stay linked-core by default, `SHARDS_HOST_URL` is opt-in."**
  **Superseded 2026-12-05.** Consumers connect by default; `SHARDS_CORE=off` is the opt-out.
  An opt-in client leaves every surface a separate writer, which is what this decision removes.
- **Recommendation 4 — "Start-up belongs to the app; `shards init` installs no process."**
  **Superseded 2026-12-05.** The first consumer demand-spawns the core; the app supervises and
  pins its own. `shards init` still installs no login item, but start-up is no longer app-only.
- Recommendations 1 and 3 stand: `shards-host` is the one resident core, and it caches nothing.

## Bounded contexts (unchanged)
| Context | Owns | Lives in | May write |
|---|---|---|---|
| Vault domain | five spaces, readiness, filters, frontmatter, atomic write, locks, the one walk | `src/domain`, `src/model`, `src/fm`, `src/storage` | the vault — the only writer |
| Retrieval | BM25-lite, `indexed`, tag pull; never authoritative | `src/search` | nothing |
| Task sources | Todoist pull/push, snapshots, tokens | `src/todoist` | only through the domain |
| Transports | CLI, stdio MCP, HTTP/SSE, `host_*` | `src/cli`, `src/mcp`, `crates/shards-host` | only by calling a verb |
| Remote edge | tailnet/cloud MCP, actor grants | `crates/shards-gateway`, `services/shards-remote` | through the gateway |
| UI | rendering, drafts, undo | `apps/desktop` | only through `Host::call` |

## Reversal check (unchanged)
| Claim | Verdict |
|---|---|
| Cold start < 10 ms | Holds for IPC: 5.0 ms linked vs 5.1 ms core. Broken by the vault walk at 2,002 notes: 32.7 vs 31.1 ms. A cache would buy it back by storing derived state |
| Markdown is the source of truth | Holds while the core caches nothing; it answers every call from disk |
| One Rust core, three surfaces | Stays; the host is an adapter over the same core |

## Invariants
- **1 No daemon — Amended, still honest.** Every command works linked; a spawned core exits after
  300 s idle. The CLI is a client, never dependent on a process. See [invariants](tech-invariants.md).
- **7 Identity — Amended.** Local actors are spelling; off-loopback the actor comes from the
  network token config, never arguments.
- **10 Sync — Amended, untouched.**
- **New row — one resident core per vault, demand-spawned.** `shards-host` is the only background
  process; every surface connects to it or links the core. No cache.
