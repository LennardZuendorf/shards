---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — lifecycle
Demand-spawned, single-instance, version-checked and idle-exiting. This keeps invariant 1 honest:
a core exists only while a consumer needs it.
## Spawn
A consumer resolves vault and config as the CLI does, then probes the per-vault socket. No healthy
answer: it takes the singleton lock, spawns the sibling `shards-host` detached (`stdin` null,
output to the core log), and polls `GET /api/health` for up to 2 s. A simultaneous loser waits for
the winner instead of spawning; two consumers never produce two cores.

No `shards-host` binary, or a lock held by `shards watch`, means no core can exist: the consumer
uses the linked core and prints one stderr notice; it does not retry mid-command. `shards init`
installs no login item and starts no process. Distribution must ship `shards-host` beside
`shards`; a CLI-only install stays linked.
## One instance per vault
The core holds the existing per-vault watch lock for life:
`$XDG_RUNTIME_DIR/shards-<hash12>.watch.lock`, else `~/.shards/run/`, where `<hash12>` is the
first 12 hex characters of the SHA-256 of the canonical vault path. It reuses `storage::acquire` —
`O_EXCL`, `flock`, pid, TTL and `(dev, ino)` compare-and-swap reclaim — not a second lock.

- A second core, or `shards watch`, exits 4 and names the pid holding the lock.
- The core owns the watcher and interim Todoist loops; long-running `shards watch` cannot coexist.
- Socket, token and log names use the same vault digest. Every reply states the vault it served;
  a mismatch is an error, never a silent cross-vault answer.
## Version handshake
Every request carries `x-shards-protocol: 1`, `x-shards-client: <semver>` and
`x-shards-vault: <hash12>`; `GET /api/health` answers
`{status, version, protocol, vault, pid, idle_exit_in}`.

- Same `protocol` integer is compatible. Additive fields and new tools do not bump it; a renamed
  tool, a new required argument or a changed error shape does.
- A mismatch is HTTP 409 `version_mismatch` naming both versions and the fix
  (`shards core stop`, then retry). The client never auto-kills a core and never falls back.
- A semver major mismatch is refused even when the protocol integer matches.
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
