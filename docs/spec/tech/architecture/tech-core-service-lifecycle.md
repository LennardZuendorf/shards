---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — lifecycle

Demand-spawned: the first consumer that needs a verb starts `shards-host` as a service, every later consumer connects to that process, and it exits when nobody needs it. Decision and reversal: [the decision](tech-core-service-decision.md) · transports: [transport](tech-core-service-transport.md).

## Identity and single instance

- **One core per (user, vault).** Key = first 16 hex of `sha256(canonical vault path)`; state dir `$XDG_RUNTIME_DIR/shards/<key>/` when set, else `~/.shards/run/<key>/`. Dir 0700, files 0600: `core.sock`, `core.lock`, `core.json` (pid, version, protocol, socket, listener, started_at, vault, in_flight), `core.token` (network bearer, persistent — see the threat model), `core.log`. A consumer derives the key from its own config, so "which core" is never a guess and a call can never address a second vault.
- `core.lock` is held `flock(LOCK_EX|LOCK_NB)` for the process lifetime: the kernel releases it on death, so there is no stale-pid heuristic and no TTL that could reap a healthy core. Entity locks (`storage::lock`, O_EXCL + pid + TTL) are **not** reused for it.
- The flock has two kinds of loser, and neither serves: a **consumer** that loses the spawn race polls the readiness condition and proceeds as a client (step 2); a **`--service` invocation** that loses prints the owner pid from the manifest and exits 0 — it never turns into a client. Neither removes anything it does not own (inode CAS); neither trusts a pid heuristic.

## Spawn protocol, client side

1. Connect to `core.sock`; connected → handshake (`GET /api/health` + `x-shards-protocol`), then call.
2. Absent or refused → take `core.lock` non-blocking. Won: spawn `shards-host --service` with the vault the consumer resolved (`--vault <canonical path>`, plus `--config <path>` when one was in play) detached (own session, stdin `/dev/null`, stdout/stderr to `core.log`) and poll readiness. Lost: another consumer is already spawning; poll the same readiness condition — no thundering herd.
3. Readiness budget **2 s**, poll 5 ms — ~100× the measured 17.9 ms start-to-health. Ready means the socket accepts a connection and health reports our `protocol`.
4. Timeout → kill the child we spawned, clear its state under the flock, fail `core_spawn` naming the log path. A client kills only a core it spawned, and never one mid-request.

## Version handshake

- Manifest and health carry the binary `version` and an integer `protocol`. A consumer requires the same `protocol` and an **exact** `version`; otherwise kind `core_version_mismatch` (exit 1) naming both versions and `shards-host --shutdown`.
- A mismatch is never repaired by killing the pid: another consumer may be mid-call. Idle exit heals it, so after an upgrade the next call works once the old core retires.
- Early retirement only through the authenticated `POST /api/shutdown`, and only while health reports `in_flight: 0`; then the client waits for the flock and spawns its own.

## Idle exit — what keeps invariant 1 honest

- Default idle timeout **120 s** with no `/api/call`, no `/api/events` subscriber and `in_flight: 0`. An open but idle connection does **not** keep it alive: a client reconnects on its next call. `[core].idle_timeout_s` / `SHARDS_CORE_IDLE_TIMEOUT`; `0` means never (app-supervised, `shards watch`). On exit: stop accepting, drain, remove **socket + manifest only** under the flock, exit 0. `core.token` is **not removed**: it is the persistent network credential and must survive idle exit and `--shutdown`, or a remote tailnet consumer could not reconnect after the first idle window; only `shards-host --rotate-token` replaces it, and the per-launch loopback dev token dies with its listener. A connect that races the exit re-runs the spawn protocol once, so idle exit is never an error.
- **Why this is not the daemon invariant 1 forbids.** That daemon was *installed*, *required* and *supervised independently of demand*: commands broke when it was down and state could diverge. This core caches nothing, is started by the consumer that needs it, stops itself when unused, and `shards init` still installs no process, no login item and no supervisor. With it down, the next call starts it inside the same command.

## Absent, wedged, killed

- **Absent** (no socket, lock or manifest): spawn per protocol; never an error the user sees. **Lock held, no socket after the 2 s budget**: `core_spawn` naming the log path and owner pid.
- **Wedged** (connect ok, no reply): `core_timeout` after the call deadline, naming socket, pid and `shards-host --shutdown`; never auto-killed. **SIGKILLed**: flock and socket file go with the process, so the next call respawns and removes the orphan under the new flock.

Parent: [Section index](README.md).
