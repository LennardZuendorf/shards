---
type: tech
applies: "**"
updated: 2026-12-28
---

# Shared local daemon

One `shards-daemon` serves the selected vault. It runs the existing Rust domain code for every
Shards vault read or write, watches the configured space roots and emits local invalidations.
Markdown and assets remain authoritative. External editors continue to work on those files.

```text
UI / CLI / local stdio MCP  ── local IPC ────────────────┐
                                                        ▼
                                                shards-daemon ── Rust core ── vault
                                                        │ task sync (outbound HTTPS)
Hosted MCP client ── HTTPS ── shards-server ── Rust core ── server volume  (not built)
```

Local demand starts the daemon once per vault. Closing the window or ending an MCP session
releases only that client's connection. A live MCP session, UI event subscription or in-flight operation keeps the daemon
available. An operator can keep it running for background work or remote access.

| Boundary | Contract |
|---|---|
| Startup, locks, idle exit, recovery | [Binding](tech-resident-core-lifecycle/binding-contract.md), [spawn](tech-resident-core-lifecycle/spawn.md), [recovery](tech-resident-core-lifecycle/exit-and-recovery.md) |
| Local endpoints and optional tailnet transport | [Transport](tech-resident-core-transport.md), [network threat model](tech-resident-core-network-threat-model.md) |
| UI, CLI, MCP, harness and future service | [Consumers](tech-resident-core-consumers.md), [call API](tech-resident-core-api.md) |

## Remote service

`shards-server` provides hosted MCP from its own synced copy of the tasks
([hosted hub](../../decisions/hosted-hub.md)). It authenticates each remote client and runs the
Rust core with that caller's authority. Remote calls do not need a reachable vault machine. The
local milestone needs no server, network listener, account or replica.
The private MCP adapter and gateway are an existing, separately gated integration. Its grants,
revocation and object-level authorization must survive any migration to daemon dispatch. Both retire after
hub acceptance. The
optional single-operator tailnet credential cannot represent multiple hosted users.

## Migration and acceptance

The checkout has the shared client, host socket, demand-spawn machinery and forwarding for
a subset of CLI JSON requests. The ordinary CLI still executes other commands directly, stdio MCP
constructs its own dispatcher, and Tauri embeds its host. The five-minute idle exit and session leases remain acceptance gates. The [rollout](../../flows/delivery/plan-resident-core-rollout.md)
tracks their migration and daemon packaging. Internal crate names and existing wire identifiers
can remain stable while the installed service becomes `shards-daemon`.

The first milestone passes when a local MCP client claims a task, an open UI refreshes and the
ordinary CLI reports the same claim through the same daemon. Closing the UI leaves the MCP client
usable. External Markdown edits become visible through the same watcher. See the [decision](tech-core-service-decision.md).
