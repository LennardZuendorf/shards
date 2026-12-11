---
type: tech
applies: "**"
updated: 2026-12-10
---

# tech: Resident core — network threat model
Written **before** any network code. This is the tailnet listener, not `shards-server`: it has one bearer credential and no per-actor isolation, and it
must never be mistaken for the multi-tenant surface. A network-visible write-capable core is a different threat model from a local one: locally the
boundary is the uid, on the tailnet it is a bearer token plus whatever Tailscale ACLs the operator configured. [Transport](tech-resident-core-transport.md).
## Assets and attacker classes
Assets: vault contents, write authority, the network token, and the tailnet reachability itself. Attackers considered: a tailnet member without the
token; a tailnet member who stole or guessed a token; a compromised device on the tailnet; another local user on the core's machine; a web page in a
local browser; and a compromised agent that can already run commands as the user — that last one bounds the whole exercise.
## What changes when the core is not local
| | Local (socket, loopback) | Tailnet listener |
|---|---|---|
| Trust basis | same user; kernel-checked peer credentials | one bearer token held by machines the operator chose to enrol |
| Identity (invariant 7) | a spelling convention | one operator principal fixed by token configuration; caller identity overrides are refused |
| `private` memories | courtesy filter; the same user can read them | **not protected**: the filter is not an authorization boundary, and a token holder reads them |
| Blast radius of a stolen credential | one local process | agent operations and data allowed by the token's configured scopes |
**Stated plainly:** exposing the core on the tailnet grants the configured scope over that vault to every holder of that token. Do not expose a vault whose contents you would not hand to the peer machines.
## Bind rule — refuse to be exposed anywhere else
Loopback (`127.0.0.0/8`, `::1`) is always allowed. A non-loopback bind is allowed only on the Tailscale ranges (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`)
and only when a token file exists with mode 0600 — authentication is a precondition of binding, not a follow-up. Any other address (LAN, public,
`0.0.0.0`) is refused at start-up with that reason, because it would carry a bearer token in plaintext outside WireGuard and TLS is out of scope. There
is no flag that overrides this in this slice; adding one is a new decision. The core never widens the bind as a fallback.
## Enumerated threats and controls
| # | Threat | Control |
|---|---|---|
| 1 | Token read off disk on a peer | a **persistent** 0600 token in the vault's state dir, **surviving idle exit and `--shutdown`** so remote consumers survive a restart; never logged; `SHARDS_CORE_TOKEN`/`_FILE` on the client so the home directory need not be shared |
| 2 | Token guessed or brute-forced | 32 random bytes, constant-time compare, a process-local failure counter backing off 1 s → 30 s, and refused attempts logged without the value |
| 3 | Plaintext sniffing | refused by the bind rule; the wire is WireGuard between tailnet peers |
| 4 | Forged `Tailscale-User-*` headers | **never trusted** and, in this slice, not read at all: any peer can forge them. They could only ever be an audit label behind `tailscale serve`, never an authorization input or the actor |
| 5 | Browser page reaching the core (CSRF, DNS rebinding) | any `Origin` refused 403; `Host` must be in the allowlist (bind IP, tailnet DNS name, `localhost:port`); no CORS headers exist |
| 6 | Cross-vault access | the listener binds one vault at start and the URL *is* the vault, so no argument can select another; args stay sandboxed and absolute vault paths stripped |
| 7 | UI actions over the wire | `host_*` tools answer **404** on the network listener — they are UI-only and never dispatched remotely |
| 8 | Duplicate writes from a retried call | clients never retry a mutating call once the body is sent (transport rule); no idempotency keys yet, so a retried create can duplicate — tracked as a later item |
| 9 | Resource exhaustion | body ≤ 16 MiB, 8 concurrent calls with a 1 s queue deadline then 503 `core_busy`, ordinary 10 s read / 60 s mutation watchdogs, bounded job admission/polling with per-operation budgets ([API bounds](tech-resident-core-api.md#bounds)), and auth checks before blocking work |
| 10 | Destructive verbs as a bypass | Each listener enforces its agent tool allowlist and write scope. An explicitly admitted `shards_memory_forget` uses the ordinary [domain trash policy](../core/tech-core-invariants-detail-2.md). Generic removal, UI delete and restore tools remain unavailable. The private gateway specifically excludes memory forget. |
## What the listener refuses
`host_*` tools · `/api/events` (SSE stays local-only in this slice) · `/api/shutdown` (local-only; a remote peer must not stop the core) · any `Origin` ·
a non-allowlisted `Host` · bodies over 16 MiB · non-JSON · an unknown tool name · a `protocol` it does not implement · any unauthenticated off-loopback
request, `/api/health` included. A refusal is always an error envelope with a `kind` and `code`, never a bare status.
## Other required controls
No CORS headers and no cookie authentication, so a browser cannot attach the bearer token ambiently. The per-vault token embeds the vault key and every
request must carry `x-shards-vault: <key>` matching it. An append-only audit line per off-loopback call lives in `<state-dir>/core-audit.log` — source
address, actor, tool, status; no bodies and no arguments. A per-token rate limit (60 requests/s, burst 120) sits beside the backoff in row 2.
## Residual risk (accepted, stated)
- A stolen token grants its configured scope until rotation; Tailscale ACLs are the outer control and rotation is manual
  (`shards daemon token rotate --network`). A compromised peer machine, or a token copied to a machine the operator did not intend, is out of scope: the
  core cannot see peer identity, so ACLs must restrict which users and tags reach the port — the core documents that rather than pretending to enforce it.
- One token means one principal: no per-user attribution, revocation or audit identity. That is `shards-server`'s OAuth job (features 18–19), not this API.
- A compromised local account can already read the vault and the token; the local boundary is not improved by this design and is not claimed to be.
- Tailscale identity is deliberately unused, so the core cannot distinguish two tailnet users who share the token.
## Later, explicitly not now
Per-actor tokens and scopes (that is `shards-server`), idempotency keys for writes, SSE tailing over the network, `tailscale serve` with TLS and ACLs
presenting the same stable token from a loopback port, and Tailscale identity headers as audit labels only.
