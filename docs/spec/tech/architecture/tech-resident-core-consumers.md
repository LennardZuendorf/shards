---
type: tech
applies: "**"
updated: 2026-12-28
---

# Daemon clients

Each local surface resolves the vault, connects to its daemon and starts it on demand when absent.
Only the daemon performs Shards vault operations. A caller reports a startup, transport or
authorization failure without opening the vault to complete the request. [Lifecycle](tech-resident-core-lifecycle/README.md).

| Consumer | Target behavior |
|---|---|
| CLI | All vault reads and writes go through the daemon, including human, JSON, quiet, dashboard and maintenance modes. Keep parsing, prompts, tables, styling and exit-code handling local. Help, completion, version and config-only setup can run without a vault. |
| Desktop UI | The Tauri bridge calls the selected vault's daemon and relays its change stream through `vault://changed`. Browser dev uses guarded loopback. Vault switching follows the call and event rules below. Closing a window only releases its connections. |
| Local MCP | `shards-mcp` speaks stdio JSON-RPC, binds the selected vault and tool profile at initialization, and dispatches through the daemon with per-request actor context. Existing tool schemas, results, errors and profile exclusions stay stable. |
| Harness | Hooks retain native receipts and approval handling. Vault checks and actions use the same daemon, config and identity as MCP. A failed hook reports the socket and recovery action within its five-second budget. |
| Watch | `shards watch` holds a lease on the daemon’s maintenance loop until interrupted or disconnected, including when no files change. One-shot maintenance releases its lease after the run. One watcher owns filesystem invalidation and reconciliation for a vault. |
| Server (not built) | `shards-server` serves hosted MCP from its own synced copy. A linked daemon syncs tasks with it. A disconnected laptop does not block remote calls. Hosted requests cannot enable local UI tools or assume the daemon operator's identity. |
| Existing private remote MCP | The current Rust gateway enforces local grants. Migrating execution to the daemon requires preserving principal-bound authorization, scope and visibility through dispatch. |

## Request behavior

- Bind every call to its vault, actor, profile and config revision. The [binding contract](tech-resident-core-lifecycle/binding-contract.md#changes-to-the-bound-configuration) governs changes through CLI, UI and external editing. Concurrent callers may have different actors.
- On UI vault switch, suspend new vault actions and retain pending drafts keyed to the old vault. Validate the new binding and subscribe, then atomically switch the call target and event subscription before resuming. Discard old events and late replies from the new view. An earlier switch that finishes late cannot override a newer selection. If connection fails, show the error and keep the original selection or keep actions suspended until recovery. Reconcile in-flight writes in their original vault.
- Replies carry structured results and existing domain errors. Human rendering stays in the CLI.
  Keep machine output, exit codes, prompts and selection semantics compatible through the migration.
- A missing daemon binary or failed start reports how to repair the install. A wrong vault, denied
  request or version mismatch fails closed. Legacy `SHARDS_CORE=off` cannot enable direct vault access
  under the target contract. A pinned endpoint suppresses local discovery and spawning.
- A client may retry a connection once if no request bytes were sent. If a mutation might have
  started, report `outcome_unknown` and re-read to reconcile. Never replay it automatically.
- A dropped MCP connection ends the affected call. A later call can reconnect to the same vault
  and profile. An initialized local MCP session holds a live lease until disconnect; its adapter releases it on EOF or death. The UI holds its lease through its event subscription. A reconnecting UI invalidates its queries, refetches committed data and keeps drafts.
- The daemon refuses incompatible protocol or binary major versions, naming both versions and the
  recovery action. Compatible clients [discover available features](tech-resident-core-compatibility.md#discovering-operations) before using optional operations or inputs.
- A call that finds all eight slots taken is refused with `core_busy` before any work. The CLI
  sends it again until its deadline, mutations included, since nothing was started.
- A wedged read returns `core_timeout` (exit 1). Domain errors retain existing codes. A network
  scope refusal is `scope_denied` (exit 2). The operator can inspect or stop the daemon through
  `shards daemon status` or `shards daemon stop`.

The daemon owns enabled periodic jobs, with the existing configured cadence, serialization and wake conditions. An active run keeps the process alive. Continuous scheduled service requires an explicit keep-running policy.

See the [rollout gates](../../flows/delivery/plan-resident-core-rollout.md) for what is implemented today.
