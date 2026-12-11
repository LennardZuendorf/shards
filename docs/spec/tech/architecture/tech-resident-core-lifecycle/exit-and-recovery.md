---
type: tech
applies: "**"
updated: 2026-12-10
---

# Idle exit and recovery

The default is **300 s** of inactivity. A live UI event subscription, initialized local MCP
session, foreground `shards watch` subscription, active background job or in-flight call prevents idle exit. Dropping the connection
releases its lease, including on client death. A health probe or an unrelated idle socket cannot
keep the daemon alive. Once the last lease or work item ends, the idle interval starts.
Foreground watch keeps its lease even through a quiet vault until interruption or disconnect. A
one-shot watch releases its lease on completion. Under the default policy, verify a quiet watch
survives beyond 300 s, receives the next edit, then exits on interrupt. With all other leases
released, verify the daemon exits after another 300 s of inactivity.

An operator can keep the vault daemon available with the existing zero-idle-timeout policy
(`[core].idle_timeout_s` or `SHARDS_CORE_IDLE_TIMEOUT`). Keep-running applies across client exits.
Ordinary UI launch never permanently pins the daemon. A remote reachability requirement needs an
available vault machine and running daemon. Closing the UI never requests shutdown.

On clean exit the daemon stops accepting calls, drains, removes the socket, its client token,
per-launch loopback token and manifest under the flock and releases the lock using the inode check.
The persistent network credential `core.token` survives idle exit and shutdown. A new local client
can reclaim a stopped daemon through the [spawn protocol](spawn.md).

## Recovery

- Missing daemon: attempt demand-start. Failed start or missing binary: surface an actionable
  installation/startup error. A held lock with no healthy endpoint after the two-second readiness
  budget reports `core_spawn`, naming the log path and owner pid when known.
- After a crash the kernel releases the flock. The next winner clears stale state only after
  acquiring it and confirming the endpoint is stale. Never remove a live owner's socket or lock.
- A connected daemon that stops answering reads yields `core_timeout` and recovery details.
  A mutation that might have executed yields `outcome_unknown`; re-read before further action.
- `shards daemon status` inspects the lock and endpoint without waking the daemon. `shards daemon
  stop` requests authenticated local shutdown, respecting in-flight work. Signal a pid only when
  identity and the held vault lock are verified. Version mismatch never authorizes killing another
  client's daemon. A kept-running daemon may need an explicit stop after an upgrade.
