# Design: remote MCP daemon for dot and codex — a thin consumer of the resident core

> Superseded on 2026-12-22 by the [hosted hub](../../spec/decisions/hosted-hub.md).

Status: **proposal for owner signoff. Nothing here is implemented.** Until §0.3 row 1 is true this is
a document, not a plan.
Date: 2026-12-06. Owner constraint source: kanban `t_eb39d00b` (four messages, quoted in §0.2).
Supersedes the private-remote-mcp **gateway** shape
(`docs/spec/tech/surfaces/tech-surfaces-private-remote-mcp-{1..4}.md`, `docs/private-remote-mcp.md`)
for the "remote agent" use case: that design's cloud authority, connector token, Vercel ingress and
vault-path-holding gateway are all gone.
Extends, and does not replace,
[`tech-resident-core-network-threat-model.md`](../../spec/tech/architecture/tech-resident-core-network-threat-model.md)
(delta in Appendix A) and [`tech-resident-core-transport.md`](../../spec/tech/architecture/tech-resident-core-transport.md)
(one-line amendment in A.9).

Verification level: **specification, not evidence of a running system.** Every claim about the
existing contract carries `path:line` verified read-only on `main 13fbd8f` (2026-12-06); every claim
about a vendor cost/limit was fetched from the vendor's own page the same day. Nothing below was
executed: no daemon exists. Where a number came from a measurement it is labelled as one (the
`indexed` timings in §5).

---

## 0. Read this first — the signoff gate

### 0.1 What the owner is actually being asked to sign

1. **The architecture** (§1): one writer, a daemon with no vault, no cache, no fallback.
2. **The network/security section** (Appendix A) as the replacement text for the network threat
   model, plus the one-line transport amendment (A.9) — carried into those two spec files by phase
   **A0** immediately after this document merges, not by the merge itself (D10, §4.5).
3. **The dot exception** (§4.3): a per-device bearer (C1) as the credential, Cloudflare Access (C3)
   as an independent edge gate, mTLS rejected.
4. **Three accepted risks in writing:** Cloudflare sees dot's plaintext at the edge (§4.4); a stolen
   C1 is live until manual revocation on either path (§4.4); and **`private` memories are not private
   on this surface** — a caller holding a memory-read grant sees the core agent's own `private` rows,
   because `me = cfg.agent()` is a courtesy filter and the daemon has no principal to filter by
   (§6.9). The v1 containment is the grant itself: dot's entry carries no memory reads unless you
   accept that exposure.
5. **The write gate** (§0.3, §11): Path B (internet) is read-only until all ten checks pass, and
   Path B *writes* additionally wait on the attribution question (Q1) because the hardening posture
   that makes them acceptable also erases per-caller ownership.

Signature, for this repo, is: the owner merges this document. Merging it authorizes phases A1–A3 as
written; it authorizes **no** internet-facing write path.

Revision note, 2026-12-11 (review round 1). The first review of this document at `fac0d6fa` requested
changes on four points of self-contradiction, and this revision closes them: the read-reachable
argument refusals now live in **A1** rather than A2 (§6.3, §11); retrieval is **withheld until Track B
exits** rather than merely warned about (§5.4, §0.3); "applied on signature" is reconciled to **phase
A0 after the merge** (D10, §4.5, Appendix A); and the private-memory exposure is **stated** in §0.1,
§4.4, §6.3 and §6.9 instead of being promised away. The lower-damage items are also written in: a
token-free `CoreClient` UDS constructor (§9.1), structural response redaction including `view.path`
(§2.3, §2.6), the two-step `forwarded`/`complete` audit record with recovery (§6.7), and the
comma-split / omitted-`spaces` scratch guard (§6.5 #13). The acceptance test in §12 was updated to
match. No architecture changed.

### 0.2 The five hard constraints, as testable design rules

The owner's words are the requirement; the right column is what makes each one checkable rather
than decorative.

| # | Constraint (owner) | Design rule | Where enforced | How it can go red |
|---|---|---|---|---|
| C-I | **One writer.** "The server daemon should initially just always link to the local application (our background server), not run a full shards application." | The daemon never opens the vault, never writes it, never caches it, never holds a vault path, never spawns a core. It forwards one call and returns one answer. | Startup precondition + config schema (§2.6); the UDS peer-uid hop (§2.4 TB4); no vault/index/cache in the daemon's data dirs | `vault_path`, a `Config`/`Spaces` load, a directory walk or `--spawn` anywhere in the daemon; a daemon-local write answers `500 forbidden / daemon_local_write_refused` and must never be *reachable* (§6.5) |
| C-II | **Fail closed.** "A daemon that cannot reach the core returns the typed error; it never falls back to a local copy." | Every core state maps to a typed envelope. No local answer, ever: not an empty list, not a cached hit, not "best effort". | §8 error matrix; `core_unavailable` / `core_timeout` / `outcome_unknown` already exist in `src/error.rs` | `shards core stop`, then a read → any 200 that is not the typed error, or `results: []` (§12) |
| C-III | **The token is the credential.** "Tailscale identity is only an audit hint." | C1 bearer is the only authentication input. `Tailscale-User-*`, `CF-*`, `Origin`, cookies and identity arguments are never authorization inputs. | §4, §6.3, Appendix A threat rows 4 and 11–21 | grep the daemon for a read of a `Tailscale-*`/`CF-*` header outside the audit writer |
| C-IV | **Read-only unless explicitly granted.** | Default posture for every new caller = the read ops only — four at A1, six once Track B exits, because retrieval is withheld until the adapter is repaired (§5.4). Every write op is enumerated, never wildcarded, and gated again by the listener's `read_only`. | §6.2, §6.4 (matrix), §6.6 (discovery = dispatch) | `tools/list` for a fresh entry shows a write op, or more read ops than the current phase allows (four, or six after Track B); a mutating tool is forwarded for a read-only caller |
| C-V | **No publishing before signoff.** | No hostname resolves to the origin, no tunnel exists, no token is issued until §0.3 row 1 is true. Path B writes are gated again by all ten rows. | §0.3, §11 phases | a public DNS record or a `tailscale serve` path exists while this document is still a draft |

### 0.3 The gate — ten checks, none of them a vibe

Each row names how it is verified, and whether that verification is **static** (config/doc/diff) or
**live** (the running host answers). A row that cannot be answered on the running system is not done.

| # | Precondition | Verified by | static/live |
|---|---|---|---|
| 1 | This document is merged with the owner's signature (merge = signature) | the file's status line and the PR | static |
| 2 | The dot decision (§4.3) is the one implemented | config diff: caller `path`, listener `read_only`, `callers.json` shape | static |
| 3 | The daemon binds loopback only and has no expose mode | `ss -ltnp`; grep the config schema for a bind override | live |
| 4 | `tailscale serve status` shows exactly one path, aimed at the **daemon's** port — never the core's | the command's output pasted into the PR | live |
| 5 | The internet listener refuses every mutating tool regardless of grant | call a mutating tool with an internet-bound token → `403 scope_denied`, nothing at the core | live |
| 6 | A tailnet token is refused on the internet listener and vice versa | two calls, two 401s, byte-identical to an unknown token | live |
| 7 | **Path B writes only:** daemon under a separate uid, cannot read the vault directory, upstream is the core's tailnet listener with a `["read","write"]`-scoped C2 and a single `[core.network].actor` | `id`, unit file, file modes, `core.token` scopes, `core-audit.log` actor field | live |
| 8 | Revocation drill: delete dot's verifier → next request is 401, in one documented command | run it, paste both responses | live |
| 9 | One audit line per call on both paths, agreeing with `core-audit.log` for the calls that were forwarded | tail both logs around one call each | live |
| 10 | Read-only is the default **in the file**, and enabling a write needs two independent edits (grant + listener mode) — no single flag makes the internet path writable | config schema inspection | static |

**Release rule.** Path A (tailnet) reads **and** writes may ship after rows **1, 3, 4, 6, 9, 10**
(row 2 is Path B's dot decision and does not apply yet). Path B (internet) **reads** may ship after
rows **1, 2, 3, 4, 6, 9, 10**. Path B **writes** require **all ten** **and** an answer to Q1 (§10) —
see §11 Phase A4 for why that is an architectural blocker, not caution.

**Retrieval is a second gate on top of the rows.** `shards_memory_recall` and `shards_search` may not
be exposed to any caller until Track B (P1–P3, §5.4) has exited, whatever the row count — the failure
this design exists to prevent is an empty page reported as success.

Any of rows 3, 4, 6, 8 failing is a stop: not "fixed later", not "unrelated".

**Two things that are not a gate but get mistaken for one:** a green unit test on the auth path (it
says the parser is right, not that the host refuses), and a Cloudflare Access application existing in
the dashboard (admission config is not app auth; with C3 disabled the daemon must still 401).

### 0.4 What this document does not decide

- It does not add a route, a verb, an error kind, a token format or an MCP transport feature. §9 is
  the list of what is reused exactly as it exists.
- It does not authorize implementation of anything internet-facing (§11 phases are gated).
- It does not fix the memory adapter; that is Track B in §11 and it belongs to #109, independent of
  this signoff because it is local-only.

---

## 1. The decisions, in one screen

| # | Decision | Where |
|---|---|---|
| D1 | The daemon is **the post-#196 consumer with a network face**: MCP in, the existing core contract out, no vault, no cache, no spawn, no writes. | §2 |
| D2 | **Two loopback listeners, one per path** (`tailnet`, `internet`), so a caller entry's path binding is structural and not a header the caller supplies. This resolves the one-port sketch in the earlier topology draft in favour of the path-binding requirement. | §2.7 |
| D3 | **Hosting: Cloudflare Tunnel + Access, no Worker** ($0/mo, TLS at the edge, outbound-only). Fallback: the same tunnel with a Worker front door over Workers VPC. **Rejected: Workers + DO as the MCP face.** Vercel is retired. | §3 |
| D4 | **The credential is C1** — one per-caller bearer, hash at rest, path-bound, per-device revocation. **C3 (Cloudflare Access) is edge admission only, on from the first Path B release.** C2 exists only in the separate-uid hardening posture. mTLS rejected. | §4, §7 |
| D5 | **Memory retrieval uses `indexed`; Shards runs no vector store.** Memories stay Markdown; the index is derived; recall re-reads, re-filters and re-ranks on the host. | §5 |
| D6 | **The daemon is the whole per-caller authority and the core is the whole writer**, because `shape=mcp` carries no principal and no actor. Read-only default, explicit write ops, identity arguments injected from the token. | §6 |
| D7 | The daemon is **a small Rust binary reusing `shards::core_client` and `src/mcp/schema.rs`**, not a repointed Node adapter. | §9.1 |
| D8 | **Path A writes ship for codex after signature; Path B is read-only in the first releases.** Path B writes wait for all ten gate rows and Q1. | §11 |
| D9 | **Fail closed with the existing typed errors** — no new kinds, no local answer, no retry after the body is sent. | §8 |
| D10 | The threat model delta (**Appendix A**) and the transport amendment (A.9) are **not applied by the signature itself**: the merge is the signature, and phase **A0** — the first post-merge task, docs only (§11) — carries them into the two spec files. Until A0 merges, this file is the only place they exist. | Appendix A, §11 A0 |

---

## 2. Topology

### 2.1 Three processes, two paths, one writer

```
PATH A — tailnet caller (codex, laptop, phone; most traffic)

  caller                    HOST — the vault's machine
+-----------+  TLS over WG +-------------+  loopback   +-------------+   UDS      +-------------+
| codex     | -----------> | tailscaled  | ----------> | remote MCP  | ---------> | resident    | --> vault/
| phone     |  POST /mcp   | terminates  |             | daemon      |  peer uid  | core        |     files
| (C1)      |  Bearer C1   | TLS(*.ts.net)|            | 127.0.0.1:PA|  (no token)| --service   |  (sole writer)
+-----------+              +-------------+             +-------------+            +-------------+
                                                             |                          ^
                                                             | audit line               | core.lock
                                                             v                          |
                                                    callers.json 0600

PATH B — dot (no tailnet path)

+-----------+   TLS    +-----------------+  outbound  +-------------+  loopback  +-------------+  UDS  +-------------+
| dot       | -------> | Cloudflare edge | ---------> | cloudflared | ---------> | remote MCP  | ----> | resident    |
| (C1 + C3) | POST/mcp | terminates TLS  |  tunnel    | (on host)   |            | daemon :PB  |       | core        |
+-----------+          +-----------------+            +-------------+            +-------------+       +-------------+
                              |
                      sees C1 + args/results in plaintext at the edge (accepted, dot only)
                      holds no vault, no vault path, no cache, no core credential
```

**Path A (primary).** `tailscale serve --bg --set-path /mcp http://127.0.0.1:PA` publishes exactly
one path. `tailscaled` on the host terminates TLS with the `*.ts.net` leaf; underneath, the wire is
WireGuard. The daemon binds loopback and is reached by `tailscaled`, never by the network.

**Path B (dot only).** A Cloudflare Tunnel (`cloudflared` on the host, outbound-only, no inbound
port) publishes one hostname to the other loopback port. The Cloudflare edge terminates the client's
TLS. The daemon binary is the same; the edge differs.

**A Cloudflare Worker, if the fallback is ever taken, is an edge in front of Path B — never the
daemon.** Structural reasons: a Worker cannot open a Unix socket and cannot reach a private or
tailnet IP (`workers/runtime-apis/tcp-sockets`), and the core refuses every non-tailnet bind. Making
the Worker the MCP face therefore either re-implements the core (a second writer) or parks the core
bearer at the edge — both forbidden by C-I.

### 2.2 Where each piece runs and what it may touch

| Process | Runs on | May read | May write | Holds |
|---|---|---|---|---|
| resident core | vault host, vault uid | the vault (**sole writer**) | the vault | `core.lock`; `core.token` only if the tailnet listener is on |
| daemon | vault host, vault uid initially; separate uid in the hardening posture | `callers.json`, its own config, its audit log | its audit log | C1 verifiers; **no vault path, no cache, no index** |
| `tailscaled` | vault host | — | — | the `*.ts.net` certificate |
| `cloudflared` | vault host | — | — | the tunnel credential (Cloudflare side) |
| Cloudflare edge | Cloudflare | one request in flight | — | no durable vault data, no core credential |

The daemon is co-located by default but **separable by construction**: it needs the core endpoint and
the C1 verifiers and nothing else. Nothing in the topology requires it beside the vault.

### 2.3 One call, end to end (Path A)

1. Codex resolves `vault.tailnet.ts.net`, connects over WireGuard, starts TLS with `tailscaled`,
   sends `POST /mcp` with `Authorization: Bearer <C1>`, `Content-Type: application/json`,
   `Accept: application/json, text/event-stream`.
2. **TB1a crossed.** WireGuard authenticates the *machine*; the tailnet ACL decides reachability.
   Neither is the application credential.
3. `tailscaled` terminates TLS and proxies over loopback to `127.0.0.1:PA`. **TB2 crossed** — no
   credential on this hop; the listener is loopback-bound by the daemon.
4. The daemon authenticates **before any MCP/SDK processing**: parse `Authorization`, hash the token,
   compare constant-time against `callers.json`. Missing/unknown/revoked/expired/path-mismatched →
   `401` + `WWW-Authenticate: Bearer`, empty body, no MCP parse, no core call.
5. `Host` allowlist (exactly the published names for *this* port) and any `Origin` → 403; body cap
   applied before buffering (413 `payload_too_large`). **TB3 entered** — from here the request is
   handled as the owner's own process.
6. `initialize`, `tools/list` and `ping` are answered from the daemon's in-process schema table
   filtered by the caller's grant. No core call, no vault touch; discovery cannot leak a tool the
   caller may not call, and a guessed forbidden name is refused, not dispatched.
7. `tools/call` maps the MCP tool name to the same core tool name and forwards
   `POST /api/call/{tool}?shape=mcp` over the Unix socket with `x-shards-protocol: 1`,
   `x-shards-client`, `x-shards-vault: <key>` derived from the socket name. The body is the tool
   arguments **unchanged except the identity arguments** in §6.3 — those are authority, not content.
   **No actor header:** the merged core reads `x-shards-actor` only on `?shape=cli`
   (`crates/shards-host/src/bin/shards-host.rs:545-559`), so the caller label must not pretend to
   travel; it stays in the audit line.
8. **TB4 crossed.** The socket's authenticator is the kernel: `SO_PEERCRED` must be the core's uid,
   socket 0600 in a 0700 directory, and the core holds `core.lock` for its lifetime. **No bearer
   token exists on this hop** — the daemon presents nothing, because there is nothing to present.
9. The core resolves the vault from its own state — never from an argument — dispatches the verb and
   returns `{"value": …}` or the typed envelope `{kind, code, message, next_action?}`.
10. **TB5 crossed.** The core is the only process that opens vault files.
11. The daemon redacts vault-absolute paths **structurally** from `value` — every string field, incl.
    `memory_get`'s `view.path` (§2.6) — and wraps the result in the MCP content envelope
    (`structuredContent` + a text block) and returns 200. **TB3 exited.**
12. The daemon appends one audit line: `ts, path, caller, token id, tool, decision, kind, result` —
    no arguments, no bodies, no vault path. If the core was unreachable, the line records the refusal.

**Path B is identical from step 3.** Steps 1–2 become: dot opens TLS to the public hostname; the edge
terminates it and validates C3 if Access is enabled; the request travels the tunnel to `cloudflared`;
`cloudflared` forwards to `127.0.0.1:PB`. The host opens no inbound port.

**Failure branch (the interesting one).** If the socket is absent, refused, or mid-restart at step 7,
the daemon retries **only** a connection that failed before the body was sent — once — then returns
`isError: true` with `{"kind":"core_unavailable","code":1,…}`. It never manufactures an empty list, a
success, or a local answer. A mutation whose response was lost after send is `outcome_unknown`
(code 1): the caller re-reads and never resends.

### 2.4 Trust boundaries

| ID | Boundary | What crosses | Authenticated by | Far side can do |
|---|---|---|---|---|
| TB0 | caller device ↔ first hop | C1, tool args, results | C1 (application); device identity only if C3 is on | call only what C1's grant allows, through the daemon |
| TB1a | tailnet ↔ host (`tailscaled`) | TLS stream over WireGuard | WireGuard device key + tailnet ACL; **not** the app | reach the published path if the ACL allows |
| TB1b | internet ↔ Cloudflare edge | C1, args, results (**plaintext at the edge**) | public TLS + optional C3 | see one request; no vault, no path, no core token |
| TB2 | `tailscaled`/`cloudflared` ↔ daemon | HTTP over loopback | none (same host; loopback bind only) | forward only to the daemon's port |
| TB3 | daemon process | request lifecycle, audit line | C1, validated **before** MCP parsing | act as the vault uid for the calls it forwards |
| TB4 | daemon ↔ core socket | tool name + args + result | kernel peer uid + socket perms + `core.lock` | nothing: the core re-resolves the vault itself |
| TB5 | core ↔ vault | file reads/writes | `core.lock`, the domain layer | write the vault — and only the core does |
| TB6 | cloud ↔ vault | nothing durable | — | **no path to exist**: no replica, no cache, no token |

Three statements that must not be softened:

- **TB1b is a confidentiality boundary the owner accepts, not one the design removes.** The edge sees
  C1 and the memory/scratch bodies. Only Path A avoids a third party. This is the strongest reason
  the tailnet is primary and dot is the exception.
- **TB3 is the whole reason the daemon is a separate process.** The MCP parser and the network face
  are the exposed code; keeping them out of the core keeps the vault's dispatcher off the wire. It is
  a code-surface boundary, not a uid boundary, in the initial deployment.
- **TB4 has no credential, by construction.** A bearer on this hop would mean the daemon holds a
  vault-scoped secret; requiring one is the signal that the daemon has started to become an
  authority. The hardening posture changes this deliberately and only for a separate uid (§7, C2).

### 2.5 Who terminates TLS

| Path | Client TLS terminates at | Below it | Daemon terminates TLS? | Core terminates TLS? |
|---|---|---|---|---|
| A | `tailscaled` on the host, `*.ts.net` leaf | WireGuard; plain loopback to the daemon | **No** | **No** (transport spec says so) |
| B | the Cloudflare edge (public cert) | host-initiated tunnel; plain loopback to the daemon | **No** | **No** |

The daemon never owns a certificate, never terminates TLS, never binds a non-loopback address. A TLS
library in the exposed process is code and key material this design does not need; a non-loopback
bind would create a second unauthenticated face beside the edge. Publishing is `tailscaled`'s job or
`cloudflared`'s job.

### 2.6 Why the daemon needs no vault path

Five independent reasons, each checkable in the existing contract:

1. **The endpoint selects the vault, not an argument.** One vault per listener; the socket name is
   derived from the vault (`shards-<hash12>.core.sock`, binding contract); `/api/call/{tool}` takes a
   tool name and that tool's JSON args — there is no vault parameter to supply or get wrong.
2. **The socket name is a hash, not a path.** `vault_digest` is the first 12 hex of SHA-256 over the
   canonical vault path (`src/core_client.rs`), so the endpoint the daemon holds does not disclose
   where the vault is; `x-shards-vault` is derivable from it.
3. **The daemon cannot spawn a core, and must not.** Demand-spawn needs the vault's config to compute
   the socket and lock; the daemon has neither. An inbound internet request that started the owner's
   application would be a new capability.
4. **Arguments cannot address files.** Absolute vault paths in args are refused on a network listener,
   and responses are redacted **structurally before the MCP envelope is built** — every string field
   that can carry a vault-absolute path is rewritten, including `memory_get`'s `view.path` — rather
   than filtered per caller, because the daemon has no principal to filter by (§2.3 step 11);
   `host_*` tools answer 404.
5. **There is nothing at rest to leak.** No vault, no index, no embedding cache, no result cache, no
   session: each POST is isolated. The only file the daemon writes is its audit line; apart from its
   own config the only file it reads is the C1 verifier store.

Proposed config — the diff against the retired gateway is the argument:

```
shards-gateway (retired authority)      remote MCP daemon (this design)
  vault_id                                listen.tailnet  = 127.0.0.1:PA   # tailscale serve
  vault_path          <-- removed         listen.internet = 127.0.0.1:PB   # cloudflared; read-only in v1
  core_config         <-- removed         public_names    = ["<host>.ts.net", "mcp.<domain>"]
  grants_file                             callers_file    = <state-dir>/remote/callers.json
  external_origin                         core_endpoint   = <run-dir>/shards-<hash12>.core.sock
  listen_port                             core_vault_key  = <hash12>     (or derived)
                                          core_agent      = "<the core's configured agent>"
                                          audit_file      = <state-dir>/remote/audit.log
                                          read_only_internet = true
```

**Startup preconditions (fail closed and loud).** The daemon refuses to bind if: the config or argv
carries a `vault_path`/`vault`/`config` key; the C1 store is missing, unparsable, or group/world
readable; `public_names` is empty; the audit file cannot be written; or a listener address is not
loopback. It **may** boot while the core is down; it may not boot half-authenticated.

Reviewer's rule: if you find `vault_path`, a `Config`/`Spaces` load, a directory walk or a spawn flag
in the daemon's config or startup path, C-I is already violated.

### 2.7 Path binding: two listeners, not one

The topology section sketched **one** loopback port; the network section requires **two**, one per
path. This document takes two, because otherwise "this token is for the tailnet" becomes a header or
a per-request guess:

- `listen.tailnet = 127.0.0.1:PA` published by `tailscale serve`;
- `listen.internet = 127.0.0.1:PB` published by `cloudflared`;
- a caller entry declares `path = "A" | "B"`; a valid token on the wrong port is a **401,
  byte-identical** to an unknown token;
- `read_only = true` on the internet listener becomes a property of the listener, not of each entry.

Same binary, same process, two listeners. A port cannot be forged by a remote caller; a header can.
The alternative (one port, path from a header) is rejected: it would make path binding a parser
decision.

**Consequence, stated because it looks like a loophole:** the internet listener stays bound even when
unused — it is loopback-only and unpublished, so it has no reachable surface, and binding it lets the
gate row 5 test ("mutating tool on the internet listener → 403") run before any tunnel exists.

---

## 3. Hosting

### 3.1 Decision

**Primary — Cloudflare Tunnel fronted by Cloudflare Access, with no Worker at all.** `cloudflared` runs
on the vault host, outbound-only, publishing one hostname that reaches only the loopback daemon.
In-mesh callers never touch Cloudflare. **Cost: $0/month.**

**Fallback — the same Tunnel plus a Worker front door bound through Workers VPC.** No public hostname
points at the origin; the Worker is the only public endpoint and does edge admission, header hygiene
and rate limiting. **Cost: $0/month in beta, $5/month on Workers Paid.**

**Rejected — Workers + Durable Objects as the MCP face**, and **Vercel** (the old plan).

### 3.2 Why, concretely

The transport is what decides it: the daemon's MCP face is **stateless** Streamable HTTP — one
JSON-RPC message per `POST /mcp`, batches rejected, no session id, no SSE, no resumable events,
GET/DELETE 405 — with 5 s read / 30 s mutation client budgets. So "long-lived connection" is **not a
requirement**; it is a property the daemon does not need. The requirement that decides hosting is the
**private path back to the core**, and that is where every alternative fails:

| | Vercel (old plan) | Workers + DO as MCP face | **Tunnel + Access (primary)** | Tunnel + Worker (fallback) |
|---|---|---|---|---|
| Path from edge to the core | none — all four networking options are egress; Secure Compute is Enterprise-only and peers only to an AWS VPC or standard S2S VPN | none — a Worker cannot reach `localhost`, private IPs, a tailnet, or a Unix socket | `cloudflared` on the host, outbound-only, no inbound port → loopback daemon | Worker → VPC Service `host:port` → tunnel → loopback (no public hostname on the origin) |
| Where the MCP face runs | a Function | at the edge (would duplicate the core) | the existing daemon | the existing daemon |
| Connection lifetime | 300 s Hobby / 800 s Pro hard cap **including streamed responses**, 504 | HTTP: no hard limit while connected; DO: unlimited while connected | 125 s proxy read / 900 s idle — irrelevant at 5 s/30 s | same; streaming/SSE through VPC unproven |
| TLS terminates at | Vercel edge, then the function must reach the host over the public internet | the edge | the Cloudflare edge | the edge |
| Auth | whatever the function implements | would need C1 verifiers **at the edge** | Access service token (admission) + C1 (verified by the daemon) | Worker admission; it must **not** hold C1 |
| Ops | per-change deploy; daemon unsupported inbound | wrangler + CI + a second deployable | one tunnel + one Access app + one DNS record + a host unit; no per-change deploy | the above plus a Worker pipeline |
| **Monthly** | **$20 floor** + metered | $5 + DO duration | **$0** | **$0–5** |

`Workers + DO` is not a fallback: it contradicts one-writer twice (a Worker cannot reach the core,
and a Worker-side implementation would be a second writer) and it moves the caller verifier to the
edge. At 90 k calls/month its cost is $5–8.44 and only reaches $126.56 once someone adds a 900 s
hold — i.e. the exact feature that would justify DO, which this design does not have.

### 3.3 Cost envelope

Assumption to challenge: **3,000 tool calls/day ≈ 90,000/month** (two agents, a few dozen calls per
session). Heavy case 900 k/month — still 30 % of the Workers free **daily** allowance, so the primary
and fallback both stay at the numbers above. Tunnel is free on all plans; Access is free to 50 users
and service tokens consume **no seat**; Workers VPC is free during beta.

Vercel for the record: Pro is a $20/month floor ($240/yr) plus metered usage; the old plan's marginal
cost was $0 only because `vercel.json` declared `"instances": { "fra1": 0 }`
(`services/shards-remote/README.md:8-12`) — it never ran.

### 3.4 Ops surface and the observability split

One-time, then static: create a remotely-managed tunnel → CNAME the hostname → install `cloudflared`
as a host unit → create the Access app with a Service Auth policy → put the client id/secret in dot's
config, the bearer in `callers.json`. Per-change work: none.

Cloudflare gives edge analytics, tunnel health and Access authentication logs. **None of it says
whether a tool call reached the core or what it changed.** That is the daemon's `audit_file` plus the
core's `core-audit.log`. An edge dashboard must never stand in for the audit trail.

### 3.5 What would change this decision

1. No public DNS name may resolve to the origin at all → Worker front door.
2. dot's MCP client cannot send the `CF-Access-*` header pair → Worker path.
3. Edge rate limiting/WAF *before* the tunnel is wanted → primary can only apply a rule on the
   hostname.
4. SSE or server-initiated messages are added to the daemon → new decision, likely DO-based fan-out
   behind a Worker, priced then (at 900 s holds: $126/mo, not $5).

---

## 4. Network security — tailnet primary, dot exception

### 4.1 The two-paths posture

| | Path A — tailnet (primary) | Path B — internet (dot exception) |
|---|---|---|
| Reachable by | tailnet members the ACL allows | anyone who knows the hostname |
| Wire | WireGuard (device-authenticated, encrypted) | TLS to the Cloudflare edge, then an outbound tunnel |
| What the wire proves | *this is an enrolled device of this tailnet* | *this went through Cloudflare* |
| App credential | C1 — **required** | C1 — **required**; C3 additionally gates admission |
| Identity headers available | `Tailscale-User-Login` (set by `tailscaled`) | `CF-Connecting-IP`, `CF-Access-*` (set by the edge) |
| Are those headers auth? | **No** — audit label only | **No** — audit label only |
| Third party sees plaintext | no | **yes** — the edge sees C1 and the memory/scratch bodies |
| Writes allowed | after signature (§11 A2) | **never before the signature**; then only after gate row 7 + Q1 |
| Default for codex / phone / laptop | **this one** | refused (`path = "A"`) |
| Default for dot | not available | read-only, one path (`/mcp`), one hostname |

The enforceable expression of "most traffic stays on the tailnet" is a config field, not a sentence:
**a caller entry is bound to a path** (§2.7). A codex token presented on Path B fails before MCP
parsing. Otherwise the tailnet is merely the cheaper route and a stolen codex token would work from
anywhere.

### 4.2 What WireGuard proves, and what it does not

It proves **an enrolled device** and nothing about the caller. A C1 copied off a tailnet host is fully
usable from any other node the ACL admits. Removing the device from the tailnet revokes its **path**,
not its token. That is why the token, not the wire, is the credential — and why the tailnet ACL is
documented as an outer control the daemon cannot enforce (it sees a loopback peer).

The single most dangerous misconfiguration in this design is `tailscale serve` aimed at the **core's**
loopback port: loopback is uid-trusted and token-free, so one wrong target converts an authenticated
tailnet surface into an unauthenticated one, with a valid certificate making it look correct. Hence
gate row 4 is a pasted `tailscale serve status`, not a documented intention.

### 4.3 The dot exception — three options, one recommendation

Dot runs on a machine outside the mesh, so Path B is its only route. The choice is made on
**revocation** and **who holds the admission decision**, not on cryptographic strength — all three are
"a secret on dot" at bottom.

| | A — Cloudflare Access service token (C3) | B — mTLS | **C — per-device bearer (C1)** |
|---|---|---|---|
| What it is | Access app on one hostname; dot sends `CF-Access-Client-Id/Secret`; the edge admits before the tunnel exists | client cert verified by the edge (plan-dependent) or a host-side terminator | one 256-bit token per caller, displayed once, only the SHA-256 verifier at rest, header-only, path-bound |
| Risk accepted | admission depends on a third-party account the design does not control; a stolen service token or a compromised CF account removes the edge layer | **the terminator becomes the credential holder**: a host-side terminator speaks plain HTTP to the loopback daemon, i.e. a bearer with a CRL instead of a hash — plus a CA, a key and a component | it is a **bearer**: dot's config file is the trust anchor; it transits the edge in plaintext; a leaked token is live until revoked |
| Revocation | rotate/delete in the CF dashboard; not instant at the daemon; impossible if the CF account is the thing compromised | CRL/OCSP or removing a CA — slower, heavier, with a window | **delete the hash — effective on the next request, one command, per device, owner-controlled alone** |
| Audit | CF Zero Trust logs (plan-dependent retention) + the daemon's line | cert subject; every cert with that subject is one principal | daemon line: path, caller, token id, tool, status; `core-audit.log` as second witness |
| Least privilege | one app / one hostname / one path; not per-tool | terminator config only; no read-only flag | per-caller **tool allowlist** + `read_only` + **path binding** |
| Verdict | **recommended as an independent edge gate; never the application credential** | **rejected** | **the application credential** |

**The recommendation, for the signature:** *dot's credential is a per-device bearer (C1), path-bound
to the internet listener, read-only and tool-allowlisted, revocable in one owner-side command. mTLS is
rejected because it ends as a plaintext hop to the daemon — a bearer with a CRL instead of a hash. A
Cloudflare Access service token (C3) is on from the first Path B release as an independent admission
gate and is never the application credential: if the two ever disagree, C1 decides and C3 only
blocks.*

Two honesty notes that belong next to the signature:

- **C3's depth is real but narrow.** It protects against a daemon/edge bug and unauthenticated
  scanning. It does **not** protect against a stolen C1 from dot's config, because both secrets
  normally live in the same file. Defence against client compromise would need device attestation,
  which this design does not have and does not claim.
- **The exception has an expiry condition.** It exists only while dot runs where it cannot be enrolled
  as a tailnet node. If dot ever becomes enrolable, Path B is **removed**, not deprioritised. Re-ask at
  every rotation instead of letting the exception harden into architecture.

### 4.4 Residual risks (accepted, in writing)

1. **Cloudflare sees dot's plaintext**, by construction. Accepted for dot only; re-examined whenever
   the dot premise changes.
2. **A stolen C1 is live until manual revocation**, on either path. No expiry enforcement in the
   original sketch — this document **adopts `expires_at`** (§7) as the cheapest mitigation, default 90
   days on Path B tokens; still no device attestation.
3. **The daemon is the internet-facing code surface.** In the same-uid posture a parser RCE reaches
   the vault. C3 narrows reachability, not consequence.
4. **No per-actor identity at the core on `shape=mcp`**, so every forwarded call acts as the core's
   configured agent. Concretely: **a caller with a memory-read grant can read the core agent's own
   `private` memories**, and the daemon cannot stop it — `me = cfg.agent()` is a courtesy filter, not
   authorization (§6.3, §6.9). Per-row visibility is A5's job; the only v1 control is the grant
   itself (a caller whose `ops` omit memory reads reaches no memory row). Revoking a caller is
   per-device at the daemon and invisible to the core.
5. **Revocation is manual and total**: "revocable in one command, not revocable in zero time".
6. **No idempotency keys**: a replayed mutation can duplicate. The contract's rule (never resend after
   the body is sent) is the only mitigation.
7. **Audit trails are local and daemon-self-reported**; `core-audit.log` is the second witness. A
   compromised daemon can write false lines. Exporting logs off-host is a separate decision.
8. **Tailnet ACLs are the outer control** and shards cannot enforce them.

### 4.5 The spec delta

Appendix A is the replacement text for
`tech-resident-core-network-threat-model.md`: scope paragraph, assets/attackers, the daemon bind rule,
row 4 rewritten, rows 11–21 added, the refusal list extended, residual risks appended, "later, not
now" replaced. A.9 is the one-line amendment to `tech-resident-core-transport.md:46-47`, which today
declares `tailscale serve` "out of scope" while Path A *is* `tailscale serve`.

**Applied in A0, immediately after the merge** (gate row 1, §11). The merge *is* the signature; A0 is
the docs-only task that then carries Appendix A and A.9 into those two files, bumps both `updated:`
fields and revalidates. Leaving them untouched until the merge is deliberate: no spec file may
describe a system that has not been approved, and the transport sentence must not contradict the
approved design for a single commit. Nothing is applied *by* a merge, so this document is the only
source in the interval between the merge and A0 — it must therefore state that interval's posture
completely.

---

## 5. Memory retrieval — `indexed`, no vector store

### 5.1 Decision

**Use `indexed`. Shards runs no vector database.** Memories stay Markdown files in the vault; `indexed`
is the only embedding layer; recall asks it for candidates and Shards does the filtering, the
visibility check and the importance/recency re-rank **on files it re-reads from the vault**. The remote
daemon inherits this unchanged and **never speaks to `indexed` at all**: it forwards
`shards_memory_recall` to the core, and the index stays on the machine that owns the vault.

Cost, stated plainly: ~500 ms per recall through `indexed` versus 2 ms through built-in BM25, and a
Python dependency tree (5.5 GB venv, 2.5 GB model cache on the measurement host) that must be
resolvable. What it buys: semantic recall (a paraphrase like "how do we avoid risky deploys late in
the week" finds "Never deploy from main on a Friday") with **zero embeddings leaving the machine** and
no new retrieval code in Shards.

### 5.2 What "keep control over" decomposes into

| # | Property | Concrete form |
|---|---|---|
| K1 | **The record is the owner's** | a memory is a Markdown file with frontmatter; the index is derived — delete it and nothing is lost |
| K2 | **Embeddings never leave** | vectors computed locally, stored on the same disk; no cloud vector DB, no third-party embedding API; the only egress is a one-time model-weight download |
| K3 | **Revocation is a file operation** | forgetting deletes a file; the index may lag but must never resurrect the memory |
| K4 | **Ranking cannot leak what filtering hides** | scope, expiry and supersession are decided on the host, per call, from the re-read file — never inside the index |
| K5 | **The remote side holds no data** | the daemon carries no vault path, no cache, no index; cut it and the host loses nothing |

The load-bearing mechanism for K3/K4 is step 3 of the pipeline: every hit is sandbox-resolved,
**re-read from disk** and re-filtered (`src/search/indexed.rs:364-410`), then dropped if superseded,
expired, below `--min-importance`, or `private` and not the caller's
(`src/domain/memories.rs:801-806`), and re-scored `match × (0.6 + 0.1·importance) ×
(0.35 + 0.65·0.5^(age/90))`. **The index is a candidate generator, not a store of truth.** That is
what makes a 383 ms-lagging index acceptable for a safety-critical operation.

### 5.3 Why not a store

| Dimension | (a) vector store in Shards | (b) `indexed` as the embedding layer |
|---|---|---|
| New dependency | embedding runtime + weights + index format in Rust, or a sidecar daemon | none in Shards — a subprocess to a binary that already indexes his code, docs and wiki |
| Where embeddings live | whatever the new store chooses | `~/.indexed/data/collections/<C>/` (FAISS + chunk store); 40 memory files → 173 KB |
| Leaves the machine | controlled by code you now own — and must audit | one-time model download; local ONNX inference; no telemetry in tree |
| Rebuild | you own the format and its migrations forever | `index create` 11.6–14.0 s for 40 files; `index update` 383 ms after a delete |
| Revocation | a new delete/compact path with its own bugs | file delete + refresh, and hits are re-read anyway |
| Metadata filtering | tempting to push into the store, and then visibility lives in two places | **impossible by construction** — `indexed` returns path + score + chunk text only |
| Latency | in-process, potentially < 10 ms | 501–546 ms warm, 727 ms cold, per query |
| Failure mode | silent drift between two indexes | falls back to BM25 with a stderr notice |

Option (a) buys latency and nothing else — and latency is the one dimension `indexed` can improve
without Shards writing a store, by becoming resident.

### 5.4 Prerequisite: the integration is broken on `main` today

The decision above is not "indexed is fine as it stands". Measured on `shards 13fbd8f` +
`indexed 0.2.0.post0`, **the adapter returns an empty page while reporting success**:

| # | Defect | Severity | Effect |
|---|---|---|---|
| P1 | `parse_envelope` (`src/search/indexed.rs:260-290`) still parses the retired `{"results":[{"document_url"}]}` envelope; `indexed` emits `indexed.search/1` `documents[].hits[]` since v0.0.11 | **blocking** | every hit discarded: `search --engine indexed` and `memory recall` return `[]` at exit 0 while reporting `mode: indexed` |
| P2 | `search_argv` passes no `--min-relevance` (`:137-148`), so `indexed`'s 0.45 floor cuts before Shards' `RECALL_MATCH_FLOOR = 0.15` | **blocking** | a correct memory scoring 0.438 returns zero documents |
| P3 | `--space` is not applied on the indexed path (`src/search/corpus.rs:152-173`, `src/search/mod.rs:185-190`) | high | with one vault-wide collection, `search --space notes` would return memories (masked by P1) |
| P4 | `reindex_status` creates one collection per space root with the same name (`src/search/mod.rs:329-337`) | medium | the second create aborts: `Collection … already exists` |
| P5 | `indexed::available()` is a `PATH` lookup (`src/search/indexed.rs:101-121`) | operational | a venv-installed binary reads as unavailable; `$SHARDS_INDEXED_BIN` is undocumented |

**Consequence for this document: memory retrieval over the remote path is not shippable until P1–P3
are fixed, and P1's failure mode is the one this whole design exists to prevent — an empty result that
looks like "nothing matched" when the truth is "the adapter broke".** That work is local-only and
belongs to **#109**; it is Track B in §11 and needs no threat-model signoff.

**Release gate, not advice.** Until Track B exits, the two retrieval tools — `shards_memory_recall`
and `shards_search` — are withheld from every remote caller's tool table (a guessed name is
`404 unknown_tool`, never a forwarded call), so no remote path can serve a silent empty page. A1's
exit criterion and A3's entry criterion both name this, and the release rule in §0.3 carries it. This
is the one place where a Track B dependency gates Track A, and it is deliberate: a read that can
silently lie is worse than a tool that is visibly absent.

A structural lesson worth carrying into the daemon: P1's root cause is a **fake-child test harness**
that emits the legacy shape, so every test is green against a payload the real binary stopped
producing. The daemon's equivalent risk is its tool table; §9.1 removes it by using the compiler
instead of a copied artifact.

### 5.5 What would change the decision

Each trigger is measurable, and in every case the answer is a smaller change than a new store:

| Trigger | What changes |
|---|---|
| **Top-k starvation** past `MAX_FETCH_DOCS = 1000` (≈500 memories) | per-space collections — a config shape change |
| **Latency budget < 100 ms** | make `indexed` resident (`indexed mcp run`), not a new store |
| **Filter must run inside the vector search** | only then does a metadata-filtering store earn its place — and it duplicates host authority |
| **A memory must exist without a Markdown file** | change the record model first (product decision) |
| **A host cannot run Python** | built-in BM25 already covers it; a Rust embedder only if semantic recall must work there |
| **Cross-vault recall** | one collection over a shared memories root, or a nightly merged collection |
| **The adapter cannot be repaired / the payload churns again** | payload version + a shards-side check that fails **closed and loud** rather than empty |

Not on the list: "we need better ranking". Importance, recency, scope, expiry and supersession are
already Shards'. A vector store would not improve them; it would compete with them.

---

## 6. Scratch and memory over the wire — the authority matrix

### 6.1 Where authority lives

On `shape=mcp` the core's call path is a straight dispatch: it parses the shape, then
`host.call(&tool, &args)`; there is **no principal, no actor, no scopes**. The actor header is read
only inside `if cli` (`crates/shards-host/src/bin/shards-host.rs:545-559`). `Spaces::principal()`
exists but its only constructor in the tree is in the retired gateway
(`crates/shards-gateway/src/http.rs:205`).

**Therefore: the daemon is the entire per-caller authority for these tools, and the core is the entire
writer.** If the daemon forwards `shards_memory_forget`, the core deletes the memory — as its configured
agent, with no knowledge of who asked. There is no second lock. That is why the matrix below must be
exactly right rather than roughly right, and why the retirement authority (D6) is grouped.

What the daemon can still check — enough for a real capability model:

| Check | Available | Example |
|---|---|---|
| tool name in the caller's grant | yes | `shards_memory_forget` → refuse |
| argument identity (`agent`, `owner`) equals the caller | yes | `agent: "codex"` from dot → refuse |
| argument enumerations (`scope`, `all_agents`, `spaces`, `mine`, `timestamp`) | yes | `scope: "private"` → refuse |
| argument shape (slug, id prefix, no path separators) | yes | `name: "../x"` → refuse |
| the **record's** owner / scope / existence | **no** — needs the vault | `target: "m-OTHER"` → cannot check |

The last row is the honest limit; §6.9 states its consequence instead of hiding it.

### 6.2 Callers and the grant file

| Class | Path | Where it runs | Posture |
|---|---|---|---|
| `codex` | A | the owner's coding agent on a tailnet host | memory authoring (no forget), scratch owner in its namespace |
| `dot` | B | the one machine outside the mesh | read + (after Phase A4) append-only writes |
| `tailnet-reader` | A | any other enrolled device (laptop shell, phone) | read-only — the floor for a new entry |
| `internet` | B | anything without a valid C1 | nothing: 401 |

These are classes, not fixed ids: an entry carries a `role`, so a second dot-like device does not
invent an authority level.

```toml
# <state-dir>/remote/callers.json — mode 0600, dir 0700, group/world bits refused at startup
[[caller]]
id        = "dot"                     # audit label; also the namespace injected into agent/owner
role      = "dot"                     # codex | dot | tailnet-reader
path      = "B"                       # "A" | "B" — bound to the loopback port, never a header
namespace = "dot"                     # must equal id in v1
ops       = [                         # explicit; an entry with no ops gets exactly the read ops available in the current phase (§5.4: four, or six after Track B)
  "memory.read.get", "memory.read.list", "memory.read.recall", "memory.read.search",
  "scratch.read.get", "scratch.read.list",
  # writes below are enabled only after the write gate (Phase A4) — see §11
  # "memory.write.new", "memory.write.append", "scratch.write.append",
]
tokens = [
  { id = "dot-2026-12", sha256 = "<64 hex>", added_at = "2026-12-06T18:00:00Z",
    expires_at = "2027-03-06T00:00:00Z" },
]
note = "the one machine outside the mesh"
```

Rules on the file:

1. **Default read.** No `ops` ⇒ exactly `memory.read.{get,list,recall,search}` +
   `scratch.read.{get,list}`. Written down so "no ops" can never read as "all" or "none".
2. **No wildcards.** `*`, `memory.write.*`, `scratch:*` are rejected at load; an unparsable op token is
   a **startup error**, not a silently ignored line.
3. **Write ⇒ read.** A write op without the matching read op is a load error (a caller that can append
   to a pad but not read it is a mistake, not a policy).
4. **Path binding.** `path` selects the listener; a valid token on the other port is a 401,
   byte-identical to an unknown token.
5. **One namespace.** `namespace == id` in v1: two callers sharing a namespace would share scratch
   pads with no way to tell them apart.
6. **The id must be a legal owner.** The core validates `owner` against `[tasks].collections` when that
   roster is non-empty (`src/domain/owner.rs:15-28`); the daemon holds no vault config and cannot
   check it, so this is an **operational precondition** (Q7): a caller id that may write memory must
   appear in the vault's roster, or its `memory_new` fails `validation` / code 2.

### 6.3 The only edit to a forwarded call: identity

The topology says the daemon forwards "the arguments unchanged". True for **content**, false for
**identity** — and the exception is not cosmetic, because without it remote agents write as someone
else:

- `effective_owner(None) = cfg.agent()` (`src/domain/owner.rs:35-40`): a `memory_new` with no `owner`
  is stamped with the **core's** agent.
- read filters carry `me: cfg.agent()` (`src/mcp/tools.rs:468`), so every caller sees **the core
  agent's view** — including that agent's own `private` rows. Other agents' `private` rows are hidden
  only because the configured agent cannot see them: an artifact of `me`, not a visibility guarantee
  (§6.9). The daemon cannot fix this — it has no principal and reads no records.
- scratch is addressed `<scratch>/<agent-slug>/<name-slug>.md` (`src/domain/scratch.rs:22-51`): with no
  `agent`, a pad lands in the core agent's namespace.

So the daemon **injects, or refuses** — never rewrites content:

| Argument | Tool(s) | Rule |
|---|---|---|
| `agent` | `scratch_set`, `scratch_append`, `scratch_get`, `scratch_list` | inject caller `namespace` when absent; present and different → `identity_mismatch` |
| `all_agents` | `scratch_list` | `true` → `scope_denied` (`all_agents_not_granted`); no remote class holds `scratch.read.all_agents` |
| `owner` | `memory_new` | inject caller `id` when absent; different → `identity_mismatch` |
| `owner` | `memory_update` | key present at all → `scope_denied` (`owner_reassignment_not_granted`) |
| `scope` | `memory_new`, `memory_update` | `private` → `scope_denied` (`private_scope_unavailable_without_actor`); `shared` allowed |
| `mine` | `memory_list`, `memory_recall` | `true` → drop `mine`, set `owner` = caller `id` (`mine` means "the configured agent", `src/mcp/schema.rs:229`) |
| `supersedes` | `memory_new` | present → requires `memory.write.supersede`, else `scope_denied` (`supersede_not_granted`) |
| `expires` | `memory_update` | present → requires `memory.write.supersede`, else `scope_denied` (`retirement_not_granted`) |
| `timestamp` | `scratch_append`, `memory_append` | only when the caller id equals `core_agent`, else `scope_denied` (`timestamp_requires_actor_at_core`) — the stamp names the core's agent |
| `name`, `target`, `agent` | all | a value containing `/`, `\` or `..` → `bad_request` (`path_shaped_argument`); neither space is path-addressed, so the class is removed rather than sanitised |

The daemon needs one extra config label for the `timestamp`/`mine` rows: `core_agent = "<id>"` (a
name, not a path). With it those rows degrade gracefully for the caller that *is* the core's agent.

**Sequencing, so nothing A1 needs is deferred to A2.** The `agent` and `all_agents` rules above and
the path-shaped-argument rule are reachable from **read** tools, so they are A1's: they are refusal
points 7, 8 and 16 in §6.5 (with 13 the moment retrieval is exposed), and A1's exit criterion tests
them live. `owner` injection, `scope: private`, `supersedes`, `expires`, `timestamp`, truncation and
the write rows belong to the write surface and land in A2. A1 is read-only, so this split is not a
shortcut — it puts every argument check the read surface can reach into the phase that first serves
callers.

### 6.4 The matrix

`✓` = allowed (subject to the conditions); `✗` = refused **before forwarding**, with the kind named.
Read ops are the default set; every `✓` in a write row requires the op token explicitly present.

| Op | codex (A) | dot (B) | tailnet-reader (A) | internet (no C1) |
|---|---|---|---|---|
| `memory.read.get` | ✓ | ✓ | ✓ | ✗ `unauthorized` |
| `memory.read.list` | ✓ | ✓ | ✓ | ✗ `unauthorized` |
| `memory.read.recall` | ✓ | ✓ | ✓ | ✗ `unauthorized` |
| `memory.read.search` (memories space) | ✓ | ✓ | ✓ | ✗ `unauthorized` |
| `memory.read.search` (scratch space) | ✗ `scope_denied` | ✗ `scope_denied` | ✗ `scope_denied` | ✗ `unauthorized` |
| `memory.write.new` | ✓ shared, `owner`=self, no `supersedes`, no `private` | ✓* same conditions | ✗ `scope_denied` | ✗ `unauthorized` |
| `memory.write.append` | ✓ | ✓* | ✗ `scope_denied` | ✗ `unauthorized` |
| `memory.write.update` | ✓ no `owner`, no `expires`, shared-only | ✗ `scope_denied` | ✗ `scope_denied` | ✗ `unauthorized` |
| `memory.write.supersede` | ✓ | ✗ `scope_denied` | ✗ `scope_denied` | ✗ `unauthorized` |
| `memory.write.forget` | ✗ `scope_denied` (**never granted**) | ✗ `scope_denied` | ✗ `scope_denied` | ✗ `unauthorized` |
| `scratch.read.get` | ✓ own namespace | ✓ own namespace | ✓ own namespace | ✗ `unauthorized` |
| `scratch.read.list` | ✓ own namespace, `all_agents` ✗ | ✓ own namespace, `all_agents` ✗ | ✓ own namespace, `all_agents` ✗ | ✗ `unauthorized` |
| `scratch.write.set` | ✓ own namespace; empty body needs `scratch.write.clear` | ✗ `scope_denied` (append-only) | ✗ `scope_denied` | ✗ `unauthorized` |
| `scratch.write.append` | ✓ own namespace | ✓* pad must already exist (`not_found`, code 3) | ✗ `scope_denied` | ✗ `unauthorized` |
| `scratch.write.clear` | never granted remotely — no MCP tool exists | – | – | – |

`*` **dot's three write ops are grantable by design but enabled by no release before gate row 7 and
Q1.** They are listed because they are the target surface of the first Path-B-write release, not
because they are available today. See §11 Phase A4 for the architectural blocker.

Notes that make the matrix unambiguous:

- **Codex's `memory.write.forget` is a refusal, not a missing entry.** Discovery hides it; dispatch
  refuses it (`403`, not `404`). An agent that guesses the name learns nothing it did not already know.
- **`tailnet-reader` is the floor**, not a placeholder: every new entry starts there.
- **The two retrieval rows are second-gated.** `memory.read.recall` and `memory.read.search` (memories
  space) are ✓ only once Track B has exited (§5.4); until then those two tools are absent from the
  table, which is why a read-only caller sees four tools at A1, not six.
- **`internet` is not a grant.** There is no entry for it; the 401 is the whole policy.
- **Retirement is one authority, not three parameters.** `memory_supersede`, `memory_new.supersedes`
  and `memory_update.expires` all retire a belief. Granting create without them is granting delete with
  extra steps — which is why dot does not get them.
- **`scratch clear` is CLI-only** (`src/cli/mod.rs:2034`, `src/domain/scratch.rs:224`); there is no MCP
  tool for it. Over the wire the only truncation is `scratch_set` with an empty body, so that form
  requires `scratch.write.clear` as a token. The daemon does **not** add an MCP verb (Q6).
- **`memory supersede` is MCP-only** (`src/cli/mod.rs:2030` has no `supersede`), so a remote caller's
  only retirement tool is the one deliberately gated.

### 6.5 Refusals — the implementable contract

Decision points in order; a call is refused at the earliest point that applies, so **a refused call
produces no core call and no `core-audit.log` line**:

```
L0 auth      token → caller (401)
L1 profile   known tool name? (404) → in the caller's grant? (403)
L2 authority the argument rules in §6.3 (403 / 400)
L3 forward   POST /api/call/{tool}?shape=mcp over the UDS
L4 answer    the core's verdict, passed through unchanged
```

Refuse, in this order, and forward nothing:

1. no `Authorization`, or not `Bearer <token>` → 401 (`token_missing`);
2. hash matches no entry, or the entry's `path` ≠ the port it arrived on → 401 (`token_unknown` / `path_mismatch`);
3. `expires_at` in the past → 401 (`token_expired`);
4. verifier store unreadable, unparsable, or group/world-readable → 503 (`verifier_store_unreadable`);
5. tool name absent from the daemon's table → 404 `unknown_tool`;
6. tool name absent from `ops` → 403 `scope_denied` (`tool_not_granted`);
7. `agent`/`owner` present and ≠ caller id → 403 `identity_mismatch`;
8. `all_agents: true` without `scratch.read.all_agents` → 403 (`all_agents_not_granted`);
9. `scope: private` on any memory write → 403 (`private_scope_unavailable_without_actor`);
10. `supersedes` on `memory_new` without `memory.write.supersede` → 403 (`supersede_not_granted`);
11. `expires` on `memory_update` without `memory.write.supersede` → 403 (`retirement_not_granted`);
12. `owner` on `memory_update` → 403 (`owner_reassignment_not_granted`);
13. `spaces` on `shards_search`: **required on the remote path**, and — after splitting comma-joined
    lists, so `"notes,scratch"` is two entries — any entry equal to `scratch` → 403
    (`scratch_search_not_granted`); an omitted `spaces` → 400 `bad_request`
    (`spaces_required_remotely`), because an omitted `spaces` resolves to the vault's configured
    `[search].spaces`, which the daemon cannot read (§2.6), and with no principal set the corpus walk
    admits **every** file (`src/mcp/remote.rs:401-405`, `src/search/corpus.rs:52,61`), so the core
    cannot help and the daemon must not forward a search whose scope it cannot verify;
14. `scratch_set` with an empty body without `scratch.write.clear` → 403 (`truncation_not_granted`);
15. `timestamp: true` when caller id ≠ `core_agent` → 403 (`timestamp_requires_actor_at_core`);
16. `name`/`target`/`agent` containing `/`, `\` or `..` → 400 (`path_shaped_argument`);
17. body over the cap → 413 `payload_too_large`;
18. any local write or cache read would be required to answer → 500 `forbidden`
    (`daemon_local_write_refused`) and the process must be restarted by its supervisor.

Kind choice is not cosmetic — a machine caller must distinguish "your token is fine, this tool isn't
yours" from "your argument is wrong". **The retired gateway collapsed every denial into
`validation` code 2 with no detail (`src/mcp/remote.rs:27-29`); the daemon must not inherit that.**
All the kinds used here already exist (`src/error.rs`), with codes: `scope_denied` / `identity_mismatch`
/ `unknown_tool` / `payload_too_large` / `bad_request` = 2, `not_found` = 3, everything else 1.

### 6.6 Discovery must equal dispatch

One predicate, two uses — otherwise the surface lies in one of them:

1. `tools/list` returns the schema table filtered to the caller's granted ops. A tool the caller may
   not call is not advertised.
2. `tools/call` runs the **same** predicate before anything is parsed from the body. No exception for
   `initialize`, `tools/list`, `prompts/*` or unknown methods.

Consequence to test: a read-only caller sees **four** shards tools in `tools/list` (`memory_get`,
`memory_list`, `scratch_get`, `scratch_list`) and **six** once Track B has exited (adding
`memory_recall` and `shards_search`, §5.4); `tools/call` on each tool its grant excludes is `403
scope_denied` with **no** `core-audit.log` line, and a withheld retrieval tool is `404 unknown_tool`,
not a forwarded call. No matrix row is reachable by guessing a name.

### 6.7 Audit — the only attribution that reaches anything

One JSONL line per call — **two** for a forwarded call (a pre-forward record and its completion,
below) — **including every refusal**, always written before the response returns:

| Field | Value | Note |
|---|---|---|
| `caller` | the entry `id`, or null | the only caller attribution in the system |
| `token_id` | the token's stable non-secret id, or null | e.g. `dot-2026-12` |
| `token_fp` | first 8 hex of SHA-256 of the presented token, or null | correlates a refused token without storing it |
| `identity_hint` | `Tailscale-User-Login` (A) / `CF-Connecting-IP` (B), or null | **audit label only, never an authorization input** |
| `operation` | MCP tool name + op token | |
| `decision` | `allow` \| `refuse` | refusals are first-class events |
| `reason` | the §6.5 reason token, or null | e.g. `all_agents_not_granted` |
| `result`, `kind`, `code` | ok/error, envelope kind, exit code | |
| `path` | `A` \| `B` | **from the port, not from a header** |
| `ns` | the caller's namespace | |
| `request_id` | per-request UUID | joins the line to the MCP trace |
| `ts`, `duration_ms` | ISO-8601 UTC, integer | |
| `core_status`, `core_ms` | the forwarded call's status/time, or null | null iff nothing was forwarded |
| `arg_keys` | sorted key names only — **refusals especially, never values** | |
| `event` | `forwarded` \| `complete` | two-step protocol for forwarded calls (below); absent on refusals |

Never logged: argument values, bodies, memory titles, recall query text, scratch content, tokens or
hash prefixes longer than 8, and **no vault path** (the daemon has none). Why key names and not
values: a refused `memory_new` body is the caller's content, and the audit file is the one file the
daemon owns — it must not become a shadow copy of the vault. The trade-off, stated: after a suspicious
refusal the owner sees **which** arguments were attempted, not their content.

Two more rules: **an unlogged call is not forwarded** (audit append failure → `internal`, 500), which
makes the audit a control rather than a diary; and **`core-audit.log` is the second witness** —
agreement between the two logs is the check that nothing was forwarded outside its grant, and
disagreement is an incident.

**Recovery after a forwarded mutation.** A forwarded call is recorded in two steps, both flushed and
fsynced before the daemon proceeds: an `event: forwarded` line (same `request_id`, `decision: allow`)
**before** the core call, and the completion fields (`event: complete`, `result`, `kind`, `code`,
`core_status`, `duration_ms`) after it. If the daemon dies between the two, the file keeps a
`forwarded` line with no completion — the honest record of an **uncertain outcome**, and the only
local evidence that a mutation may have landed. Reconciliation is the second witness: `core-audit.log`
at that timestamp either carries the forwarded call (it landed; a retry would duplicate — §4.4
risk 6) or does not (it did not). The daemon therefore never retries a call whose `forwarded` record
exists: the caller gets `outcome_unknown`, not a second attempt. On boot the daemon reports the count
of unresolved `forwarded` lines instead of continuing as if nothing was in flight, and the revocation
drill (§6.8) must check that number is zero before and after.

### 6.8 Revocation, rotation, expiry

- **Revocation:** delete the token entry (or the caller). The store is re-read on **every request**,
  stat-gated on `(mtime, size, inode)` and reloaded atomically, so a removed hash is dead before the
  next request — no restart, no TTL, no grant cache. The next call is a 401 (`token_revoked`),
  byte-identical to an unknown token. An in-flight request that already passed L0 completes (bounded
  by 5 s / 30 s). **Empty store = nobody**, never "no auth configured"; a truncated file is
  `verifier_store_unreadable` (503), not an open door.
- **Rotation:** `tokens` is a list per caller — add the new token beside the old, switch the client,
  delete the old. Zero-downtime; both token ids appear in the audit so the window is measurable.
  Overlap in hours, not weeks.
- **Expiry (adopted):** `expires_at` enforced at L0 (`401 token_expired`, audit-visible). Default 90
  days on Path B tokens, optional on Path A. This is the cheapest mitigation for residual risk 2: no
  new component, no new kind, one comparison against the clock.
- **Revocation is authority, not data.** A revoked caller's memories and pads remain in the vault,
  owned by its id. Removing them is a separate local decision (`shards memory forget`,
  `shards scratch clear`). Say this at signoff: "revoke dot" does not mean "erase dot".

### 6.9 What this matrix cannot enforce

1. **Record-level ownership.** `get`/`append`/`update`/`supersede` take a `target`; the daemon cannot
   read the record's owner and the core acts as `cfg.agent()`, so a C1 holder can touch another
   caller's **shared** memory by id. v1 mitigation: C1 holders are the owner's own agents, every write
   is audited, and new records are stamped with the injected `owner`.
2. **`private` is not enforced remotely, in either direction.** Writes are refused (§6.3); reads are
   *not* filtered by visibility. `me = cfg.agent()` means a caller holding a memory-read grant sees
   exactly what the core agent sees, **including the core agent's own `private` rows**; other agents'
   rows are hidden only because the configured agent cannot see them — a courtesy artifact of `me`,
   not authorization. The daemon cannot filter: it has no principal and reads no records. The v1
   controls are explicit rather than implied: (a) `private` writes are refused; (b) memory-read grants
   are opt-in per caller, so a caller whose `ops` omit memory reads reaches no memory row — dot's
   entry carries no memory reads unless the owner accepts that dot can see the core agent's private
   memories. Real per-row visibility arrives with A5.
3. **`mine` is agent-relative** and is rewritten, never passed through.
4. **Two writers, one shared memory.** No conflict detection: last append wins. `memory_append` is
   additive so the damage is an interleaved body; `memory_update` is a field rewrite and can clobber a
   concurrent change. Acceptable between the owner's own agents; unacceptable for a general remote
   surface, and stated as such.
5. **Dot cannot create a scratch pad.** No create-only mode exists (`src/domain/scratch.rs:96-124` is
   create-or-replace) and the daemon cannot check existence. Pads are pre-created by codex or the
   owner; `append` on a missing pad is `not_found` / code 3 with an actionable message. A dot-owned pad
   needs an `if_absent` mode on `scratch_set` (Q5, repo change).
6. **The retrieval backend is not on this surface.** Whatever wins in §5 must arrive through these
   same verbs and must never become a daemon-local index.

---

## 7. Credentials

| ID | Credential | Lives (plaintext) | Presented as | Rotated / revoked by | Scope | Must never be |
|---|---|---|---|---|---|---|
| C1 | per-caller MCP bearer | the caller's own secret store only | `Authorization: Bearer` on every `POST /mcp`; **header only** | the daemon's admin command (`issue`/`revoke`, same shape as the retired gateway's `grant`); hash added/removed, effective next request | tool allowlist + `read_only` + `path` | in the vault, in the daemon image, in Cloudflare config, in any log |
| C1′ | SHA-256 of C1 at rest | `<state-dir>/remote/callers.json`, 0600, outside the vault | — | same command | — | in the vault |
| C2 | core network bearer (**hardening only**) | `<state-dir>/core.token`, 0600, on the host | `Authorization: Bearer` to the core's tailnet listener | `shards core token rotate --network`; the daemon's copy refreshed in the same step | core `scopes` (`["read"]` default; `["read","write"]` must be listed) | off the host, in a log, in the caller's config |
| C3 | Cloudflare Access service token (Path B, edge) | dot's MCP client config | `CF-Access-Client-Id` / `CF-Access-Client-Secret` **to the edge** | Cloudflare dashboard/API | edge admission only | treated as application authentication, forwarded, or used as an actor |

**Why C1 is the only required credential.** The daemon reaches the core over the socket, which
authenticates the *process* by peer uid; no cloud service sits in the middle that must prove itself.
This is a real simplification over the retired design, which needed a connector token *because* a
third-party adapter forwarded the request.

**C1 properties.** One token per caller, so revocation is per device. Constant-time compare, store
re-read per request (no cached principal ⇒ no revocation window), `401` with `WWW-Authenticate: Bearer`
and **no** `resource_metadata` (there is no authorization server; advertising one sends clients into a
dead OAuth loop). Token format reuses the proven private-surface shape: random 256-bit secret, shown
once, stored only as a SHA-256 verifier. `expires_at` optional per entry.

**C2 exists only in the separate-uid posture**, and it is the only upstream that can enforce a
read-only scope *inside the core*. It brings a real cost the owner should see before choosing it:
with `expose = "tailnet"` the core's network listener derives the actor from `[core.network].actor`
and refuses any `owner`/`agent` argument that differs (`tech-resident-core-transport.md:55-57`). So
the hardening posture **cannot** inject per-caller `owner = "dot"` — every forwarded write acts as one
fixed actor label. Containment improves; per-caller attribution is lost. That is Q1, and it is why
Path B writes are not simply "more gate rows".

**What is never a credential:** `Tailscale-User-Login`, `CF-Connecting-IP`, `CF-Access-*` after the
edge, any `Origin`, any cookie, and any identity argument inside the tool args. The daemon must not
create a second, weaker identity rule beside the core's `identity_mismatch`.

---

## 8. Fail closed — the error contract

The daemon has no fallback by construction, so every core state maps to a response, never to data:

| Core state | Daemon answer | Kind / code | Retry? |
|---|---|---|---|
| socket absent / refused / reset **before send** | 200 + `isError: true` | `core_unavailable` / 1 | once, only before the body is sent |
| read exceeds the 5 s client deadline | envelope | `core_timeout` / 1 | no automatic retry; the caller retries the read |
| mutation exceeds the 30 s deadline | envelope | `outcome_unknown` / 1 | **never** resend; re-read to reconcile |
| 401 from the core (C2 unknown) | envelope | `unauthorized` / 1 | no |
| 403 from the core | envelope | `forbidden` / `scope_denied` / `identity_mismatch` | no |
| 409 | envelope | `protocol_mismatch` / `core_version_mismatch` | no; name both versions |
| 413 | envelope | `payload_too_large` / 2 | no |
| 429 / 503 / 504 | envelope | `rate_limited` / `core_busy` / `core_timeout` | 429/503 only as the contract allows |
| 500 | envelope | `internal` / 1, no trace in the body | no |
| C1 missing / unknown / revoked / expired / wrong path | `401` + `WWW-Authenticate: Bearer`, empty body | `unauthorized` / 1 | the caller fixes the token |

Rules that make this fail-closed rather than merely error-prone:

- **No local answer, ever.** Not an empty list, not a cached hit, not "best effort". An empty list that
  means "the core is down" is a lie the model will act on — the same lie P1 in §5.4 tells today.
- **No retry after the body is sent.** A retried mutation is a duplicate write; `outcome_unknown`
  exists for exactly this.
- **Preserve the core's envelope.** Kind and code are the contract; the daemon may not rewrite them
  into a uniform 500 or into MCP's generic `isError` text alone. The MCP result carries both the text
  block and `structuredContent` so a machine caller can key on `kind`.
- **`tools/list` may still answer while the core is down** — the tool table is static and carries no
  vault data, so it is not a fallback.
- **One version per process group.** The daemon sends `x-shards-protocol: 1` and its own semver, and
  forwards a 409 verbatim; it never silently downgrades and never falls back to the linked library (it
  has no vault to link).

---

## 9. What is reused, retired, and not invented

### 9.1 The daemon's body: a small Rust binary (D7)

Two candidates were on the table: repoint the existing Node adapter (`services/shards-remote`), or cut
a small Rust binary. **This document decides Rust**, on evidence, not taste:

- The daemon's whole job is the core contract, and `shards::core_client` **already implements it** in
  the library: `pub mod core_client` with `CoreClient::new/in_run_dir/loopback`, `call`, `call_shaped`,
  `health`, `vault_digest`, deadlines (`with_deadline`), and the retry-before-send predicate
  (`before_send`) — i.e. the socket, the digest, the headers, the 5 s/30 s budgets and the
  `outcome_unknown` rule are one dependency, not a re-implementation.
- The tool table is `src/mcp/schema.rs::tools_list(ToolProfile)` **in-process**. A Rust binary needs no
  build artifact and no copied table, which removes the drift class that produced §5.4's P1 — a second
  decoder of a format the first producer had already changed.
- The Node adapter is not free: it owns the SDK, the Vercel supervisor, the HTTPS/CONNECT client and
  the connector credential — none of which is used here — and its upstream is a cloud gateway. Every
  one of those is code the new design must delete before it can be trusted.
- **One small library addition it depends on.** `CoreClient` is built with a token today — its
  constructor and `exchange` read one (`src/core_client.rs:186,273`) — while the daemon's UDS hop
  authenticates by peer uid and carries **no** token (§2.4 TB4, §7). A1 therefore needs a token-free
  UDS constructor on the library (e.g. `CoreClient::new_uds`), so the daemon never holds or sends a
  credential the socket does not check. It is additive, and it replaces rather than copies the retired
  gateway's `core_config`-driven client.

What is carried over from the retired pair is **semantics, not files**: the stateless Streamable HTTP
face (one JSON-RPC per POST, no session, no SSE, GET/DELETE 405), the auth-before-MCP-parse ordering,
the token shape and 401/403 behaviour proven in the 2026-11-04 single execution
(`docs/spec/flows/delivery/plan-private-mcp-deployment-acceptance.md:8`), and three guard habits from
`crates/shards-gateway` worth lifting: request filtering by `Host`/`Origin` (`http.rs`, which
**allowlists one configured origin** and must instead refuse every `Origin` here), hash-at-rest
verifiers with strict validation (`grants.rs:223-240`), and constant-time comparison (`subtle`). Those
are patterns while writing the new crate; the gateway's registry, RPC v1 and `vault_path` are exactly
what C-I forbids and are not revived.

Proposed crate: a new binary crate (working name `crates/shards-daemon`; the name is an implementation
detail, decided in the implementation card). It depends on the `shards` library; it adds no async
runtime to the core or the CLI.

### 9.2 Retired

- `shards-gateway`'s **authority** role (registry + RPC v1 + `vault_path`/`core_config`). Its per-space
  policy matrix (`src/mcp/remote.rs`) depends on the vault config and therefore **cannot** move into
  the daemon without violating §2.6 — content-dependent rules stay in the core; the daemon gets a tool
  allowlist, nothing more.
- The **connector token**: there is no third-party adapter to prove itself.
- The **Vercel** ingress and `services/shards-remote`'s deployment shape.
- Crate/service deletion trails A6, after the daemon serves both paths (§11).

### 9.3 Not invented

No new route, verb, error kind, token format, MCP transport feature, or permission model. The reused
inventory: the core contract (routes, envelope, headers, deadlines, watchdogs, version refusal, bind
rule); the MCP face contract; the error kinds (`core_unavailable`, `core_timeout`, `outcome_unknown`,
`unauthorized`, `forbidden`, `scope_denied`, `identity_mismatch`, `payload_too_large`, `rate_limited`,
`protocol_mismatch`, `core_version_mismatch`, `internal`, `unknown_tool`, `bad_request`); the token
shape; and the tool schemas.

---

## 10. Open questions — owner decisions, with a recommendation

| # | Question | Recommendation |
|---|---|---|
| Q1 | **The actor gap.** `shape=mcp` carries no actor, so record-level privacy and per-caller ownership are impossible remotely; and the separate-uid posture (§7 C2) *replaces* per-caller owners with one `[core.network].actor`. Accept `x-shards-actor` (or a per-caller principal) on `shape=mcp`? | **Yes, as its own contract change, before any Path B write.** It is the one change that turns the matrix from containment into attribution, and it is not a daemon change — the daemon cannot invent it. |
| Q2 | **Path A write posture.** Same-uid + systemd filesystem sandbox (one unit file) or separate uid from day one? | **Same-uid + sandbox** for A2: codex can already write the vault as a local agent, so the sandbox narrows the *new* network path at the cost of one unit file. State the blast radius in the signoff. |
| Q3 | **C3 for reads, or only for the first write release?** | **On from the first Path B release** (reads included): one dashboard object, one header pair, and it is the only control that answers unauthenticated scanning. |
| Q4 | **Cloudflare ops.** Is a domain zone on Cloudflare available (else `workers.dev` for dot)? What is the account spend limit? Who installs `cloudflared` on the vault host (it is outside `remote`'s provisioning)? Access session duration / does dot's client keep custom headers across redirects? | Answer before A3; none is a design blocker. Prefer `cloudflared` **on the vault host** (one hop, no dependency on Path A being up). |
| Q5 | **Dot-owned scratch pads.** Pre-create pads by codex/owner, or add `if_absent` to `scratch_set`? | **Pre-create** in v1; `if_absent` is a repo change to discuss only if dot needs to own pads. |
| Q6 | **`shards_scratch_clear` as an MCP tool?** | **No.** Keep clear as a CLI verb; over the wire it is `scratch_set` with an empty body plus the `scratch.write.clear` token. |
| Q7 | **The owner roster.** A caller id that writes memory must appear in `[tasks].collections` or `memory_new` fails `validation`. Document, or give the daemon a hint? | **Document.** The daemon must not grow a vault-config reader (§2.6). |
| Q8 | **Is ~500 ms per recall acceptable** for `session-start` and the desktop? | Yes in an agent loop; if the UI matters, the lever is a resident `indexed`, decided with #109 — not a vector store. |
| Q9 | **The `indexed` version floor.** | Record `>= v0.0.11` (`indexed.search/1`) where `indexed` is documented as a dependency, and make shards fail **loud** when the payload moves again. |
| Q10 | **Gateway and Node adapter disposition.** | **Retire both** in A6, after the daemon serves both paths. Keep them behind a deprecation note until then; do not revive the registry. |
| Q11 | **Log export** (both audit trails are local). | Separate decision with its own privacy cost; not this design. |
| Q12 | **Token expiry default** (adopted `expires_at`): 90 days on Path B, optional on Path A? | Adopt; adjust in `callers.json` per device. |

---

## 11. Phased implementation — starts only after signoff

Two tracks. **Track A is this design and begins with A0, which is the signature recorded in the spec.**
Track B is the local adapter repair and may proceed independently because it touches no network face.

| Phase | Goal | Entry criterion | Exit criterion (the gate) | Ships to |
|---|---|---|---|---|
| **B (independent)** | Repair the `indexed` adapter: P1 decoder, P2 floor, P3 spaces, P4 collection creation, P5 binary resolution; conformance test against the **real** binary | none — local only, #109 | `shards search --engine indexed` and `memory recall` return the same memories the built-in ranker does on a probe vault | code, no network |
| **A0 — the signature lands in the spec** | Apply Appendix A to `tech-resident-core-network-threat-model.md`, apply A.9 to `tech-resident-core-transport.md`, bump both `updated:` fields, link this document from the surfaces/architecture hubs, `vibe-spec validate` | this document merged (gate row 1) | gate row 1 is true *in the files*, not only in the PR; validate clean | docs |
| **A1 — daemon skeleton, Path A read-only** | Crate reusing `core_client` plus a token-free UDS constructor (§9.1) and `schema`; two loopback listeners; C1 auth before MCP parse; tool table filtered by grant; **the read-reachable argument rules of §6.3 live here, not in A2**; structural response redaction; forwarding; audit incl. the two-step `forwarded`/`complete` record; fail-closed errors; `tailscale serve` at `PA` only; internet listener bound but unpublished and `read_only` | A0 exit | rows 3, 4, 6, 9, 10 pass live; a read-only caller sees 4 tools (`memory_get`, `memory_list`, `scratch_get`, `scratch_list`) — six once Track B exits — and 403 on everything its grant excludes with no `core-audit.log` line; `scratch_list all_agents:true` → 403 `all_agents_not_granted`; a forged `agent` → 403 `identity_mismatch`; a `/`-shaped `name` → 400 `path_shaped_argument`; `shards_search` with `"notes,scratch"` → 403 `scratch_search_not_granted` and with `spaces` omitted → 400 `spaces_required_remotely` — this pair ships in whichever phase first exposes retrieval (§5.4), never later; `shards core stop` → `core_unavailable`, no empty list | code + a local run |
| **A2 — Path A writes for codex** | **Write-side** identity injection + the write refusals (`owner`, `scope: private`, `supersedes`, `expires`, `timestamp`, truncation) — the read-reachable rules are already live from A1; codex/tailnet-reader rows of the matrix; `expires_at`; systemd sandbox unit; revocation drill | A1 exit + Q2 answered | rows 1, 3, 4, 6, 8, 9, 10; codex `memory_new` lands `owner = codex`; every write refusal in §6.5 exercised; a dot-shaped call would 401 (dot does not exist yet) | codex, tailnet |
| **A3 — Path B reads (dot)** | `cloudflared` unit + tunnel + DNS + Access service-token policy; `dot` caller entry, `path = "B"`, reads only; dot's grant carries retrieval tools **only if Track B has exited** (§5.4) | A2 exit + Q4 answered + the owner has signed | rows 1–4, 6, 9, 10 on the live path; gate row 5 live (mutating tool on the internet listener → 403); Path B write attempts refused; dot sees 4 tools — 6 with Track B exited — and never the core agent's `private` rows filtered out on its behalf (§6.9) | dot, read-only |
| **A4 — Path B writes (dot)** | **Blocked on Q1.** Under the current contract, writes from a separate uid require C2, and C2 forces one `[core.network].actor`, so `owner = dot` can no longer be injected; under the same-uid posture, a parser RCE on the internet-facing process reaches the vault | Q1 answered **and** all ten rows | all ten rows + per-caller ownership preserved in `core-audit.log` | **not scheduled** |
| **A5 — actor at the core (optional, separate design)** | Accept `x-shards-actor` (or a principal) on `shape=mcp`; per-caller visibility becomes real; record-level authorship enforceable | owner decision + its own spec change | — | unblocks A4 and closes §6.9 limits 1–3 |
| **A6 — retire the old pair** | Delete `crates/shards-gateway` and `services/shards-remote`; replace the four `tech-surfaces-private-remote-mcp-*` parts and `docs/private-remote-mcp.md` with a pointer to this design; update the surfaces hub | A3 in use | no dangling links from the retired docs; `vibe-spec validate` clean | docs + tree |

**Do not start A1 before gate row 1.** The two things that look like harmless head starts are the two
that create the risk: creating the Cloudflare tunnel (it makes the origin reachable, protected only by
an Access app nobody approved) and issuing a C1 token (it is a live credential for a service that
does not exist yet). Track B is exempt because it changes nothing off-machine.

---

## 12. Acceptance test — red-capable, in the order a worker meets it

Design-level (answerable from this document alone):

- [ ] Trace one `shards_memory_new` from dot and one `shards_search` from codex; name per hop what
      authenticated it: WireGuard/ACL (device), C1 (caller), peer uid (process), `core.lock` (writer).
      Name which is *not* in the chain on Path B.
- [ ] State what WireGuard proves. Anything like "the caller is trusted" is a fail.
- [ ] Show where a `Tailscale-User-Login` header is consumed. Anywhere but the audit line is a fail.
- [ ] Show why a codex token on Path B is refused, and which field does it.
- [ ] Show the port `tailscale serve` publishes and prove it is the daemon's, not the core's.
- [ ] Confirm the two paths cannot be confused by a header (two ports, one per path).
- [ ] Confirm the daemon's config has no vault path and loads no vault config.
- [ ] List the residual risks; Cloudflare-sees-plaintext, stolen-token-until-revocation **and** the
      fact that a memory-read grant reaches the core agent's own `private` rows must appear.

Implementation-level (each has a real wrong answer):

- [ ] A read-only entry: `tools/list` shows 4 — 6 once Track B has exited (§5.4); each other tool is
      403 `scope_denied` and a withheld retrieval tool is 404 `unknown_tool`; `core-audit.log` has **no**
      line for those attempts.
- [ ] dot: `memory_forget` → 403 `tool_not_granted`; the memory still exists on disk.
- [ ] dot: `memory_new` with `scope: "private"` → 403 `private_scope_unavailable_without_actor`; no file.
- [ ] dot: `memory_new` with `supersedes` → 403 `supersede_not_granted`; target unchanged.
- [ ] codex: `memory_update` with `expires` → allowed only with `memory.write.supersede`.
- [ ] dot would write `scratch_append` with no `agent` → lands at `<scratch>/dot/<name>.md`, not in the
      core agent's namespace (the bug this matrix exists to prevent).
- [ ] dot: `scratch_append` with `agent: "codex"` → 403 `identity_mismatch`; no file, no core call.
- [ ] any caller: `search` with `spaces: ["scratch"]` → 403 `scratch_search_not_granted`; with
      `spaces: "notes,scratch"` → the same 403; with `spaces` omitted → 400 `spaces_required_remotely`;
      no core call in any of the three.
- [ ] unknown / revoked / expired / wrong-path token → four 401s with identical bytes and empty bodies,
      four distinct audit reasons.
- [ ] remove a hash while a session is live → the very next call is 401, no restart.
- [ ] `rm callers.json` or write garbage into it → 503 `verifier_store_unreadable`; nothing forwarded.
- [ ] `shards core stop`, then `memory_get` (or `memory_recall` once Track B has exited) → 200 +
      `isError`, `core_unavailable`, code 1; **no** `results: []`, no cached hits.
- [ ] a mutation whose response is lost → `outcome_unknown`; the daemon does not resend.
- [ ] `grep -r '<vault path>' <daemon config and argv>` → nothing; forced local-write path returns
      `daemon_local_write_refused`.
- [ ] every audited line has caller, token_id, identity_hint, operation, decision, result; no line
      contains an argument value or a body.

---

## Appendix A — proposed replacement text for the network threat model

Apply **in phase A0, immediately after the owner's merge** (gate row 1, D10, §4.5) — never before it.
Anchors quote the current file on `main`
2026-12-06 (`docs/spec/tech/architecture/tech-resident-core-network-threat-model.md`, 59 lines).

**A.1 Scope (replace the paragraph at lines 8–10).** Keep the existing sentences; add: *"It now covers
two faces, and says which is which: **the core's own tailnet listener** (a bearer-guarded port on the
core, the shape this model was written for) and **the published daemon** (a loopback process in front
of the core's socket, reachable on the tailnet through `tailscale serve` and, for one exception,
through a Cloudflare Tunnel). The daemon face is the remote MCP design's face; the listener face stays
valid only for deployments with no daemon. Both faces share one claim: a bearer token is the
credential, the wire is not an identity."*

**A.2 Assets and attacker classes (append).** *Assets, added:* the C1 verifier store, the daemon's audit
log, the Cloudflare tunnel credential, and *the tailnet's reputation*. *Attacker classes, added:* an
arbitrary internet host that knows the hostname; the Cloudflare edge as an on-path observer of dot's
plaintext; a holder of the Cloudflare account (who can change edge admission but does not hold C1); a
thief of a powered-off dot device (which holds C1). *Unchanged and still bounding:* a compromised agent
that can already run commands as the user.

**A.3 Bind rule (extend, do not replace).** Add a *daemon bind rule*: the daemon binds `127.0.0.1` and
`::1` only, has no expose mode, no bind override and no TLS listener; it is published by `tailscaled`
and, for dot only, by `cloudflared`; **two ports, one per path**, because the port is the only path
signal a remote caller cannot forge. And: *the daemon never fronts the core's loopback port* —
loopback is uid-trusted and token-free, so one wrong `serve` target converts an authenticated tailnet
surface into an unauthenticated one with a valid certificate; `tailscale serve status` must show exactly
one path to the daemon's port, as a startup/CI check rather than an intention. Same rule for
`cloudflared`.

**A.4 Threat row 4 (replace).** Forged identity headers (`Tailscale-User-*`, `CF-Connecting-IP`,
`CF-Access-*`) are **never an authorization input on either path**. Behind `serve` the Tailscale header
is set by `tailscaled` on the host — better provenance than a raw tailnet request, where any peer can
forge it — but it names a device/user, not an app caller, and does not exist on Path B. Behind the
tunnel the `CF-*` headers are set by the edge, but the daemon listens on loopback where any local
process can forge them. Audit labels only, recorded with the path that produced them.

**A.5 Threat rows 11–21 (append).**

| # | Threat | Control |
|---|---|---|
| 11 | An internet host probes or brute-forces Path B | C3 refuses before the tunnel when enabled; C1 is validated **before any MCP parse**; unknown/missing → 401 + `WWW-Authenticate`, empty body; per-token backoff (row 2) applies; only `/mcp` is published; `tools/list` sits behind auth so the surface cannot be enumerated anonymously |
| 12 | Cloudflare sees dot's plaintext | **accepted, dot only, stated.** The edge sees C1 and the memory/scratch bodies; it holds no vault, no path, no core token, and the tunnel is outbound-only. This is the strongest reason the tailnet is primary: a caller that can use Path A must not be given Path B |
| 13 | The Cloudflare account or tunnel credential is compromised | the tunnel credential buys only reachability — C1 still answers. **C3 is never the application credential**, so account compromise is not vault compromise. Revoking the tunnel and deleting the service token are two independent owner actions, neither touching the vault |
| 14 | C1 is copied off a caller | one token per caller so blast radius is one device; only a SHA-256 verifier at rest, 0600, outside the vault; header-only; **path-bound** so a tailnet token fails on Path B; `expires_at` enforced (default 90 days on Path B); revoke = delete the hash, effective next request. Rotation and revocation are manual; no device attestation |
| 15 | A captured request is replayed | TLS on both paths, so replay needs an attacker who can also write the wire; **no idempotency keys**, so a replayed mutation can duplicate. Reads are replay-safe. Named residual risk, not a control |
| 16 | A browser page reaches the daemon (CSRF, DNS rebinding) | any `Origin` refused 403; `Host` must be one of the port's own `public_names`; no CORS headers; no cookie auth, so a page cannot attach C1 ambiently |
| 17 | RCE in the exposed MCP parser | TB3 is the real boundary: in the initial posture the daemon runs as the vault uid, so a parser RCE reaches the vault as any local agent would — **plus** a network path. Hence the separate-uid posture before Path B writes, and C3 as a second independent refusal layer |
| 18 | The audit trail is self-reported and local | one append-only line per call: ts, path, caller, token id, tool, decision, status — no arguments, no bodies, no vault path. The core's `core-audit.log` is the second witness and the two must agree. A compromised daemon can write false lines; neither log leaves the host yet |
| 19 | The tailnet ACL is wider than the owner believes | the daemon sees a loopback peer, so the ACL is the **outer** control and shards cannot enforce it. The design documents the ACL as a deployment precondition and treats `tailscale status` / `serve status` as gate evidence |
| 20 | Resource exhaustion from the internet | body ≤ 16 MiB enforced before buffering; 8 concurrent calls; 1 s queue deadline → 503 `core_busy`; 10 s read / 60 s mutation watchdogs (row 9 unchanged); no unbounded queue and no per-caller state between requests |
| 21 | Path confusion — a request for one face arrives at the other | each port serves one path and one `Host` set; caller entries are path-bound; a mutating tool on the internet listener is refused regardless of grant while `read_only` holds there. The refusal is a config property, not a request-time guess |

**A.6 "What the listener refuses" (add the daemon's list).** The daemon refuses: any `Origin`; a `Host`
outside the port's own `public_names`; a body over 16 MiB; non-JSON; an unknown tool; a tool outside the
caller's grant; a mutating tool on the internet listener while it is read-only; a caller entry whose
`path` does not include the port it arrived on; any request without a valid C1 (including `/health`);
and any upstream that is not the core's socket. `host_*` never exists as an MCP tool. It never
authenticates with a `Tailscale-*`, `CF-*`, `Origin` or cookie value.

**A.7 Residual risk (append).** WireGuard hides the wire, not a stolen token (removing a device revokes
its path, not its token) · Cloudflare is on the path for dot by construction · the daemon is the
internet-facing code surface, and C3 narrows reachability, not consequence · no per-actor identity at
the core on `shape=mcp`, so every forwarded call acts as the configured agent and `private` stays a
courtesy filter · revocation is manual and total · mutation replay has no idempotency key · Cloudflare
account compromise removes C3, which reverts Path B to C1-only — a loss of depth, not a vault
compromise.

**A.8 "Later, explicitly not now" (replace).** `tailscale serve` is **no longer** "later": it is Path
A's publisher, fronting the daemon only. Still not now: per-actor principals at the core
(`shards-server` territory, but see Q1), idempotency keys for writes, device attestation, enforced token
rotation, shipping audit logs off-host, `tailscale funnel` (**never** — it publishes to the internet
without a tunnel the owner controls), SSE tailing over the network.

**A.9 One-line amendment to `tech-resident-core-transport.md:46-47`.** Replace *"`tailscale serve`,
Funnel, public DNS and any non-Tailscale interface are out of scope; a later `serve` mode must present
the same stable token from a loopback port, because `tailscaled` cannot vouch for the caller's identity
to the core."* with *"`tailscale serve` is specified by the remote MCP design for exactly one use: it
publishes the **daemon's** loopback port, and the daemon presents C1 there; it must never publish the
core's loopback port, which authenticates the uid and carries no token. Funnel, public DNS and any
non-Tailscale interface remain out of scope. `tailscaled` cannot vouch for the caller's identity to the
core, and the daemon treats its headers as audit labels only."*

---

## Appendix B — sources and verification level

**Repo, read-only, `main 13fbd8f` (2026-12-06).** `src/error.rs` (kind registry, `exit_code_for_kind`);
`src/core_client.rs` (`CoreClient::new/in_run_dir/loopback/call/call_shaped/health/deadline`,
`before_send`, `vault_digest`; `Shape::{Mcp,Cli}`); `src/mcp/schema.rs::tools_list(ToolProfile)` and
`ToolProfile::{All,Memory}`; `src/mcp/mod.rs` (`MEMORY_TOOLS`, `DESTRUCTIVE_TOOLS`);
`src/mcp/remote.rs` (the retired gateway's policy matrix and its `validation` collapse);
`src/domain/{owner,memories,scratch}.rs`; `src/model/memory.rs::is_visible_to`;
`src/search/{mod,indexed,corpus,health}.rs`; `crates/shards-host/src/bin/shards-host.rs:545-559` (actor
read only under `?shape=cli`); `crates/shards-gateway/src/{http,grants}.rs`;
`services/shards-remote/README.md:8-12`;
`docs/spec/tech/architecture/tech-resident-core-{transport,api,consumers,network-threat-model}.md`;
`docs/spec/tech/surfaces/tech-surfaces-private-remote-mcp-{1..4}.md`; `docs/private-remote-mcp.md`.

**Measurements** (all on the vault host, 2026-12-06, `shards 0.3.0`, `indexed 0.2.0.post0+gf3bf1fd04`):
a 40-file probe corpus in one collection; `indexed` recall 501–546 ms warm / 727 ms cold vs 2 ms
built-in BM25; `index create` 11.6–14.0 s; `index update` 383 ms; 173 KB per collection; the
`--min-relevance` floor sweep 0.45 → 0 docs, 0.30 → 2, 0.15 → 5.

**Vendor facts, fetched 2026-12-06** from the pages cited in the hosting evidence: Cloudflare Tunnel
(free on all plans, outbound-only, 4 long-lived connections), Access service tokens (no seat, Service
Auth policy), Workers limits (no HTTP duration cap while connected, 100 k req/day free, 100 MB body,
cannot reach `localhost`/private IPs), Workers VPC (VPC Service `host:port`, free in beta, requires
`cloudflared` ≥ 2025.7.0 and QUIC/UDP 7844), Durable Objects pricing, Cloudflare proxy timeouts
(125 s read / 900 s idle / 30 s write), Vercel limits (300 s Hobby / 800 s Pro-Ent **including
streamed responses**; all networking options egress; Secure Compute Enterprise-only; $20 Pro floor).

**Not verified, because nothing exists:** any daemon behaviour, any tunnel, any Access policy, any
token issuance. This document is a specification for approval, and every "live" cell in §0.3 is a
promise to produce evidence later, not evidence now.
