---
type: concept
updated: 2027-01-01
---

# product: Non-goals

## Non-goals

- No CRDT as the record store, and no git sync. Live co-editing is deferred.
- No resold LLM compute, no built-in model, and no seats or per-agent pricing for agents.
- No Pomodoro, habits, Eisenhower matrix, sprints or cycles. No automatic memory deletion or touch-on-read.
- No sequential ids, general-purpose job queue, synthesis layer or knowledge-graph store.
  [Agent scheduling](../../decisions/agent-runs.md) only coordinates bounded local sessions.
- No identity enforcement on one machine. Locally, identity is a spelling convention; the server enforces it.
- **Now: one machine per vault.** Agents on other machines reach it through the local CLI over
  SSH today. Private MCP adds network access to the same authoritative machine only after
  its own acceptance; it does not enable multi-device replicas. Syncing the folder with other tools is at the user's own risk.

**Principle reversals (initial sign-off 2026-10-15, runtime decision updated 2026-12-10).** Other docs cite these as "reversal n".

| # | Earlier mesh rule | Now | Why |
|---|---|---|---|
| 1 | Sync is never mesh's job | Shards does its own record sync. Git sync stays out. | Multi-device use and verified identity are the paid value (research: sync) |
| 2 | No dashboard, no RBAC | The desktop UI ships now; server roles come Later | The wedge is the human to-do experience (research: market §5) |
| 3 | Identity is not a security boundary | Still true locally; the server enforces it from the token | Remote agents cross a trust line |
| 4 | No daemon | UI, CLI and local MCP use one demand-started `shards-daemon` per vault. It may also be kept running. See the [local daemon design](../../tech/architecture/tech-resident-core-design.md). | All callers see the same files and change events regardless of UI lifetime |
| 5 | No DB | Markdown stays the only truth. Sync state and the server store are replicas. | Server sync needs an ordered log |
| 6 | Hard delete, no trash | **Reversed 2026-11-23.** Every core, CLI and host delete moves the file to the platform Trash (XDG trash on Linux, `~/.Trash` on macOS) and names it; with no Trash reachable it moves to `<vault>/.shards/trash/` and says so, and `SHARDS_TRASH=off` refuses. Assets keep the hard unlink. Sync adds tombstones. | Humans expect undo and recovery after quit |
| 7 | Renamed to mesh with no aliases (2026-09) | Shards, with a one-release `MESH_*` / `~/.mesh` fallback | Existing vaults must not break |
| 8 | Surface frozen | Signed off: task fields v2, recurrence, UI-only host tools, `[[members]]` | Parity needs them |

Parent: [Section index](README.md).
