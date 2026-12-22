# Shards hub spike: the Rust core on Cloudflare Workers

**Date:** 2026-12-22. **Base:** `965daa5`. **Result:** feasible.

A throwaway copy of the core was built for `wasm32-wasip1` and run in workerd through Miniflare
4.20260730.0. A Durable Object kept Markdown in SQLite. The official TypeScript MCP client made
the calls. Nothing was deployed, and the spike code is not in the repository.

## Verified

- The unmodified domain rules, MCP dispatcher and `Principal` checks compile and run. Changes were
  limited to target-gated dependencies, about 18 references to CLI or Unix code, and WASM variants
  of the lock, atomic-write and raw-file modules.
- The release module is 2,256,756 bytes, or 703,771 bytes gzipped.
- A request without a token returned 401. A notes, tasks and memories token listed 32 tools.
- Two agents claimed one task concurrently: one won and one was refused.
- Claiming as another agent returned `identity_mismatch`.
- A created task was readable after the runtime restarted with the same storage.

## Timings

Client-side time for three local calls, after making the shim's directory reads linear. These are
local wall-clock times, not Cloudflare CPU measurements.

| Tool | 1,000 seeded tasks | 5,000 more seeded |
|---|---:|---:|
| `shards_task_list` (limit 20) | 66–97 ms | 239–277 ms |
| `shards_task_next` | 130–143 ms | 544–560 ms |
| `shards_task_new` | 144–155 ms | 671–697 ms |
| `shards_search` | 96–106 ms | 341–420 ms |

The seeder reuses ids, so the second column holds about 5,000 tasks. The unmodified
`@bjorn3/browser_wasi_shim` 0.4.2 rebuilds the directory array for every entry. With it,
`shards_task_next` took about 2.5 seconds at 5,000 tasks.

## Found

The losing claim returned only "remote operation refused; check authorized inputs". `safe_error`
in `src/mcp/remote.rs` hides the conflict, so an agent cannot tell that the task is taken.

## Not tested

Deployment, Cloudflare CPU and memory use, a real cloud agent, Todoist, sync, time zones, and
`shards_task_append` (the test sent a wrong argument).

## Platform facts read on 2026-12-22

- [Workers limits](https://developers.cloudflare.com/workers/platform/limits/): 128 MB per
  isolate; 10 ms CPU per request on Free, 30 seconds by default on Paid.
- [Durable Object limits](https://developers.cloudflare.com/durable-objects/platform/limits/):
  SQLite storage and an 8 MB maximum row.
- [Container disks](https://developers.cloudflare.com/containers/platform-details/architecture/) are
  ephemeral by default, so running the daemon there needs a separate persistence design.
- [Claude cloud environments](https://code.claude.com/docs/en/cloud-environments): repository
  `.mcp.json` loads for single-repository sessions; project threads skip it.
