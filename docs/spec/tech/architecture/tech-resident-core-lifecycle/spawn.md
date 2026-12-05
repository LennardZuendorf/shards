---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — spawn and single instance
## Spawn
A consumer resolves vault and config as the CLI does, then probes the per-vault socket. No healthy
answer: it takes the singleton lock, starts the sibling `shards-host` as the core — the same
`--config` and `--vault` it just probed, plus the core mode (`--service` today) — detached (`stdin`
null, output to the core log), and polls `GET /api/health` over the socket for up to 2 s. A
simultaneous loser waits for the winner instead of spawning; two consumers never produce two cores.

A `shards-host` started any other way is not a core: it holds no core lock and creates no socket,
whatever it answers on TCP. "A `shards-host` process exists" is therefore not evidence of a core; the
lock and the socket are. If the socket does not answer and the lock is free, no core exists and the
consumer spawns one, even when a standalone TCP host answers on the port. If the lock is held, the
consumer waits for the winner's health instead of spawning. Until the desktop passes the core mode
(phase 5), its supervised host is such a standalone host and must not be read as the core.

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
