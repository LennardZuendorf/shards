---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — transport

One API, three listeners. The router, tool dispatch and error envelopes are identical; only the authenticator and the guard differ. Lifecycle: [lifecycle](tech-core-service-lifecycle.md) · exposure risk: [network threat model](tech-core-service-network-threat.md) · routes: [API surface](tech-core-service-api.md).

## Listeners

| Listener | Default | Authenticator | Guard |
|---|---|---|---|
| Unix domain socket `core.sock` | **on**, every start | socket permissions + peer credentials | none (no `Host`, no `Origin`, no token: a socket cannot be reached by a web page or another user) |
| Loopback TCP | off; on for browser dev (Vite), or when the socket path is unusable | `x-shards-token`, per launch, 0600 file | existing `Host` loopback check, loopback `Origin` only, `x-shards-client: 1` |
| Tailnet TCP | off; opt-in `[core].bind` | `Authorization: Bearer` / `x-shards-token`, long-lived, 0600 file | `Host` allowlist, **any** `Origin` refused, no browser path |

- **UDS path:** `<state-dir>/core.sock`, mode 0600, in a 0700 directory. The server reads `SO_PEERCRED` (Linux) / `getpeereid` (macOS) per connection and refuses with 403 when the uid is not its own. This is the authenticator: no secret crosses a socket, so none can be read out of a file.
- **Path budget:** `sun_path` is 108 bytes on Linux and 104 on macOS. When `$XDG_RUNTIME_DIR/shards/<key>/core.sock` would overflow it, the core publishes a loopback TCP listener on an ephemeral port in `core.json` and the token file stays the authenticator. `shards-host --print-endpoint` shows which listener won.

## Why the socket is the default

- Peer credentials are kernel-checked per connection, so the token file stops being a secret any local process could read if permissions drift; there is no port to collide with, no DNS-rebinding surface and no plaintext secret in a header.
- The loopback `Host`/`Origin`/client-header guard is **meaningless** over a socket and is therefore not applied; keeping it would suggest a browser could reach it. The guard stays exactly as it is for loopback TCP, which browser dev mode still uses.

## Client resolution, in order

1. `SHARDS_CORE=off` → linked core in-process for every verb. The operator's mode, never a per-call fallback; write verbs work identically because the linked core is the same library, not a shim.
2. `SHARDS_HOST_URL` set → that explicit endpoint (loopback or tailnet), with `SHARDS_CORE_TOKEN` or `SHARDS_CORE_TOKEN_FILE` for the bearer secret when the run dir is not shared. This is how an agent on another tailnet machine consumes the vault.
3. Otherwise → `<state-dir>/core.sock`, spawning the core if needed.

`--core <url>` is the per-invocation spelling of (2) for scripts and wins over `SHARDS_HOST_URL`; `SHARDS_CORE=off` wins over both; `SHARDS_CORE_SOCKET` and `SHARDS_CORE_TIMEOUT_MS` only adjust the socket path and the call deadline.

## Client deadline

- Reads: **5 s**. Mutating verbs: **30 s**, because a write may legitimately wait out the 15 s entity-lock budget; a 5 s client would abort a call the core is about to complete. Both sit below the core's watchdog (10 s / 60 s), so the client reports the first timeout.
- The deadline bounds the client, not the core. A timed-out **read** is `core_timeout` (exit 1) with the socket, pid and `shards-host --shutdown`. A timed-out **mutation** is `outcome_unknown` (exit 1): the write may have landed, so the client re-reads to reconcile and never prints "not written"; it never retries a write it has already sent, so a slow write cannot become two writes.
- Connection-establishment failures (refused, reset before send) are safe to retry once; that is the only automatic retry in the protocol.

Parent: [Section index](README.md).
