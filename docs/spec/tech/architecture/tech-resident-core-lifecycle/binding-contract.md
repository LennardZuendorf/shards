---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — binding contract
The resident core is a mode of `shards-host`, not a behaviour every host acquires.

- **Who binds.** Only a process running as the vault's resident core binds the per-vault socket. It binds exactly one, the client contract path
  `~/.shards/run/shards-<hash12>.core.sock` (0600, in a 0700 run directory), and writes `shards-<hash12>.core.token` (0600) beside it for the shared
  client. It takes `core.lock` before it binds or answers, so listening and being the single writer are one act, not two, and keeps its manifest, log,
  loopback token and persistent network token in the keyed state dir ([state dir](#state-dir)).
- **What a plain invocation does.** A plain `shards-host` — no core mode requested — is the
  standalone TCP host the desktop, Vite dev and harness use today: it serves TCP on its port with
  its token file, creates no socket, takes no core lock and writes no core state. It is not a core,
  and no consumer may treat it as one. Those callers keep their behaviour unchanged.
- **When.** A core binds during start, after winning the lock and before it answers `GET /api/health`.
  A clean exit removes the socket, its token and the manifest only and releases the lock; the log stays and is
  truncated at the next spawn, and the persistent network token survives. A crash leaves its state
  for the next consumer to reclaim ([exit and recovery](exit-and-recovery.md)).
- **How the mode is requested.** Explicitly: the host is started as the core. Today that is
  `shards-host --service` — the trigger that binds the socket and takes the lock; the contract is the
  mode, not the spelling of the flag.
- **Acceptance.** A reviewer reading only this document can state the contract — who binds what,
  when, under which conditions, and what a plain invocation does — without opening code, and the
  decision below states explicitly what the losing option would have cost.
## State dir
Key = first 16 hex of `sha256(canonical vault path)`; dir `$XDG_RUNTIME_DIR/shards/<key>/` when set, else `~/.shards/run/<key>/`. Directory 0700, files
0600: `core.lock`, `core.json` (pid, version, protocol, socket, listener, started_at, vault, in_flight), `core.http-token` (loopback listener only),
`core.token` (the persistent network bearer — [threat model](../tech-resident-core-network-threat-model.md)), `core.log`. The socket is the client
contract path `~/.shards/run/shards-<hash12>.core.sock`, its 12 hex the first of that same digest, with `shards-<hash12>.core.token` beside it, so the
client and the core cannot drift. A consumer derives both from its own config, so "which core" is never a guess and a call can never address a second vault. Every other note in this set names paths relative to one of the two and none restates them.
## Decision: opt-in, not default-bind
**Chosen 2026-12-05: opt-in.** The socket exists only when the host is started as the core; a plain
invocation stays the TCP host it is today. The reason in one line: a core is a lifecycle, not a
listener — it holds the vault lock and owns idle exit — so default binding would silently turn every
current caller into a single-instance, lock-holding, self-exiting core before any of them is migrated.

**What the losing option would have cost.** Default-bind has two coherent forms, and both are worse:

- *Bind without the lock.* Two hosts can serve one vault and the one-writer invariant becomes false.
  The socket would then prove only "a host is listening", not "this is the vault's core".
- *Bind with the lock.* Every host becomes a core, so the desktop's supervised host and a CLI-spawned
  core contend for one lock: whichever starts second fails to serve instead of connecting to the
  first, which breaks the desktop until phase 5 can pass `--pin`. A plain host would also inherit
  idle exit and disappear under the app after 300 s, and a TCP-only caller would start failing
  whenever another process holds the vault's lock. Phase 1 would have to carry phase 2's lock,
  cleanup and reclaim work to avoid leaving core state behind, contradicting phase 1's
  "TCP unchanged".

Opt-in's cost is bounded and named: the spawner must ask for the core, and a host started another way
is not a core. [Spawn](spawn.md) states that consequence exactly; it is not left to a flag name.

**State at decision (2026-12-05), resolved.** #181 named the client path as the contract and #183 bound the core there: the socket is
`~/.shards/run/shards-<hash12>.core.sock` with its token beside it, and the keyed state dir keeps the lock, the manifest and the logs. The earlier
`<state-dir>/core.sock` spelling is retired as the outlier; that is a path fix, not a second decision.
