---
type: tech
applies: "**"
updated: 2026-12-10
---

# tech: Resident core — spawn and single instance
## Spawn
1. Resolve the canonical vault and effective configuration. Connect to its endpoint and verify
   the vault, configuration binding and protocol before dispatch.
2. On absence, use the per-vault spawn decision lock. The winner releases it before starting
   the detached daemon with the resolved vault/config, stdin disconnected and output in
   `core.log`. Other clients poll the same endpoint. The daemon's own lifetime flock elects the
   serving instance even if multiple children briefly start.
3. Poll every **5 ms** for up to **2 s**. Ready means the endpoint accepts connections and health
   confirms the intended vault and compatible protocol and version.
4. On timeout, report `core_spawn` and the log. Reclaim only a verified child of this attempt,
   never a daemon with an in-flight call or an unrelated owner. Clean state only under the lock.
   A missing executable requires repairing the installation. Clients never execute the call locally.

The target service executable is `shards-daemon`. Today the spawner searches for `shards-host`
and starts it with `--service`. A standalone legacy TCP host cannot satisfy daemon discovery.
Installers must deliver the matching daemon for every local surface. `shards init` does not
install a login item or a supervisor.

## One instance per vault
`core.lock` is held `flock(LOCK_EX|LOCK_NB)` for the process lifetime: the kernel releases it on death, so there is no stale-pid heuristic and no TTL
that could reap a healthy core. Entity locks (`storage::lock`, O_EXCL + pid + TTL) are **not** reused for it, and the per-vault watch lock remains
distinct from the lifetime lock. The daemon owns the watcher and enabled Todoist loop. Clients attach to it.

**What the guarantee is.** Exactly one core, not exactly one process spawned. Because the spawn decision is released before the child starts, two
consumers that race into the gap between that release and the child's `flock` may both spawn; the core's own `flock` elects exactly one, and the loser
exits 0 without binding a socket. The two-thread race test therefore asserts exactly one core serving the vault, and tolerates a briefly spawned losing daemon that exits.

- **Loser semantics.** Neither loser serves, and neither removes anything it does not own (inode CAS; no pid heuristic). A **consumer** that loses the
  spawn race polls the readiness condition and proceeds as a client. A **daemon process** that loses prints the owner pid from the manifest and
  exits 0 — it never turns into a client.
- Every reply states the vault it served; a mismatch is an error, never a silent cross-vault answer. Paths are named by the
  [binding contract](binding-contract.md).
## Version handshake
Requests carry the supported `x-shards-protocol` and expected `x-shards-vault`. On the socket, `x-shards-client` carries the client semver. On guarded loopback the existing `x-shards-client: 1` browser guard stays in place. The daemon protocol adds a separate `x-shards-client-version` header for the loopback semver check when these clients migrate. Clients validate the version from health on both paths. The manifest and health carry `version`, the
integer `protocol` and the vault key. Same `protocol` integer is compatible: additive fields and new tools do not bump it; a renamed tool, a new required
argument or a changed error shape does.
- A protocol or semver-major mismatch is refused 409 — `protocol_mismatch` for the integer, `core_version_mismatch` for the major — naming both versions
  and the fix (`shards daemon stop`, then retry). The client never auto-kills a core and never falls back.
- A mismatch is never repaired by killing the pid: another consumer may be mid-call. Clients reconnect after the old daemon exits. A kept-running or continuously used instance may require a deliberate operator stop. Early retirement only through the authenticated `POST /api/shutdown`
  on explicit operator request. The daemon checks for in-flight work at shutdown admission. Once the old process releases the lock, the next starter uses its installed daemon. See [exit](exit-and-recovery.md) and [mixed-release recovery](../tech-resident-core-compatibility.md#replacing-the-running-daemon).
