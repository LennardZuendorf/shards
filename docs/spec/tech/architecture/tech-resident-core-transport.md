---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — transport
Two local paths (Unix socket first, loopback TCP for the browser) and one opt-in tailnet path. All
carry the same HTTP routes and the same dispatcher; only reachability and authentication differ.
## Local: Unix socket
The primary path is `~/.shards/run/shards-<hash12>.core.sock`; the run directory is 0700 and the
socket 0600. The server checks `SO_PEERCRED` (Linux) or `LOCAL_PEERCRED` (macOS) and refuses any
uid but its own with 403.
The 0600 bearer token `shards-<hash12>.core.token` is still required: socket permissions prove the
user, the token proves the client was configured for this vault. Both are derived from the
canonical vault path digest, and every reply states the vault it served.

HTTP/1.1 runs over the socket with the same routes as TCP. The TCP listener on `127.0.0.1:7878`
stays for Vite/browser development and its existing `Host`/`Origin`/`x-shards-client` guard; no
local CLI, MCP or app path requires it. One error mapping and one serializer serve every transport.
## Network: opt-in tailnet listener
Network exposure is off unless the config says otherwise:

```toml
[core.network]
expose = "off"                 # off | tailnet
bind = "tailscale"             # tailscale | 100.x.y.z | fd7a:...
token_file = ""                # optional override; default is the per-vault path
scopes = ["read"]              # read, or ["read", "write"]
actor = "lennard"              # required for write or attribution
```

`expose = "tailnet"` resolves `tailscale ip -4` (or uses `bind`) and binds only that address. It
accepts only `100.64.0.0/10` and `fd7a:115c:a1e0::/48`, the Tailscale ranges. It refuses `0.0.0.0`,
`::`, LAN, public and hostname binds, and refuses to start the network listener when Tailscale is
absent. It never widens the bind as a fallback. The loopback listener stays available.

Tailscale already encrypts the path with WireGuard, so the core does not terminate TLS in-process.
The direct tailnet bind is the supported path. `tailscale serve`, Funnel, public DNS and any
non-Tailscale interface are out of scope; a later `serve` mode must present the same stable token
from a loopback port, because `tailscaled` cannot vouch for the caller's identity to the core.
## Authentication
- **Bearer token.** `v1.<hash12>.<32-byte-hex>`, stable across restarts because remote clients
  cannot read a per-launch file. Written 0600 at `token_file`, compared constant-time, rotated by
  `shards core token rotate --network`. The core checks the vault segment, so a token minted for
  another vault is refused. Missing/unknown token is 401; a token without the needed scope is 403
  `scope_denied`.
- **Scopes.** `["read"]` is the default; `"write"` must be listed explicitly. Read covers list,
  get, search and health. Write covers every mutating agent verb. `host_*` tools are never
  reachable, at any scope.
- **Actor.** Off-loopback, the actor comes from `[core.network].actor`, never from tool arguments.
  `owner`, `claimed_by`, `agent` and similar arguments must be absent or equal it, else the call
  fails `identity_mismatch` before dispatch. No actor configured means the network listener does
  not start. This reuses the `shards-server` rule (invariant 7) without OAuth.
- **Tailscale identity is not trusted.** `Tailscale-User-Login` is recorded as an audit hint and is
  never used to authenticate or authorize. A loopback listener cannot prove a request came from
  `tailscaled` rather than another local process, and a direct tailnet bind carries no such header.
  `tailscale serve` may provide TLS and ACLs, but the bearer token remains the credential.

The full exposure contract, including what an exposed write-capable core must refuse, is [the network threat model](tech-resident-core-network-threat-model.md).
