---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core service — decision

Owner ask (issue #146, 2026-11-29): one core server per vault that owns state, I/O and sync, with the UI, CLI and MCP as consumers. **Reversed on 2026-12-05** to a demand-spawned core that every consumer connects to. Evidence: [the spike](tech-core-service-spike.md).

## Owner direction, 2026-12-05 (verbatim)

> "one server running in the background as soon as one consumer needs it and then all others connect to it too. Benefit of this is also we can add a API that can be deployed or called from anywhere within the tailscale network."

## Reversal, recorded rather than quietly implemented

| # | Recommendation (2026-12-02) | Now (2026-12-05) |
|---|---|---|
| 2 | "CLI and MCP stay linked-core by default, `SHARDS_HOST_URL` is opt-in" | **Superseded.** Consumers connect by default; the first one that needs the core starts it. `off` is an explicit mode, not the default. See [consumers](tech-core-service-consumers.md). |
| 4 | "Start-up belongs to the app … `shards init` installs no process" | **Superseded.** Demand-spawned lifecycle: any consumer may start the core; the app is one spawner among several. See [lifecycle](tech-core-service-lifecycle.md). |
| 1 | `crates/shards-host` is the one resident core; no fourth process; background loops move into it | **Stands.** Same binary serves `--service`; no new process, no supervisor. |
| 3 | No cache in the core until it is provably derivable; the vault stays the only truth | **Stands**, and is now load-bearing for invariant 1: a core that caches nothing can be stopped and restarted without changing an answer. |

Design: [lifecycle](tech-core-service-lifecycle.md) · [transport](tech-core-service-transport.md) · [network threat model](tech-core-service-network-threat.md) · [consumers](tech-core-service-consumers.md) · [API surface](tech-core-service-api.md).

## Bounded contexts

| Context | Owns | Lives in | May write |
|---|---|---|---|
| Vault domain | notes, tasks, memories, scratch, assets; readiness graph (derived); filters; frontmatter; atomic write; locks; the one walk | `src/domain`, `src/model`, `src/fm`, `src/storage`, `src/spaces.rs` | **the vault — the only writer** |
| Retrieval | BM25-lite, the `indexed` wrapper, tag pull; never authoritative | `src/search` | nothing |
| Task sources | Todoist pull/push, base snapshots, link state, token store | `src/todoist` | only through the vault domain |
| Transports | clap tree + `out`; stdio JSON-RPC; UDS/TCP + `host_*` | `src/cli`, `src/mcp`, `crates/shards-host` | only by calling a domain verb |
| Remote edge | tailnet/cloud MCP, actor and grant checks | `crates/shards-gateway`, `services/shards-remote` | only through the gateway's core call |
| UI | rendering, drafts, undo buffer | `apps/desktop` | only through `shards_call` |

**Edge rule.** Transports never touch `storage`; no two contexts write one file in a transaction. The graph is `app → core` / `cli → core` / `mcp → core` / `remote → gateway → core`; `shards` never depends on a crate above it, and the core never depends on a consumer.

## Reversal check against what the README sold

| Claim | Verdict |
|---|---|
| Cold start < 10 ms | Holds for IPC (5.0 ms linked vs 5.1 ms core-client). Broken by the **vault walk** at 2,002 notes (32.7 vs 31.1 ms) in both paths; a resident core does not buy the budget, a cache would, at the cost of truth. Spawn adds 17.9 ms once per idle window, not per call |
| Markdown you own is the source of truth | Holds only while the core caches nothing. It answers every call from disk |
| One Rust core with three surfaces | Stays. The service and the linked path are the same library; `shards-host` is an adapter, never a second implementation |

## Invariants

Updated deliberately in [Invariants](tech-invariants.md): invariant 1 stays **Amended** with the demand-spawn/idle-exit argument written into the row, and the "one resident core per vault" row becomes the default rather than an option.

## README must stop claiming

- "no daemon" as an absolute (`README.md:24`): true for the required-daemon sense, false as "nothing runs in the background" — the core runs while a consumer needs it and exits when none does.
- "nothing runs in the background any more" (`README.md:1072`): the core is resident on demand; `shards init` still installs nothing.

Parent: [Section index](README.md).
