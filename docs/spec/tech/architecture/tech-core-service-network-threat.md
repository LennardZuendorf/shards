---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — network threat model

Written **before** any network code. This is the tailnet listener, not `shards-server`: it has one bearer credential and no per-actor isolation, and it must never be mistaken for the multi-tenant surface. Transport rules: [transport](tech-core-service-transport.md) · standing model: [security model](tech-security-model.md).

## What changes when the core is not local

| | Local (UDS, loopback) | Tailnet listener |
|---|---|---|
| Trust basis | Same user; kernel-checked peer credentials | One bearer token held by machines the operator chose to enrol |
| Identity (invariant 7) | A spelling convention | Still a spelling convention — the token authenticates a **machine**, never an actor, so `owner`/`claimed_by` stay caller-supplied |
| `private` memories | Courtesy filter, same user can read them | **Not protected.** The filter is not an authorization boundary, and a token holder reads them |
| Blast radius of a stolen credential | One local process | The vault: every agent tool, every space, including delete |

**Stated plainly:** exposing the core on the tailnet grants the full agent tool surface over that vault to every holder of one token, minus the refusals below. Do not expose a vault whose contents you would not hand to the peer machines.

## Bind rule — refuse to be exposed anywhere else

- Loopback (`127.0.0.0/8`, `::1`) always allowed. A non-loopback bind is allowed only on the tailnet ranges (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`) and only when a token file exists with mode 0600 — authentication is a precondition of binding, not a follow-up.
- Any other address (LAN, public, `0.0.0.0`) is **refused at start-up** with the reason: it would carry a bearer token in plaintext outside WireGuard, and TLS is out of scope. There is no flag that overrides this in this slice; adding one is a new decision.

## Enumerated threats and controls

| # | Threat | Control |
|---|---|---|
| 1 | Token read off disk on a peer | Network token is a **persistent** 0600 value in the vault's state dir, **surviving idle exit and `--shutdown`** (stable so remote consumers survive a restart; only `shards-host --rotate-token` replaces it), never logged; the loopback dev token stays per-launch as today; `SHARDS_CORE_TOKEN`/`_FILE` on the client so it need not be shared over a home directory |
| 2 | Token guessed or brute-forced | 32 random bytes, constant-time compare, process-local failure counter with 1 s → 30 s exponential backoff, refused attempts logged without the value |
| 3 | Plaintext sniffing | Refused by the bind rule; wire is WireGuard between tailnet peers |
| 4 | Forged `Tailscale-User-*` headers | **Never trusted** on a directly bound listener: any peer can forge them. Not read at all in this slice; they could only ever become an audit label behind `tailscale serve` (see Later) and never an authorization input or the actor |
| 5 | Browser page reaching the core (CSRF, DNS rebinding) | Any `Origin` is refused 403 on the network listener; `Host` must be in the allowlist (bind IP, tailnet DNS name, `localhost:port`); no CORS headers exist |
| 6 | Cross-vault access | The listener binds to one vault at start; the URL *is* the vault, and no argument can select another. Args stay sandboxed and absolute paths stripped as today |
| 7 | UI actions over the wire | `host_*` tools answer **404** on the network listener — they are UI-only and never dispatched remotely |
| 8 | Duplicate writes from a retried call | Clients never retry a mutating call after the body is sent (transport rule). No idempotency keys yet — a retried create can duplicate; tracked as a later item |
| 9 | Resource exhaustion | Body ≤ 16 MiB, 8 concurrent calls with a 1 s queue deadline then 503 `core_busy`, 10 s read / 60 s mutation watchdog; auth checks are bounded before any blocking work |
| 10 | Destructive verbs as a bypass | No verb is added or elevated. Deletes still move to the Trash and still refuse when it is unreachable; nothing gains a network-only path |

## What the listener refuses

`host_*` tools · `/api/events` (SSE stays local-only in this slice) · `/api/shutdown` (local-only; a remote peer must not stop the core) · any `Origin` · a non-allowlisted `Host` · bodies over 16 MiB · non-JSON · an unknown tool name · a `protocol` it does not implement. A refusal is always an error envelope with a `kind` and `code`, never a bare status.

## Accepted residual risk

A compromised peer machine, and a token copied to a machine the operator did not intend, are out of scope: the core cannot see peer identity. Tailnet ACLs must restrict which users/tags reach the port — that is the operator's control, and the core documents it rather than pretending to enforce it.

## Later, explicitly not now

Per-actor tokens and scopes (that is `shards-server`), idempotency keys for writes, SSE tailing over the network, and Tailscale identity headers as audit labels behind `tailscale serve`.

Parent: [Section index](README.md).
