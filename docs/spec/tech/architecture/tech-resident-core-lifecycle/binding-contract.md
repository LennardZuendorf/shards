---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — binding contract
The resident core is a mode of `shards-host`, not a behaviour every host acquires.

- **Who binds.** Only a process running as the vault's resident core binds the per-vault socket. It binds exactly one, `<state-dir>/core.sock` (0600, in a
  0700 directory), takes `core.lock` before it binds or answers, so listening and being the single writer are one act, not two, and keeps its manifest,
  log and persistent network token in that directory ([state dir](#state-dir)).
- **What a plain invocation does.** A plain `shards-host` — no core mode requested — is the
  standalone TCP host the desktop, Vite dev and harness use today: it serves TCP on its port with
  its token file, creates no socket, takes no core lock and writes no core state. It is not a core,
  and no consumer may treat it as one. Those callers keep their behaviour unchanged.
- **When.** A core binds during start, after winning the lock and before it answers `GET /api/health`.
  A clean exit removes the socket and manifest only and releases the lock; the log stays and is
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
0600: `core.sock`, `core.lock`, `core.json` (pid, version, protocol, socket, listener, started_at, vault, in_flight), `core.token` (the persistent network
bearer — [threat model](../tech-resident-core-network-threat-model.md)), `core.log`. A consumer derives the key from its own config, so "which core" is
never a guess and a call can never address a second vault. Every other note in this set names paths relative to this directory and none restates it.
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

**State at decision (2026-12-05), resolved.** The merged service code (#180) implements the mode and binds `<state-dir>/core.sock`, keyed by 16 hex
characters: that layout is the contract above. The phase-0 client (#176), which still reads `~/.shards/run/shards-<hash12>.core.sock` and requires a
token, is the outlier that must follow it — a code fix, not a second decision.
