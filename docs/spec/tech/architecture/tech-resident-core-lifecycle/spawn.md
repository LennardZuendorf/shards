---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — spawn and single instance
## Spawn
1. Resolve vault and config as the CLI does, then connect to the core socket; connected → handshake (`GET /api/health` + `x-shards-protocol`), then call.
2. Absent or refused → take `core.lock` non-blocking. Won: spawn **`shards-host --service`** (the trigger that makes a process bind the socket and take
   the lock) with the vault the consumer resolved (`--vault <canonical path>`, plus `--config <path>` when one was in play), detached (own session,
   stdin `/dev/null`, stdout/stderr to `core.log`), then poll readiness. Lost: another consumer is already spawning; poll the same readiness condition —
   two consumers never produce two cores.
3. Readiness budget **2 s**, poll **5 ms** — ~100× the measured 17.9 ms start-to-health ([budgets](../tech-performance-budgets.md)). Ready means the
   socket accepts a connection and health reports our `protocol`.
4. Timeout → kill only the child this process spawned, never one it did not and never one mid-request; clear its state only while holding `core.lock`;
   fail `core_spawn`, naming the log.

A `shards-host` started any other way is not a core: it holds no core lock and creates no socket, whatever it answers on TCP. "A `shards-host` process
exists" is therefore not evidence of a core; the lock and the socket are. If the socket does not answer and the lock is free, no core exists and the
consumer spawns one, even when a standalone TCP host answers on the port; if the lock is held, the consumer waits for the winner's health instead of
spawning. Until the desktop passes the core mode (phase 5), its supervised host is such a standalone host and must not be read as the core.

No `shards-host` binary, or a `shards watch` process holding the watch lock the core needs to be the sole watcher, means no core can exist: the consumer
uses the linked core and prints one stderr notice; it does not retry mid-command. `shards init` installs no process, no login item and no supervisor.
Distribution must ship `shards-host` beside `shards`; a CLI-only install stays linked.
## One instance per vault
`core.lock` is held `flock(LOCK_EX|LOCK_NB)` for the process lifetime: the kernel releases it on death, so there is no stale-pid heuristic and no TTL
that could reap a healthy core. Entity locks (`storage::lock`, O_EXCL + pid + TTL) are **not** reused for it, and the per-vault watch lock stays
`shards watch`'s — the core owns the watcher and interim Todoist loops, so a long-running `shards watch` cannot coexist with it.

- **Loser semantics.** Neither loser serves, and neither removes anything it does not own (inode CAS; no pid heuristic). A **consumer** that loses the
  spawn race polls the readiness condition and proceeds as a client. A **`--service` invocation** that loses prints the owner pid from the manifest and
  exits 0 — it never turns into a client.
- Every reply states the vault it served; a mismatch is an error, never a silent cross-vault answer. Paths are named by the
  [binding contract](binding-contract.md).
## Version handshake
Every request carries `x-shards-protocol: 1`, `x-shards-client: <semver>` and `x-shards-vault: <key>`; the manifest and health carry `version`, the
integer `protocol` and the vault key. Same `protocol` integer is compatible: additive fields and new tools do not bump it; a renamed tool, a new required
argument or a changed error shape does.
- A protocol or semver-major mismatch is refused 409 — `protocol_mismatch` for the integer, `core_version_mismatch` for the major — naming both versions
  and the fix (`shards core stop`, then retry). The client never auto-kills a core and never falls back.
- A mismatch is never repaired by killing the pid: another consumer may be mid-call. Idle exit heals it, so after an upgrade the next call works once the
  old core retires — the window is bounded by the idle timeout, not a manual restart. Early retirement only through the authenticated `POST /api/shutdown`
  while health reports `in_flight: 0`; the client then waits for the flock and spawns its own ([exit](exit-and-recovery.md)).
