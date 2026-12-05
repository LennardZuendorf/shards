---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — transport
One API, three listeners. The router, tool dispatch and error envelopes are identical; only the authenticator and the guard differ. Paths are
named by the [binding contract](tech-resident-core-lifecycle/binding-contract.md); exposure risk is in the [network threat model](tech-resident-core-network-threat-model.md).
## Listeners
| Listener | Default | Authenticator | Guard |
|---|---|---|---|
| Unix socket `shards-<hash12>.core.sock` | **on**, every start | socket permissions + peer credentials; the client's 0600 token proves configuration, not access | none — no `Host`, no `Origin`, no token check: a socket cannot be reached by a web page or another user |
| Loopback TCP | off; on for browser dev (`--port`), or when the socket path is unusable | `x-shards-token`, per launch, 0600 `<state-dir>/core.http-token` | existing `Host` loopback check, loopback `Origin` only, `x-shards-client: 1` |
| Tailnet TCP | off; opt-in `[core.network].expose` | `Authorization: Bearer` / `x-shards-token`, long-lived, 0600 `core.token` | `Host` allowlist, **any** `Origin` refused, no browser path |
- **UDS.** `~/.shards/run/shards-<hash12>.core.sock`, mode 0600 in a 0700 directory. The server reads `SO_PEERCRED` (Linux) / `LOCAL_PEERCRED` (macOS) per connection and refuses any other uid with 403 — that check *is* the authenticator: the bearer token is not consulted on this listener, so a stolen token file buys nothing here.
- **Path budget.** `sun_path` is 108 bytes on Linux and 104 on macOS. When the socket path would overflow it, the core publishes a loopback TCP
  listener on an ephemeral port in `core.json` and the per-launch token file stays the authenticator; `shards-host --print-endpoint` names the winner.
- **Why the socket is the default.** Peer credentials are kernel-checked per connection, so no token file can drift into a readable secret; there is no
  port to collide with, no DNS-rebinding surface and no plaintext secret in a header. The `Host`/`Origin`/client-header guard is meaningless over a
  socket and is not applied; it stays exactly as it is for loopback TCP.
## Client resolution, in order
1. `SHARDS_CORE=off` → the linked core in-process for every verb: the operator's mode, never a per-call fallback, and write verbs work identically because the linked core is the same library, not a shim.
2. `SHARDS_HOST_URL` set → that explicit endpoint (loopback or tailnet), with `SHARDS_CORE_TOKEN` or `SHARDS_CORE_TOKEN_FILE` for the bearer secret when the state dir is not shared; `--core <url>` is the per-invocation spelling and wins over it, and this path keeps its meaning for one release, then retires.
3. Otherwise → the socket path, spawning the core if needed. `SHARDS_CORE_SOCKET` and `SHARDS_CORE_TIMEOUT_MS` only adjust the socket path and
   the call deadline; `SHARDS_CORE=off` wins over both.
## Client deadline
- Reads **5 s**; mutating verbs **30 s**, because a write may legitimately wait out the 15 s entity-lock budget. Both sit below the core's watchdog
  (10 s / 60 s), so the client reports the first timeout and the watchdog only catches orphaned work.
- The deadline bounds the client, not the core. A timed-out **read** is `core_timeout` (exit 1) with the socket, pid and `shards core stop` (which calls
  `shards-host --shutdown`). A timed-out **mutation** is `outcome_unknown` (exit 1): the write may have landed, so the client re-reads to reconcile and
  never prints "not written"; it never retries a write it has already sent, so a slow write cannot become two writes.
- Connection-establishment failures (refused, reset before send) are safe to retry once; that is the only automatic retry in the protocol.
## Network: opt-in tailnet listener
```toml
[core.network]
expose = "off"                 # off | tailnet
bind = "tailscale"             # tailscale | 100.x.y.z | fd7a:...
token_file = ""                # optional override; default <state-dir>/core.token
scopes = ["read"]              # read, or ["read", "write"]
actor = "lennard"              # required for write or attribution
```
`expose = "tailnet"` resolves `tailscale ip -4` (or uses `bind`) and binds only that address. It accepts only `100.64.0.0/10` and `fd7a:115c:a1e0::/48`,
the Tailscale ranges; it refuses `0.0.0.0`, `::`, LAN, public and hostname binds, and refuses to start the network listener when Tailscale is absent. It
never widens the bind as a fallback, and the loopback listener stays available. Tailscale already encrypts the path with WireGuard, so the core does not
terminate TLS in-process. `tailscale serve`, Funnel, public DNS and any non-Tailscale interface are out of scope; a later `serve` mode must present the
same stable token from a loopback port, because `tailscaled` cannot vouch for the caller's identity to the core.
## Authentication
- **Bearer token.** `v1.<key>.<32-byte-hex>`, stable across restarts because remote clients cannot read a per-launch file. Written 0600 at `token_file`,
  compared constant-time, rotated by `shards core token rotate --network`, and it survives idle exit and `--shutdown`
  ([exit](tech-resident-core-lifecycle/exit-and-recovery.md)). The core checks the vault segment, so a token minted for another vault is refused; missing or unknown
  token is 401, a token without the needed scope 403 `scope_denied`.
- **Scopes.** `["read"]` is the default; `"write"` must be listed explicitly. Read covers list, get, search and health; write covers every mutating
  agent verb. `host_*` tools are never reachable, at any scope.
- **Actor.** Off-loopback the actor comes from `[core.network].actor`, never from tool arguments; `owner`, `claimed_by`, `agent` and similar arguments
  must be absent or equal it, else the call fails `identity_mismatch` before dispatch, and no actor configured means the network listener does not start.
  This reuses the `shards-server` rule (invariant 7) without OAuth.
- **Tailscale identity is not trusted.** `Tailscale-User-Login` is not read at all in this slice: any peer can forge it, and a loopback listener cannot
  prove a request came from `tailscaled`. It can only ever become an audit label behind `tailscale serve`; the bearer token remains the credential.
- **One error mapping and one serializer serve every transport**, so a refusal or a success is byte-identical whichever listener carried it.
