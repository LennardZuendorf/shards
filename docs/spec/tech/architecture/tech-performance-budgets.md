---
type: tech
applies: "**"
updated: 2026-12-10
---

# tech: Performance Budgets

## Performance Budgets

| Budget | Target | Measured by |
|---|---|---|
| CLI process cold start (version/help, independent of vault startup) | < 10 ms warm FS; CI pin min-of-10 < 50 ms; `shards` links no tokio/axum/tauri | `tests/foundation_cli.rs`; `cargo tree -p shards` check in CI |
| First core-backed CLI call after a cold core | ≤ 30 ms end to end; prototype measured 17.9 ms to health and 6.6 ms for the first call; repeat with the shipped daemon and clients | release-mode spawn test; steady calls stay 4.6–5.0 ms |
| Host call p95 (5k-task fixture: 5,000 tasks, 60% done, 2,000 notes; a scaled demo vault: `scripts/demo-vault.sh` has no `--scale`/`--notes` yet) | `shards_task_list` unbounded incl. `ready` ≤ 50 ms; `shards_task_get` baseline first, then ≤ 2× baseline; single-entity write ≤ 25 ms | release-mode timing test in `crates/shards-host/tests/`, 50 runs |
| UI list of 5k tasks | first render ≤ 100 ms after data; ≤ 80 rows mounted (virtualised); filter change ≤ 50 ms | vitest bench + timed browser-mode run against `shards-host` (villain-layer browser) → [features/desktop-app/tech.md](../../features/desktop-app/tech.md) § Testing |
| Live refresh | external write → UI updated ≤ 500 ms p95 | same harness, CLI write + event wait |

Blockers to fix first: the 20-row
`Filter::default()` cap (delivered workaround: the app sends `limit: 2000` on task lists and 500
on notes, memories and assets; the planned host-side `limit: -1` injection is not built); per-call
config reload (not built: `Server::call` and every host tool still load the config per call).
The O(n²) readiness in `ready`/`blocked` lists and the dashboard lens is closed: `deps::readiness_all`
builds one snapshot per list (task-model-v2/5, 2026-11-30), though no 5k-task bench is measured yet.

Parent: [Section index](README.md).
