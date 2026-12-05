---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core — network threat model
A network-visible write-capable core is a different threat model from a local one. Locally the
boundary is the uid; on the tailnet the boundary is a bearer token plus whatever Tailscale ACLs the
operator configured. This note states what the core must refuse and what risk remains.
## Assets and attacker classes
Assets: vault contents, write authority, the network token, and the tailnet reachability itself.
Attackers considered: a tailnet member without the token; a tailnet member who stole or guessed a
token; a compromised device on the tailnet; another local user on the core's machine; a web page
in a local browser; and a compromised agent that can already run commands as the user.
## Trust boundaries
| Boundary | Authentication | Consequence |
|---|---|---|
| Unix socket | peer uid + token | local same-user trust; the token scopes the client to one vault |
| Loopback TCP | `Host`/`Origin` + token | browser dev only; no CORS, no cookie auth |
| Tailnet direct | bearer token | WireGuard hides the wire, not a stolen token |
| `tailscale serve` (later) | bearer token | TLS and ACLs are Tailscale's; identity headers are not credentials |
## The core MUST refuse
1. Any bind other than loopback, `100.64.0.0/10` or `fd7a:115c:a1e0::/48`; any wildcard, LAN,
   public, hostname or fallback bind; any network listener when Tailscale or `actor` is missing.
2. Every unauthenticated off-loopback request, including `/api/health`, `/api/events` and
   `/api/shutdown`; only the loopback health probe is public.
3. Any `host_*` tool name on any transport, and any tool outside the agent MCP table.
4. Any off-loopback identity argument that is present and not equal to the configured actor;
   identity never comes from the request body.
5. Any path that escapes the enabled space roots, any absolute path used as a vault path, and any
   request whose `vault` does not match the listener's vault digest.
6. Any write when the token's configured scope is read-only, and any request body over 1 MiB or
   slower than the 5 s wall clock.
7. Streaming `/api/events` off-loopback in this version; tailing is deferred, so the route is
   local-only rather than weakly authenticated.
8. Automatic replay of a mutation whose outcome is unknown. A transport failure may have written;
   the caller decides, and the API never retries.
## Other required controls
- No CORS headers and no cookie authentication, so a browser cannot attach the bearer token
  ambiently. `x-shards-client: 1` still forces a preflight the server never answers.
- A per-vault token: the token embeds the vault digest and every request must carry
  `x-shards-vault: <hash12>` matching it, so a token minted for another vault is refused.
- An append-only audit line per off-loopback call in
  `~/.shards/run/shards-<hash12>.core-audit.log`: source address, actor, tool, status. No bodies,
  no arguments.
- Rate limit per token (60 requests/s, burst 120) and a 1 MiB body cap; excess is 429/413.
## Residual risk (accepted, stated)
- A stolen token grants its configured scope until rotation; Tailscale ACLs are the outer control,
  and rotation is manual (`shards core token rotate --network`).
- One token means one principal: no per-user attribution, revocation or audit identity. That is
  `shards-server`'s OAuth job (features 18–19), not this API.
- A compromised local account can already read the vault and the token; the local boundary is not
  improved by this design and is not claimed to be.
- Tailscale identity is deliberately unused, so the core cannot distinguish two tailnet users who
  share the token. Operators who need that must wait for `shards-server`.
