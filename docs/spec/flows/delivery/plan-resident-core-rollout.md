---
type: flow
updated: 2026-12-10
---

# Shared vault daemon rollout

The first milestone is one installed `shards-daemon` serving the desktop UI, ordinary CLI and local MCP for the same vault. A user can start with any surface. The [daemon design](../../tech/architecture/tech-resident-core-design.md) and [consumer contract](../../tech/architecture/tech-resident-core-consumers.md) govern dispatch, permissions and lifecycle.

## Starting point

Source inspected at `351b484`. These are implementation facts. The acceptance gates below still need to run against the integrated candidate.

| Existing path | Reuse and remaining work |
|---|---|
| Local service | `src/core_client.rs`, `src/core_spawn.rs` and `crates/shards-host` implement per-vault connection, demand-spawn, locking, health and shutdown. Tests cover concurrent starts and crash recovery. Health reports a 300 s idle budget. Implement and exercise actual idle exit and keep-alive. |
| Lifecycle CLI | The hidden `shards daemon start/stop/status` in `src/cli/admin.rs` uses the old watch lock. `start` cannot launch the service and `stop` can signal the watcher. Host flags `--print-endpoint` and `--shutdown` operate on the resident service. Diagnostics advertise `shards core stop/status`, which the CLI parser does not register. |
| CLI dispatch | `src/cli/forward.rs` forwards eligible non-quiet JSON verbs. Other output modes, unsupported arguments, `SHARDS_CORE=off` and a missing host can select linked execution. |
| Local MCP and desktop | Stdio builds a dispatcher in `src/mcp/mod.rs` (also used by harness MCP mode). Tauri creates an embedded `Host` at startup and on vault switch. The browser development host already provides calls and events. |
| Distribution | CLI release and desktop staging currently package `shards` and `shards-mcp`. The spawner looks for `shards-host`. Renaming the executable, packaging it and updating discovery are implementation work. |
| Remote MCP | The private Node adapter and Rust gateway implement a separate local-source path. The gateway calls a dispatcher in its own process. Its [loopback receipt and outstanding deployment gates](plan-private-mcp-deployment-acceptance.md) do not establish daemon integration. |

## Local delivery gates

1. **Lifecycle and distribution.** Build and package the matching `shards-daemon` for each supported installation path, including CLI-only installs and desktop bundles. Discover it from installed clients on a clean machine. Replace the watch shim with a visible `shards daemon start|status|stop`, update diagnostics and verify it never stops an unrelated watcher. Race independently launched surfaces, check one owner per vault, crash recovery, graceful stop, five-minute idle exit and explicit keep-alive. Run the [installed mixed-version upgrade cases](plan-daemon-upgrade-acceptance.md), including capability discovery, in-flight MCP work and an operator-initiated restart.
2. **CLI parity.** Route every vault operation through that daemon, including dashboard reads, watch/reindex, human, quiet and JSON modes and CLI-only arguments. Keep help, completion, version, terminal rendering and config-only setup local. Compare output, exit codes, identity and stored bytes against existing fixtures. With the daemon unavailable or rejecting a request, verify a visible error and no independent vault access. Reconcile a timed-out mutation by reading its outcome. Exercise a slow ranked search that exceeds the ordinary read deadline and returns builtin results after the indexed timeout. Run reindex beyond the ordinary mutation watchdog with its 600 s per-ingest budget and a positive timeout override. Verify that the CLI waits for the final report and a disconnect after admission cannot dispatch a second job.
3. **MCP and harness.** Route stdio and the native plugin through the same daemon. Keep per-session tool profiles, actors, RPC schemas and harness deadlines. Test concurrent callers and a disconnect after dispatch without replaying the mutation. Check a packaged plugin can discover the matching daemon in its supported installation.
4. **UI.** Connect the desktop call and event bridges to that service on startup and vault switch. Keep UI-only capabilities on the trusted local UI path. Test live changes, correct selection of a second vault, reconnect and actionable service errors through the native shell.
5. **Accept the first milestone.** Start UI, CLI and local MCP independently against one clean vault. Confirm the same daemon identity serves all three. Claim a task through MCP, observe the claim in the open UI without manual refresh, and read the same task and actor with ordinary and JSON CLI output. Edit its Markdown with an external editor and observe the change. Quit the UI, then make another successful call in the same MCP session. Stop or break the daemon and verify no client silently accesses the vault or replays an uncertain write. Run a 24 h soak including idle exit and restart.

Test config changes via CLI, UI and external replacement during concurrent reads. Verify a consistent request snapshot, recovery from invalid config, explicit rebind for changed roots, rejection of a competing config, and late events or replies during rapid UI vault switches. Hold a quiet foreground watch over 300 s, deliver an edit, interrupt it and verify default idle exit after the final lease ends.

## Remote delivery gate

After local acceptance, `shards-server` can provide the authenticated hosted MCP endpoint and send authorized requests to the reachable vault daemon. Test scoped actor/space restrictions and revocation end to end, refusal of UI-only tools, and the offline-vault response with the host asleep or disconnected. Remote access stays opt-in. The [network threat model](../../tech/architecture/tech-resident-core-network-threat-model.md), applicable deployment acceptance and feature 19 gates apply before release. Sync replicas, billing and offline writes have separate delivery gates.

Parent: [Section index](README.md).
