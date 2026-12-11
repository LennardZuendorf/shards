---
type: tech
applies: "**"
updated: 2026-12-10
---

# Shared local daemon

One `shards-daemon` serves the selected vault. It runs the existing Rust domain code for every
Shards vault read or write, watches the configured space roots and emits local invalidations.
Markdown and assets remain authoritative. External editors continue to work on those files.

```text
UI / CLI / local stdio MCP  ── local IPC ────────────────┐
                                                        ▼
                                                shards-daemon ── Rust core ── vault
                                                        ▲
Hosted MCP client ── shards-server ── authorized route ──┘  (future)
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

The future `shards-server` provides hosted MCP. It authenticates each remote client and connects to
the appropriate vault daemon with that caller's authority. The local milestone needs no server,
network listener, account or replica. Remote access to local files requires a reachable machine
and daemon. Independent availability from a synchronized replica belongs to the separate sync design.
The private MCP adapter and gateway are an existing, separately gated integration. Its grants,
revocation and object-level authorization must survive any migration to daemon dispatch. The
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
