---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — exit and recovery
## Idle exit
Default 300 s with zero in-flight calls and zero attached clients; every request resets it. The
desktop starts the core with `--pin` and stops it on quit; pinned is the app's long-running
choice, not a service. On exit the core removes socket, token and lock and releases the lock
through `Drop` plus the inode check.

**Invariant 1, restated: no process is required, and no spawned process is permanent.** A pinned
desktop core is the exception the app already had; it is not a daemon.
## Stale state and crashes
- **Dead pid or aged lock.** `acquire` reclaims under `flock` and re-checks the inode; a blind
  unlink is forbidden. The log is `~/.shards/run/shards-<hash12>.core.log`, truncated at spawn.
- **Stale socket.** Unlink only after the lock is held and a connect is refused; never while the
  lock is live.
- **`SIGKILL`/crash.** Leaves lock, socket and token; the next consumer reclaims, unlinks the
  refused socket and spawns with a new token.
- **Wedged core.** The 5 s client wall clock turns a hang into exit 1; recovery is
  `shards core stop` then retry, never an in-command restart.

`shards core status|stop` answer from the lock and socket. `stop` asks the core to shut down over
the authenticated socket, and signals the pid only when the socket cannot answer and the lock
still belongs to this vault, so a recycled pid is never killed.
