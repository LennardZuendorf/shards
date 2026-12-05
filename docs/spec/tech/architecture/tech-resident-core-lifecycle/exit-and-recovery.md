---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — exit and recovery
## Idle exit
Default **300 s** with no `/api/call`, no `/api/events` subscriber and `in_flight: 0`; an open but idle connection does **not** keep it alive, and every
request resets the clock. `[core].idle_timeout_s` / `SHARDS_CORE_IDLE_TIMEOUT`; `0` means never (app-supervised `--pin`, `shards watch`). The desktop
starts the core with `--pin`, which means *no idle exit*, not *killed with the app*: a pinned core is shared, so the app may spawn it and never stops it —
quitting leaves it serving until idle ([consumers](../tech-resident-core-consumers.md)). On exit the core stops accepting, drains, removes **the socket,
its client token and the manifest** under the flock and exits 0, releasing the lock through `Drop` plus the inode check.

`core.token` is **not removed**: it is the persistent network credential and must survive idle exit and `--shutdown`, or a remote tailnet consumer could
not reconnect after the first idle window. Only network-token rotation replaces it, and the per-launch loopback dev token (`core.http-token`) dies with
its listener. A connect that races the exit re-runs the spawn protocol once ([spawn](spawn.md)), so idle exit is never an error.

**Invariant 1, restated: no process is required, and no spawned process is permanent.** That daemon was *installed*, *required* and *supervised
independently of demand*: commands broke when it was down and state could diverge. This core caches nothing, is started by the consumer that needs it,
stops itself when unused, and `shards init` still installs no process, no login item and no supervisor. A pinned desktop core is the exception the app
already had; it is not a daemon.
## Absent, wedged, killed
- **Absent** (no socket, lock or manifest): spawn per protocol, never a user-visible error. **Lock held, no socket after the 2 s budget:** `core_spawn`
  naming the log path and owner pid.
- **Dead pid.** The winner clears the previous core's state only once it holds the lock; a blind unlink is forbidden. The log is `<state-dir>/core.log`,
  truncated at spawn. **Stale socket.** Unlink only after the lock is held and a connect is refused; never while the lock is live.
- **Wedged core** (connect ok, no reply): `core_timeout` after the call deadline, naming the socket, the pid and `shards core stop` — which calls
  `shards-host --shutdown` — and never auto-killed. **`SIGKILL`/crash:** the kernel releases the flock and the refused socket file is left behind, so the
  next call respawns and removes the orphan under its own flock.

`shards core status|stop` answer from the lock and socket. `stop` asks the core to shut down over the authenticated socket, and signals the pid only when
the socket cannot answer and the lock still belongs to this vault, so a recycled pid is never killed.
