---
type: tech
applies: "**"
updated: 2026-12-02
---

# tech: Resident core service — decision

Owner ask (issue #146, 2026-11-29): one core server per vault that owns state, I/O and sync, with the UI,
CLI and MCP as consumers. Contexts, spike evidence and scope follow; evidence: [the spike](tech-core-service-spike.md).

## Bounded contexts

| Context | Owns | Lives in | May write |
|---|---|---|---|
| Vault domain | notes, tasks, memories, scratch, assets; readiness graph (derived); filters; frontmatter; atomic write; locks; the one walk | `src/domain`, `src/model`, `src/fm`, `src/storage`, `src/spaces.rs` | **the vault — the only writer** |
| Retrieval | BM25-lite, the `indexed` wrapper, tag pull; never authoritative | `src/search` | nothing |
| Task sources | Todoist pull/push, base snapshots, link state, token store | `src/todoist` | only through the vault domain |
| Transports | clap tree + `out`; stdio JSON-RPC; HTTP/SSE + `host_*` | `src/cli`, `src/mcp`, `crates/shards-host` | only by calling a domain verb |
| Remote edge | tailnet/cloud MCP, actor and grant checks | `crates/shards-gateway`, `services/shards-remote` | only through the gateway's core call |
| UI | rendering, drafts, undo buffer | `apps/desktop` | only through `Host::call` |

**Edge rule.** Transports never touch `storage`; no two contexts write one file in a transaction. The
graph is `app → host → core` / `remote → gateway → core`; `shards` never depends on a crate above it.

## Reversal check against what the README sold

| Claim | Verdict after the spike |
|---|---|
| Cold start < 10 ms | Holds for IPC: 5.0 ms linked vs 5.1 ms core-client. Broken by the **vault walk** at 2,002 notes: 32.7 ms vs 31.1 ms. A resident core does not buy the budget; a cache would, at the cost of truth |
| Markdown you own is the source of truth | Holds only while the core caches nothing. It answers every call from disk today |
| One Rust core with three surfaces | Stays. `shards-host` is an adapter over the same core, never a second implementation |

## Recommendation

1. **`crates/shards-host` is the one resident core** (prose rename only). Do not add a fourth
   process: move the background duties into it — `watch` freshness and the interim Todoist loop
   #114 put in `shards watch` (#144) — behind one config key.
2. **CLI and MCP stay linked-core by default.** `SHARDS_HOST_URL` is the opt-in client path,
   proved for one verb. Set-or-unset is the operator's mode, never a per-call fallback.
3. **No cache in the core** until it is provably derivable from the vault (rebuild-and-compare
   test). The vault stays the only source of truth.
4. **Start-up belongs to the app** (it already supervises the host) plus an opt-in login item; `shards init` installs no process.

## Invariants (table updated in [Invariants](tech-invariants.md))

- **1 No daemon — stays Amended**, extended: the CLI may be a *client* of an optional resident
  core; no command requires one. Not Reversed: the linked path stays the default and the
  measurements do not need a daemon.
- **7 Identity — stays Amended.** The core's token authenticates a process, not an actor; actors
  come from arguments locally, from the token only on `shards-server`.
- **10 Sync — stays Amended.** Record sync is untouched by this decision.
- **New row — one resident core per vault, optional.** Only `shards-host` runs background loops.

## README must stop claiming

- "no daemon" as an absolute (`README.md:24`): the CLI requires none; it may now *use* one.
- "nothing runs in the background any more" (`README.md:1072`): `shards-host` is a resident
  service the desktop app already runs, and the CLI can opt into it.
