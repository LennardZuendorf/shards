# Resident-core spec gap report — approved set vs merged set (2026-12-05)

Task: `t_fbdddfcb`. Branch: `reconcile/resident-core-specs` (off `origin/main` @ `3211554`).
This note is an audit artifact, not a spec change: no `tech-*` file is edited here.

## Sources

| Set | Ref | Files |
|---|---|---|
| **A** — approved, reviewer-signed (10/10 round-2 execution lens), PR #172, **closed unmerged** | `origin/wt/t_f6a157fd` (`2412ac6`) | `docs/spec/tech/architecture/tech-core-service-{api,consumers,lifecycle,network-threat,transport}.md` (+ `decision`, `spike`) |
| **M** — merged, PR #173 → `44eed50`, then #176/#177/#178/#180 | `origin/main` = `3211554` | `docs/spec/tech/architecture/tech-resident-core-{api,consumers,design,lifecycle,network-threat-model,transport}.md` |

Line refs are line numbers inside the file as committed (`A/lifecycle:15` = line 15 of
`tech-core-service-lifecycle.md` on the A branch; `M/lifecycle:26` = line 26 of
`tech-resident-core-lifecycle.md` on main). Quotes are verbatim; `…` marks a trim, never a
paraphrase.

**Verdict vocabulary** (one per item, as the task requires):

- **PORT AS-IS** — the approved wording is the more precise contract; copy it over.
- **PORT + ADAPT NAME** — the substance is right, the identifier (command, kind, file, header)
  must follow the name the code or the rest of main already uses.
- **DROP (main wins)** — main is more precise, or the approved clause is stale versus shipped
  code; keep main and record why in the porting commit.

## Bottom line — why this is not a cosmetic merge

The two sets are not two drafts of one text. They are two *different contracts*, and main is
already living with both:

1. **The merged server follows the approved set; the merged client follows main's set.** Phase 1
   (`crates/shards-host`, #180) uses `--service`, `<state-dir>/core.sock`, no token on the socket,
   `core.json` with `socket`/`listener`, and `GET /api/health` → `{ok, …, idle_ms}`. Phase 0
   (`src/core_client.rs`, #176) looks for `~/.shards/run/shards-<hash12>.core.sock`, requires
   `shards-<hash12>.core.token`, and parses `{status, …, idle_exit_in}`. **They do not meet at the
   same path, the same auth model or the same health schema.** No consumer wires `CoreClient` yet
   (phase 3 does), so the defect is latent rather than user-visible today — and it is certain.
2. **The conflicts are numeric and behavioural, not editorial.** Four numbers disagree outright —
   state-dir layout, the socket token, the body cap (16 MiB vs 1 MiB) and idle exit (120 s vs
   300 s) — and three behavioural rules do too: `host_*` scope, harness strictness and whether the
   app may kill the core on quit. A "both are fine" port would leave main self-contradictory.
3. **Three approved clauses are already stale versus code, not just versus main** — exact-version
   handshake, `getpeereid`, and `--rotate-token` naming. They must be dropped or renamed, not
   ported blindly. Everything else in the approved set is still the higher-precision text.

So: port the approved set as the contract, correct the three stale clauses, and keep main's
additions where they are strictly more precise (list in §8). Code alignment is a separate card
(§10).

---

## 1. `tech-resident-core-lifecycle.md`

| # | A (approved) | M (main) | Verdict |
|---|---|---|---|
| **L1** ★GAP 2 | `A/lifecycle:13` — "Key = first 16 hex of `sha256(canonical vault path)`; state dir `$XDG_RUNTIME_DIR/shards/<key>/` when set, else `~/.shards/run/<key>/`. Dir 0700, files 0600: `core.sock`, `core.lock`, `core.json` (pid, version, protocol, socket, listener, started_at, vault, in_flight), `core.token` … `core.log`." | `M/lifecycle:21-24` — "The core holds the existing per-vault watch lock for life: `$XDG_RUNTIME_DIR/shards-<hash12>.watch.lock`, else `~/.shards/run/`, where `<hash12>` is the first 12 hex characters … It reuses `storage::acquire` — `O_EXCL`, `flock`, pid, TTL and `(dev, ino)` compare-and-swap reclaim — not a second lock." | **PORT AS-IS.** Main describes a design that was not built: the merged core takes `<state-dir>/core.lock` with `flock` and no TTL (`crates/shards-host/src/core_service.rs:25-66,113-140`); the watch lock is untouched. |
| **L2** | `A/lifecycle:14` — "`core.lock` is held `flock(LOCK_EX\|LOCK_NB)` for the process lifetime: the kernel releases it on death, so there is no stale-pid heuristic and no TTL that could reap a healthy core. Entity locks (`storage::lock`, O_EXCL + pid + TTL) are **not** reused for it." | `M/lifecycle:21-24` (same paragraph as L1, "reuses … TTL") | **PORT AS-IS.** This is the load-bearing argument the PR #172 review signed off; code matches. |
| **L3** ★GAP 1 | `A/lifecycle:15` — "a **`--service` invocation** that loses prints the owner pid from the manifest and exits 0 — it never turns into a client. Neither removes anything it does not own (inode CAS); neither trusts a pid heuristic." | `M/lifecycle:26` — "A second core, or `shards watch`, exits 4 and names the pid holding the lock." | **PORT AS-IS.** Code: `report_owner` prints the pid and `return 0` (`crates/shards-host/src/bin/shards-host.rs:813-832`). Main's exit 4 is wrong twice over: wrong code, and it conflates the core with `shards watch`. |
| **L4** ★GAP 1 | `A/lifecycle:9` + `A/lifecycle:20` — "starts `shards-host` as a service" / "spawn `shards-host --service` with the vault the consumer resolved (`--vault <canonical path>`, plus `--config <path>` when one was in play) detached (own session, stdin `/dev/null`, stdout/stderr to `core.log`)". | `M/lifecycle:12-13` — "spawns the sibling `shards-host` detached (`stdin` null, output to the core log)" — no `--service`, no `--vault`/`--config`. | **PORT AS-IS.** `--service` is a real flag with distinct loser semantics (L3); without it a reader cannot tell the two spawn paths apart. |
| **L5** | `A/lifecycle:19` — "Connect to `core.sock`; connected → handshake (`GET /api/health` + `x-shards-protocol`), then call." | `M/lifecycle:11-13` — "probes the per-vault socket. No healthy answer: it takes the singleton lock …" — no per-call handshake named. | **PORT AS-IS.** The header name is the contract; main only names it three files away. |
| **L6** ★GAP 3 | `A/lifecycle:21` — "Readiness budget **2 s**, poll 5 ms — ~100× the measured 17.9 ms start-to-health. Ready means the socket accepts a connection and health reports our `protocol`." | `M/lifecycle:13` — "polls `GET /api/health` for up to 2 s." | **PORT AS-IS.** Keeps the budget, adds the poll interval, the 100× margin and the definition of "ready". `tech-performance-budgets.md:14` already carries the 17.9 ms measurement, so the two documents agree. |
| **L7** ★GAP 3 | `A/lifecycle:22` — "Timeout → kill the child we spawned, clear its state under the flock, fail `core_spawn` naming the log path. A client kills only a core it spawned, and never one mid-request." | absent | **PORT AS-IS, with one wording fix.** "clear its state under the flock" must say *only if the lock is held by us*; otherwise it collides with L3 ("Neither removes anything it does not own (inode CAS)"). Suggested replacement: *kill only the child we spawned; clear its state only while holding `core.lock`; fail `core_spawn` naming the log path.* |
| **L8** | `A/lifecycle:26` — "requires the same `protocol` and an **exact** `version`; otherwise kind `core_version_mismatch` (exit 1) naming both versions and `shards-host --shutdown`." | `M/lifecycle:35-39` — "Same `protocol` integer is compatible. Additive fields and new tools do not bump it… A semver major mismatch is refused even when the protocol integer matches." | **DROP (main wins) — split the kind names.** Exact version would refuse a patch upgrade mid-flight; code already does protocol + semver-major (`src/core_client.rs:345`). But main's single `version_mismatch` is not what code emits: `ShardsError` has *both* `CoreVersionMismatch` and `ProtocolMismatch` (`src/error.rs:288-292`) and the server answers 409 `protocol_mismatch` (`shards-host.rs:412-431`). Port main's rule, approved's two kind names. |
| **L9** | `A/lifecycle:27` — "A mismatch is never repaired by killing the pid: another consumer may be mid-call. Idle exit heals it, so after an upgrade the next call works once the old core retires." | `M/lifecycle:38` — "The client never auto-kills a core and never falls back." | **PORT AS-IS.** Main states the prohibition, not the healing mechanism; the second sentence is why the window is bounded. |
| **L10** | `A/lifecycle:28` — "Early retirement only through the authenticated `POST /api/shutdown`, and only while health reports `in_flight: 0`; then the client waits for the flock and spawns its own." | `M/lifecycle:15` — "`POST /api/shutdown` … graceful stop; `shards core stop` uses it" | **PORT AS-IS.** Code refuses with `core_busy` while calls are in flight (`shards-host.rs:491-500`); main's line would let a stop cut a live write. |
| **L11** | `A/lifecycle:32` — "Default idle timeout **120 s** with no `/api/call`, no `/api/events` subscriber and `in_flight: 0`. An open but idle connection does **not** keep it alive… `[core].idle_timeout_s` / `SHARDS_CORE_IDLE_TIMEOUT`; `0` means never (app-supervised, `shards watch`)." | `M/lifecycle:41-42` — "Default 300 s with zero in-flight calls and zero attached clients; every request resets it. The desktop starts the core with `--pin`…" | **PORT AS-IS, with the number flagged for the owner.** 120 s is the reviewed number and the spawn it saves costs 17.9 ms; 300 s only trades honesty for fewer spawns. Porting 120 s means `M/lifecycle:41` and `M/design:27` change together. `--pin` survives as the desktop's spelling of `idle_timeout_s = 0` (PORT + ADAPT NAME). |
| **L12** | `A/lifecycle:32` — "remove **socket + manifest only** under the flock… `core.token` is **not removed**: it is the persistent network credential and must survive idle exit and `--shutdown`… only `shards-host --rotate-token` replaces it, and the per-launch loopback dev token dies with its listener." | `M/lifecycle:43` — "On exit the core removes socket, token and lock"; `M/lifecycle:53-54` — "the next consumer reclaims, unlinks the refused socket and spawns with a new token." | **PORT AS-IS.** Main contradicts itself: `M/transport:43` requires a token "stable across restarts because remote clients cannot read a per-launch file". Code today has only the per-launch `core.http-token` (`core_service.rs:27-29`), removed on drop — consistent with A. The network token is phase 6; the spec must not promise to delete it. |
| **L13** | `A/lifecycle:32` — "A connect that races the exit re-runs the spawn protocol once, so idle exit is never an error." | absent | **PORT AS-IS.** One sentence, closes the "spawn vs. exit race" class. |
| **L14** | `A/lifecycle:33` — "That daemon was *installed*, *required* and *supervised independently of demand*… This core caches nothing, is started by the consumer that needs it, stops itself when unused, and `shards init` still installs no process, no login item and no supervisor. With it down, the next call starts it inside the same command." | `M/lifecycle:46-47` — "**Invariant 1, restated: no process is required, and no spawned process is permanent.** A pinned desktop core is the exception the app already had; it is not a daemon." | **PORT AS-IS** (add), keep main's restatement. Main states the conclusion; A states the distinguishing test a future reviewer can apply. |
| **L15** | `A/lifecycle:37` — "**Lock held, no socket after the 2 s budget**: `core_spawn` naming the log path and owner pid." | `M/lifecycle:49-52` — dead-pid/aged-lock and stale-socket cases only. | **PORT AS-IS.** The half-started core is the case a user actually hits; main has no row for it. |
| **L16** | `A/lifecycle:38` — "**Wedged** (connect ok, no reply): `core_timeout` after the call deadline, naming socket, pid and `shards-host --shutdown`; never auto-killed. **SIGKILLed**: flock and socket file go with the process, so the next call respawns and removes the orphan under the new flock." | `M/lifecycle:53-56` — "Leaves lock, socket and token; the next consumer reclaims…"; "**Wedged core.** The 5 s client wall clock turns a hang into exit 1; recovery is `shards core stop` then retry". | **PORT + ADAPT NAME.** Port the `core_timeout` kind and the "socket, pid, log" triple; keep `shards core stop` as the user-facing command (the shipped client already prints it, `src/core_client.rs:61-62`) and name `shards-host --shutdown` as what it calls. Drop main's "new token" for the reasons in L12. |
| **L17** | `A/lifecycle:15` — "a **consumer** that loses the spawn race polls the readiness condition and proceeds as a client" | `M/lifecycle:14` — "A simultaneous loser waits for the winner instead of spawning; two consumers never produce two cores." | **PORT AS-IS** (merge). Both true; A names the mechanism (poll the same readiness condition), M names the invariant (one core). |

### Main-only lifecycle material to keep

| # | M clause | Verdict |
|---|---|---|
| ML1 | `M/lifecycle:16-19` — "No `shards-host` binary, or a lock held by `shards watch`, means no core can exist: the consumer uses the linked core and prints one stderr notice; it does not retry mid-command… Distribution must ship `shards-host` beside `shards`; a CLI-only install stays linked." | **KEEP (main wins).** A's absolute "no per-call fallback" (`A/consumers:29`) is unimplementable when the binary is absent; main's rule is the narrower, testable version. §4 C7 records the drop on the A side. |
| ML2 | `M/lifecycle:27` — "The core owns the watcher and interim Todoist loops; long-running `shards watch` cannot coexist." | **KEEP.** Real commitment (also spike §Next); A is silent. |
| ML3 | `M/lifecycle:50` — "The log is `~/.shards/run/shards-<hash12>.core.log`, truncated at spawn." | **KEEP CONTENT, ADAPT PATH** to `<state-dir>/core.log` (L1). Truncate-at-spawn is main-only and correct. |
| ML4 | `M/lifecycle:51-52` — "Unlink only after the lock is held and a connect is refused; never while the lock is live." | **KEEP.** A says "Neither removes anything it does not own (inode CAS)" but not the unlink ordering. |
| ML5 | `M/lifecycle:58-59` — "`shards core status\|stop` answer from the lock and socket. `stop` asks the core to shut down over the authenticated socket, and signals the pid only when the socket cannot answer and the lock still belongs to this vault, so a recycled pid is never killed." | **KEEP.** A has no user-facing status/stop story at all, and the recycled-pid rule is a real safety property. |
| ML6 | `M/lifecycle:28-33` — "Socket, token and log names use the same vault digest. Every reply states the vault it served; a mismatch is an error, never a silent cross-vault answer."; `x-shards-protocol`, `x-shards-client: <semver>`, `x-shards-vault: <hash12>`, health "`{status, version, protocol, vault, pid, idle_exit_in}`" | **KEEP HEADERS + VAULT ECHO, FIX HEALTH + LENGTH.** The vault-digest binding and the echo are main-only and worth keeping; `hash12` becomes the 16-hex key (L1); the health body contradicts both the shipped server and `M/api:14`, so this line must be replaced by A's field list. |
| ML7 | `M/lifecycle:35-37` — protocol bump rules ("a renamed tool, a new required argument or a changed error shape does") | **KEEP.** A's evolution rule (`A/api:39`) lacks "new required argument" and "changed error shape"; main's is the superset. |
| ML8 | `M/lifecycle:18-19` — distribution must ship `shards-host` | **KEEP.** Mirrors the rollout gate; A omits it. |

---

## 2. `tech-resident-core-transport.md`

| # | A | M | Verdict |
|---|---|---|---|
| **T1** | `A/transport:13-17` — the three-listener table: UDS "**on**, every start"; loopback "off; on for browser dev (Vite), or when the socket path is unusable"; tailnet "off; opt-in `[core].bind`", each with its own authenticator and guard. | `M/transport:8-9` — "Two local paths … and one opt-in tailnet path… only reachability and authentication differ." | **PORT AS-IS.** The table is the contract: who authenticates, who is guarded, and which listener is on by default. Main's prose loses the guard column and the default-off fact for TCP. |
| **T2** | `A/transport:15` + `A/transport:19` — UDS authenticator "socket permissions + peer credentials", guard "none (no `Host`, no `Origin`, no token…)" / "This is the authenticator: no secret crosses a socket, so none can be read out of a file." | `M/transport:14-16` — "The 0600 bearer token `shards-<hash12>.core.token` is still required: socket permissions prove the user, the token proves the client was configured for this vault." | **PORT AS-IS.** The socket-only core has **no** token: `router` is served with "no middleware" on the socket (`shards-host.rs:516-517`) and `core.http-token` exists only while a TCP listener also runs (`core_service.rs:27-29`). Main's requirement would make every socket call fail 401. |
| **T3** | `A/transport:19` — "**UDS path:** `<state-dir>/core.sock`, mode 0600, in a 0700 directory." | `M/transport:11` — "`~/.shards/run/shards-<hash12>.core.sock`" | **PORT AS-IS.** Same decision as L1; main here also contradicts its own lifecycle (XDG dir there, `~/.shards/run` here). |
| **T4** | `A/transport:19` — "reads `SO_PEERCRED` (Linux) / `getpeereid` (macOS)" | `M/transport:12` — "`SO_PEERCRED` (Linux) or `LOCAL_PEERCRED` (macOS)" | **DROP (main wins).** `LOCAL_PEERCRED` is the correct macOS socket option and what `std::os::unix::net::UnixStream::peer_cred()` uses (`crates/shards-host/src/uds.rs:155`). `getpeereid` is a different API. |
| **T5** | `A/transport:20` — "`sun_path` is 108 bytes on Linux and 104 on macOS. When `$XDG_RUNTIME_DIR/shards/<key>/core.sock` would overflow it, the core publishes a loopback TCP listener on an ephemeral port in `core.json` and the token file stays the authenticator. `shards-host --print-endpoint` shows which listener won." | absent | **PORT AS-IS.** Implemented (`shards-host.rs:20-31`, manifest `socket`/`listener`), and it is the only clause that explains why a TCP listener can exist at all without `--port`. |
| **T6** | `A/transport:24-25` — "Peer credentials are kernel-checked per connection, so the token file stops being a secret any local process could read if permissions drift; there is no port to collide with, no DNS-rebinding surface and no plaintext secret in a header." / "The loopback `Host`/`Origin`/client-header guard is **meaningless** over a socket and is therefore not applied" | absent | **PORT AS-IS.** This is the justification that resolves T2; without it, "token still required" reads as a reasonable choice. |
| **T7** | `A/transport:29-33` — client resolution order: `SHARDS_CORE=off` → linked in-process; `SHARDS_HOST_URL` + `SHARDS_CORE_TOKEN`/`_FILE`; else `<state-dir>/core.sock`, spawning if needed. "`--core <url>` is the per-invocation spelling of (2)… `SHARDS_CORE=off` wins over both; `SHARDS_CORE_SOCKET` and `SHARDS_CORE_TIMEOUT_MS` only adjust the socket path and the call deadline." | main has `SHARDS_CORE=off` and `SHARDS_HOST_URL` (`M/consumers:23-25`) but no order, no `--core`, no `SHARDS_CORE_SOCKET`/`_TIMEOUT_MS`. | **PORT + ADAPT NAME.** Port the ladder; keep main's explicit "`SHARDS_HOST_URL` … for one release … then retires" because that retirement is a product decision A does not record. |
| **T8** | `A/transport:37` — "Reads: **5 s**. Mutating verbs: **30 s**, because a write may legitimately wait out the 15 s entity-lock budget… Both sit below the core's watchdog (10 s / 60 s), so the client reports the first timeout." | absent | **PORT AS-IS.** Binds three documents together (entity lock, client deadline, watchdog); the shipped client's single `DEFAULT_DEADLINE = 5 s` (`src/core_client.rs:28`) is already the read half. |
| **T9** | `A/transport:38` — "A timed-out **read** is `core_timeout`… A timed-out **mutation** is `outcome_unknown` (exit 1): the write may have landed, so the client re-reads to reconcile and never prints \"not written\"; it never retries a write it has already sent". | `M/lifecycle:55-56` — one "5 s client wall clock … exit 1"; no read/write asymmetry. | **PORT AS-IS.** The asymmetry is the whole point of the deadline split; main has no mutation case at all. |
| **T10** | `A/transport:39` — "Connection-establishment failures (refused, reset before send) are safe to retry once; that is the only automatic retry in the protocol." | absent as a transport rule (`M/network-threat-model:37-38` says only that the API never replays) | **PORT AS-IS.** Pairs with T9 and `M/consumers`' "no second writer". |
| **T11** | `A/transport:17` — tailnet authenticator "`Authorization: Bearer` / `x-shards-token`, long-lived, 0600 file"; guard "`Host` allowlist, **any** `Origin` refused, no browser path" | `M/transport:24-58` config block, bind resolution, token/scopes/actor | **MERGE: keep main.** Main is more precise about the config surface (`[core.network] expose/bind/token_file/scopes/actor`), tailscale IP resolution and the token format. Adapt A's `[core].bind` (`A/transport:17`) to `[core.network].bind`. |

### Main-only transport material to keep

| # | M clause | Verdict |
|---|---|---|
| MT1 | `M/transport:24-31` — the `[core.network]` TOML block | **KEEP.** The only place the config keys are written down. |
| MT2 | `M/transport:33-36` — "resolves `tailscale ip -4` (or uses `bind`) and binds only that address. It accepts only `100.64.0.0/10` and `fd7a:115c:a1e0::/48`… never widens the bind as a fallback." | **KEEP.** A has the ranges (`A/network-threat:24`) but not the resolution mechanism. |
| MT3 | `M/transport:38-41` — WireGuard, no TLS in-process, `tailscale serve`/Funnel out of scope, later serve mode "must present the same stable token from a loopback port, because `tailscaled` cannot vouch for the caller's identity to the core." | **KEEP.** Real architectural commitment; A only gestures at it (`A/network-threat:34`). |
| MT4 | `M/transport:43-47` — token format `v1.<hash12>.<32-byte-hex>`, constant-time compare, `shards core token rotate --network`, "checks the vault segment", 401/403 `scope_denied` | **KEEP** with A's rotation caveat (L12): one rotating command, named `shards core token rotate --network`; `--rotate-token` in A is the low-level flag. |
| MT5 | `M/transport:48-50` — scopes: read = list/get/search/health, write = mutating agent verbs, `host_*` never reachable | **KEEP.** A never maps verbs to scopes. |
| MT6 | `M/transport:51-54` — actor from `[core.network].actor`, never arguments; identity args "must be absent or equal it, else the call fails `identity_mismatch`"; no actor ⇒ listener does not start | **KEEP.** This is the precise version; A's threat-model table row contradicts it (see S3). |
| MT7 | `M/transport:55-58` — Tailscale identity not trusted | **KEEP**, but see S13 for the "recorded as an audit hint" wording, which A forbids. |
| MT8 | `M/transport:20` — "One error mapping and one serializer serve every transport." | **KEEP.** Pairs with A's one-renderer rule (P3); it is the invariant behind `shape=cli`. |

---

## 3. `tech-resident-core-api.md`

| # | A | M | Verdict |
|---|---|---|---|
| **P1** | `A/api:16` — "`{ok, version, protocol, pid, vault, started_at, uptime_ms, in_flight, idle_ms}` — the text `ok` it answers today becomes this JSON" | `M/api:14` — "version, protocol, vault, pid, idle countdown"; `M/lifecycle:31-33` — "`{status, version, protocol, vault, pid, idle_exit_in}`" | **PORT AS-IS.** Matches the shipped server exactly (`shards-host.rs:188-199`); both main lines are stale. The shipped client disagrees (§10 CF2). |
| **P2** | `A/api:17` — "`POST /api/shutdown` \| **local only** \| `{mode:\"idle\"}`; refuses while `in_flight > 0`" | `M/api:15` — "token + loopback/UDS only \| graceful stop" | **PORT AS-IS.** Code refuses with `core_busy` (`shards-host.rs:491-500`). |
| **P3** | `A/api:15` + `A/api:30-31` — `POST /api/call/{tool}?shape=mcp\|cli`; "Default `shape=mcp` returns `{"value": …}`… `shape=cli` applies the same serialisation the linked CLI uses for `--json`. This closes the spike's … gap with one shared serializer"; "Human output, colours and tables are never sent." | `M/api:13` — `POST /api/call/{tool}`, no `shape`; `M/api:29-31` — returns `{"value": …}`, preserves `list`/`next_cursor` | **PORT AS-IS** (keep main's `list`/`next_cursor` sentence). The `shape` parameter is the closure of a known spike gap; dropping it silently re-opens it. |
| **P4** | `A/api:37` — "Error envelope: `{kind, code, message, next_action?}` where **`code` is the CLI exit status**… the client reproduces the core's code instead of inventing one." | `M/api:29-31` — "returns HTTP 200 with `{\"value\": <tool result>}`… Machines key on `kind`, never on a message." No `code`. | **PORT AS-IS.** The shipped envelope is `{kind, code, message}` (`shards-host.rs:405-409`) and `ShardsError` owns the code→exit map (`src/error.rs:233-237`). Main's table cannot express "not_found exits 3". |
| **P5** | `A/api:38` — per-kind status rows: "`validation`/`ambiguous_slug` 422 · `not_found` 404 · `claim_conflict`/`lock_conflict`/`blocked` 409 · `core_version_mismatch`/`protocol_mismatch` 409 · `core_busy` 503 · `payload_too_large` 413 · `outcome_unknown` 504 · credential 401 · guard or peer credentials 403 · unknown route or `host_*` on the network 404." | `M/api:33-42` — 400 `bad_request`, 401 `unauthorized`, 403 `forbidden`, 409 `version_mismatch`, 413 `body_too_large`, 422 `unknown_tool`/domain, 429 `rate_limited`, 500 `internal` | **PORT + ADAPT NAME (union).** Keep main's 400/403/429/500/`unknown_tool` rows; add A's per-kind rows; pick one name for the size refusal (`payload_too_large` is the registry name, `body_too_large` is what the client whitelists — §10 CF4). |
| **P6** | `A/api:43` — "Request body ≤ **16 MiB**… The cap sits **above** the vault's 4 MiB … limit… the gateway's delivered 16 MiB `MAX_BYTES` matches this bound." | `M/api:39` — "body over 1 MiB" → 413 `body_too_large`; `M/network-threat-model:33,47` — 1 MiB | **PORT AS-IS.** 16 MiB is what shipped: `src/core_client.rs:32-34` ("A 1 MiB cap here would refuse the `/api/call` results this client carries") and the gateway's 16 MiB. Main's 1 MiB is the single most dangerous number in the merged set. |
| **P7** | `A/api:44` — "8 concurrent calls; beyond that a 1 s queue deadline, then 503 `core_busy` (exit 1). Concurrency is bounded before any blocking vault work starts." | absent | **PORT AS-IS.** Also the only place `core_busy` is defined as a queue outcome rather than a shutdown refusal. |
| **P8** | `A/api:45` — "A per-call watchdog bounds the core: **10 s** reads → 503 `core_timeout`; **60 s** mutating → 504 `outcome_unknown`… Both watchdogs sit above the client deadlines (5 s / 30 s)". | absent | **PORT AS-IS.** Without it, "client deadline 30 s" has no counterpart and a hung write is indistinguishable from a lost one. |
| **P9** | `A/api:36` — "`{kind:\"protocol_mismatch\", code:1, message:\"core speaks protocol 2, client 1\"}` and is not dispatched." | `M/api:38,44-47` — 409 `version_mismatch`; body carries `core_version`/`core_protocol`/`client_version`/`client_protocol` + `next_action` | **PORT + ADAPT NAME.** Keep main's richer body fields, adopt both kind names (protocol vs semver — see L8). Server already answers `protocol_mismatch` (`shards-host.rs:412-431`). |
| **P10** | `A/api:25` — "`host_*` tools are served on the **local listener only** and answer 404 on the network one. They stay UI-only in every direction." | `M/api:21-22` — "`host_*` stays UI-only and is refused before dispatch on every transport." | **PORT AS-IS.** Main's rule is observably false: `Host::call` dispatches `host_*` tools for the desktop (`crates/shards-host/src/lib.rs:88-93`). Refusing them on every transport would break the app. |
| **P11** | `A/api:24` — "This endpoint adds no verb, and the surface-honesty rule still holds: a new verb needs a spec change and explicit sign-off." | absent | **PORT AS-IS.** Repo-level rule (AGENTS.md §0.4); worth one line in the contract that ships it. |
| **P12** | `A/api:39` — "new optional fields may appear in any envelope; existing field names, types and meanings never change inside a protocol version" | `M/api:49-52` — "Additive response fields and new tools do not bump it. A renamed tool, a new required argument, a changed error `kind` or a changed success envelope does. Semver major changes are refused…" | **PORT + ADAPT NAME (keep main).** Main is the superset; add A's freeze clause for existing field names/types/meanings. |
| **P13** | `A/api:49` — "a network client polls `shards_recent_activity` or `shards_task_list` instead" | `M/api:53-57` — deferred section, richer (backpressure, reconnect, cursor, replay) | **MERGE: keep main**, add the one workaround sentence from A. |
| **P14** | `A/api:15` — route table has no per-listener auth column; each listener's authenticator is in `transport` | `M/api:11-16` — Auth column: "token (+ peer uid on UDS)", "token + loopback/UDS only" | **FIX TO MATCH T2.** The UDS row must read *peer uid (socket owner gate); no token* — otherwise the API doc re-asserts the token requirement T2 removes. |
| **P15** | `A/api:20` — "There are ~40 tools behind one dispatcher and one tool table; per-domain routes would duplicate that table and version it twice… unchanged from the spike, so `forward.rs` and existing tests keep their contract." | `M/api:18-19` — "Per-domain routes (`/api/tasks`, `/api/notes`) are rejected. One route means one authorization point, one body limit, one error mapping, and the same `Host::call` dispatch the MCP server uses." | **MERGE (keep both).** A adds the tool-count/`forward.rs` continuity argument; main adds the security/limits argument. |
| **P16** | `A/api:25` — "`host_*` tools are served on the **local listener only**" (scope rule) | `M/api:25-27` — "Network scopes classify verbs, not routes: read verbs need `read`, mutating verbs need `write`. Unknown tool names are 422 `unknown_tool`; a known write verb without `write` is 403 `scope_denied`." | **KEEP MAIN.** A never maps scopes to verbs or names `unknown_tool`/`scope_denied`; this is the precise version (and matches `src/core_client.rs:403-421`'s kind list). |

---

## 4. `tech-resident-core-consumers.md`

| # | A | M | Verdict |
|---|---|---|---|
| **C1** | `A/consumers:20` — "`shards-gateway` (tailnet MCP) \| links the core \| calls the network listener with the bearer token \| per-actor authorization stays the gateway's job" | absent from the matrix | **PORT AS-IS.** The gateway is a shipped consumer (`crates/shards-gateway`); leaving it out of the matrix is how it drifts. |
| **C2** | `A/consumers:21` — "`shards-server` \| reserved \| not a consumer \| unchanged" | absent | **PORT AS-IS.** One row; prevents the recurring "is the core the server?" confusion the threat model warns about. |
| **C3** | `A/consumers:19` — "`shards watch` \| … \| the core with idle exit disabled (`--service --no-idle`) \| `shards watch` becomes an alias that keeps serving after the last call" | `M/consumers:19` — "standalone, never spawns"; `M/consumers:36-38` — "**`shards watch` and a core cannot coexist.** Both take the same lock… exits 4 with the core's pid." | **PORT + ADAPT NAME (two phases).** Approved is the decided end-state; main describes today's CLI. Write both explicitly ("today: standalone…; target: alias over `--service --no-idle`"), because a spec that promises an alias the binary does not have is the same defect as L1. Main's "both take the same lock" is already false after L1 — `shards watch` takes the watch lock, the core takes `core.lock`. |
| **C4** | `A/consumers:18` + `A/consumers:35` — "one writer per receipt: a harness that cannot reach the core fails the hook, it does not link"; "The harness is the strict case. A hook has no interactive user… it never silently links, because a second writer under a receipt is a correctness bug, not a fallback." | `M/consumers:18` — "`shards-harness` … spawn; else linked once"; `M/consumers:35` — "a sandbox that cannot spawn sets `SHARDS_CORE=off`." | **PORT AS-IS.** Main licenses exactly the second-writer bug the same file's opening forbids (`M/consumers:8-10`). Keep main's 5 s hook deadline; drop the `SHARDS_CORE=off` escape for hooks. |
| **C5** | `A/consumers:33` — "**The app may spawn, never kill.** If the app exits while the core is serving another consumer, the core keeps serving until idle. If the core exits, the app respawns on its next call like anyone else." | `M/consumers:46-48` — "It keeps supervision but passes `--pin`, uses the shared client, and stops the core on quit." (also `plan-resident-core-rollout.md:19` "stop on quit") | **PORT AS-IS.** A pinned core is shared: killing it on app quit cuts a CLI/MCP call in flight. `--pin` should mean "no idle exit", not "killed with the app". This also removes a contradiction inside main (`M/consumers:17` "connect; app pins core" vs "stops the core on quit"). |
| **C6** | `A/consumers:25` — "A verb has one implementation in `src/domain`… What moves to the core is **dispatch plus data**; what stays … is argv parsing, human rendering, prompts and anything that needs a terminal. Concretely … `--help`/completion, `--version`, `init` …, the dashboard, and every non-`--json` output." | absent as a rule (only "CLI-only concerns never travel" in `M/api`) | **PORT AS-IS.** The test for every future consumer question. |
| **C7** | `A/consumers:29` — "**No per-call fallback, for reads and writes.**… A read that fell back would hide a broken core; a write that fell back is the split brain a resident core exists to prevent." | `M/consumers:26-28` — "**Absent means no core can exist.** The spawn failed, `shards-host` is not installed, or `shards watch` holds the lock. One stderr notice, then the linked core runs normally. This is the only fallback". | **DROP (main wins) for the absolute; KEEP the rest.** Main already forbids falling back from a *present* core ("Present but broken fails closed", `M/consumers:29-30`), which is the safety property A is reaching for. A's absolute phrasing cannot be honoured when the binary is missing. |
| **C8** | `A/consumers:30` — "For every request the vault accepts, `auto` and `off` return byte-identical output. Only transport refusals have no linked analogue — the 16 MiB wire cap (`payload_too_large`), the queue deadline (`core_busy`) and a protocol/version mismatch — and they keep the linked code's exit (2 for too-large, 1 for capacity and version)." | absent | **PORT AS-IS.** This is the parity guarantee that makes a switch to `auto` safe; it also fixes the exit code for an oversized body (2), which main leaves open. |
| **C9** | `A/consumers:31` — "**A failed write is reported, never retried.** Only a connection that failed before the body was sent may be retried, once, by any consumer." | absent (`M/network-threat-model:37-38` covers only the API side) | **PORT AS-IS.** Consumer-side half of T9/T10. |
| **C10** | `A/consumers:32` — "**MCP session loss is one reconnect per call.** … the failed call itself returns its error envelope to the agent. No buffering, no queue across a core restart." | `M/consumers:31-32` — "**No mid-session switch.** A stdio MCP that started linked stays linked until the session ends" | **PORT AS-IS (add).** Different events: main governs the start state, A governs losing a connected core. Both belong. |
| **C11** | `A/consumers:34` — "**One version per process group.**… after an upgrade the old core retires on idle, so the window is bounded by the idle timeout, not by a manual restart." | matrix has per-consumer mismatch behaviour; no window argument | **PORT AS-IS.** Ties the upgrade story to L11's number. |
| **C12** | `A/consumers:13-21` matrix columns: Today / Target / Notes per consumer | `M/consumers:13-20` matrix columns: Default / Core absent / Core wedged (>5 s) / Version mismatch | **MERGE: keep main's columns** (they answer the operational questions), **add A's gateway/server rows and its "Notes" facts** (desktop `/api/events` over the socket + `vault://changed` relay; `--help`/`init` stay in-process). |

### Main-only consumers material to keep

| # | M clause | Verdict |
|---|---|---|
| MC1 | `M/consumers:26-28` absent-means-no-core-can-exist + one stderr notice | **KEEP** (see C7). |
| MC2 | `M/consumers:29-30` present-but-broken fails closed; never read the vault locally in that state | **KEEP.** The safety core of the whole consumer story. |
| MC3 | `M/consumers:39-41` exit codes: unreachable/wedged/mismatch 1; domain unchanged; scope refusal 2; version mismatch never a domain error | **KEEP.** A has no exit-code table. |
| MC4 | `M/consumers:42-43` desktop transport: production UDS, browser dev TCP through the Vite proxy | **KEEP.** Pairs with T1/T5. |
| MC5 | `M/consumers:50-53` rollout order + link to `plan-resident-core-rollout.md` | **KEEP.** A has no sequencing; the plan is already the queue. |

---

## 5. `tech-resident-core-network-threat-model.md`

| # | A | M | Verdict |
|---|---|---|---|
| **S1** | `A/network-threat:17` — "`private` memories \| Courtesy filter, same user can read them \| **Not protected.** The filter is not an authorization boundary, and a token holder reads them" | absent | **PORT AS-IS.** The single most important sentence for a user deciding whether to expose a vault. |
| **S2** | `A/network-threat:18` — "Blast radius of a stolen credential \| One local process \| The vault: every agent tool, every space, including delete" | `M/network-threat-model:21` — "WireGuard hides the wire, not a stolen token" (spirit only) | **PORT AS-IS.** A table row is harder to skip than a clause. |
| **S3** | `A/network-threat:20` — "**Stated plainly:** exposing the core on the tailnet grants the full agent tool surface over that vault to every holder of one token, minus the refusals below. Do not expose a vault whose contents you would not hand to the peer machines." | absent | **PORT AS-IS.** This is the operator's decision rule; main's "different threat model" opening does not state it. |
| **S4** | `A/network-threat:9` — "This is the tailnet listener, not `shards-server`: it has one bearer credential and no per-actor isolation, and it must never be mistaken for the multi-tenant surface." | `M/network-threat-model:8-10` — boundary is "a bearer token plus whatever Tailscale ACLs the operator configured" | **PORT AS-IS** (one sentence). Main's residual-risk § says the same thing later; the opening is where a reader decides whether to keep reading. |
| **S5** | `A/network-threat:24` — "A non-loopback bind is allowed only on the tailnet ranges … and only when a token file exists with mode 0600 — authentication is a precondition of binding, not a follow-up." | `M/network-threat-model:25` — "any network listener when Tailscale or `actor` is missing" | **PORT AS-IS** (add). Main covers actor/Tailscale presence, not the token file as a bind precondition. |
| **S6** | `A/network-threat:25` — "There is no flag that overrides this in this slice; adding one is a new decision." | `M/transport:36` — "It never widens the bind as a fallback." | **PORT AS-IS.** Main closes the fallback; A closes the *override flag*, which is the likelier future mistake. |
| **S7** | `A/network-threat:31` — token "**surviving idle exit and `--shutdown`** … never logged" | `M/transport:43` — "stable across restarts"; no idle-exit clause | **PORT AS-IS.** Resolves L12 in the place where the risk is argued. |
| **S8** | `A/network-threat:32` — "process-local failure counter with 1 s → 30 s exponential backoff, refused attempts logged without the value" | `M/network-threat-model:47` — "Rate limit per token (60 requests/s, burst 120)" | **PORT AS-IS (add).** Different controls: a per-token rate limit does not slow a single guessing client. Keep main's rate limit as the second row. |
| **S9** | `A/network-threat:37` — "`host_*` tools answer **404** on the network listener" | `M/network-threat-model:28` — "Any `host_*` tool name on **any transport**" | **PORT AS-IS.** Same defect as P10, stated as a threat control. |
| **S10** | `A/network-threat:40` — "No verb is added or elevated. Deletes still move to the Trash and still refuse when it is unreachable; nothing gains a network-only path" | absent | **PORT AS-IS.** The Trash-refusal clause is exactly the kind of thing a network endpoint could quietly bypass. |
| **S11** | `A/network-threat:44` — "`host_*` tools · `/api/events` (SSE stays local-only in this slice) · `/api/shutdown` (local-only; a remote peer must not stop the core) · any `Origin` · a non-allowlisted `Host` · bodies over 16 MiB · non-JSON · an unknown tool name · a `protocol` it does not implement. A refusal is always an error envelope with a `kind` and `code`, never a bare status." | scattered across `M/network-threat-model:23-38` and `M/api:33-42` | **PORT AS-IS** (16 MiB). One checklist a reviewer can tick against the phase-6 tests. |
| **S12** | `A/network-threat:39` — "Body ≤ 16 MiB, 8 concurrent calls with a 1 s queue deadline then 503 `core_busy`, 10 s read / 60 s mutation watchdog" | `M/network-threat-model:33,47` — 1 MiB | **PORT AS-IS.** Same conflict as P6; this row is where an implementer would read it. |
| **S13** | `A/network-threat:34` — "**Never trusted** on a directly bound listener… Not read at all in this slice" | `M/transport:55-58` — "`Tailscale-User-Login` is recorded as an audit hint and is never used to authenticate or authorize"; `M/network-threat-model:22` — "identity headers are not credentials" | **PORT AS-IS (stricter).** Main records a value any peer can forge. "not read at all" is the defensible position for this slice; the audit label belongs to the deferred `tailscale serve` mode. |
| **S14** | `A/network-threat:35` — "`Host` must be in the allowlist (bind IP, tailnet DNS name, `localhost:port`)" | `M/transport:17` names a "Host allowlist" without contents | **PORT AS-IS.** The contents are the test cases. |
| **S15** | `A/network-threat:48` — "the core documents it rather than pretending to enforce it" | `M/network-threat-model:48-56` — four residual-risk bullets | **MERGE: keep main**, add A's sentence. |
| **S16** | `A/network-threat:52` — "Per-actor tokens and scopes (that is `shards-server`), idempotency keys for writes, SSE tailing over the network, and Tailscale identity headers as audit labels behind `tailscale serve`." | absent (main's file ends at the residual-risk bullets; `M/api:53-57` defers only streaming) | **PORT AS-IS.** Keeps the boundary of the slice visible in the document that argues exposure. |

### Main-only threat material to keep

| # | M clause | Verdict |
|---|---|---|
| MS1 | `M/network-threat-model:12-15` assets + five attacker classes | **KEEP.** A has no attacker model; the "compromised agent that can already run commands as the user" line bounds the whole exercise. |
| MS2 | `M/network-threat-model:19-22` trust-boundary table incl. `tailscale serve` (later) | **KEEP** except the socket row, which must drop "+ token" (T2). |
| MS3 | `M/network-threat-model:26-27` — "Every unauthenticated off-loopback request, including `/api/health`, `/api/events` and `/api/shutdown`; only the loopback health probe is public." | **KEEP.** A says "local; network requires the token" (`A/api:16`) but not that an unauthenticated health call is refused. |
| MS4 | `M/network-threat-model:40-43` no CORS/cookie; `x-shards-client` preflight; per-vault token with `x-shards-vault` | **KEEP.** The header is the wire-level vault binding; adapt `hash12` → 16-hex key. |
| MS5 | `M/network-threat-model:44-46` append-only audit log, source/actor/tool/status, no bodies | **KEEP**, adapt path to `<state-dir>/core-audit.log` (L1). |
| MS6 | `M/network-threat-model:47` rate limit 60/s burst 120 | **KEEP** (with S8). |

---

## 6. `tech-resident-core-design.md` (no A counterpart)

Main-only file. It is largely a condensed restatement of the other five, and three statements are
now wrong. The design child (`t_99c2ac39`) owns the fix; this is the list it needs.

| # | M clause | Problem | Verdict |
|---|---|---|---|
| **D1** | `M/design:27` — "one per vault, 300 s idle exit" | Contradicts L11's recommended 120 s and will contradict `M/lifecycle:41` after the port | **FIX WITH L11.** One number, referenced not restated. |
| **D2** | `M/design:33` — "designed 2026-12-05, not built." | False: phases 0 and 1 merged (#176, #177, #178, #180) | **FIX** to *phases 0–1 merged; lifecycle, consumers and network not built.* |
| **D3** | `M/design:40-41` — "`src/cli/forward.rs` becomes the shared sync client for CLI, stdio MCP and harness" | Stale: `src/core_client.rs` is the shared client (`src/lib.rs:17`); `forward.rs` stays the `SHARDS_HOST_URL` TCP client (`src/core_client.rs:9-10`) | **FIX.** Name `src/core_client.rs`; keep `forward.rs` as the transitional TCP path. |
| **D4** | `M/design:34-41` "Why the shape holds" | Real architectural commitments, but duplicates numbers that drift (D1) | **KEEP PROSE, POINT AT CONTRACTS.** No numbers in the design except the cost table. |
| **D5** | `M/design:47-56` success criteria | Duplicates `tech-performance-budgets.md:14` and restates L6's readiness | **KEEP, LINK.** The criteria are the acceptance tests for the rollout plan; the numbers live in one place. |

---

## 7. Collateral spec the approved set carries (outside the five files)

The A branch also edited `docs/spec/tech/core/tech-core-contracts-1.md`, and **main does not have
those rows** — while the shipped code already emits the kinds:

> A `tech-core-contracts-1.md`, registry additions: `core_unavailable`, `core_spawn`, `core_timeout`
> (exit 1, 503) · `outcome_unknown` (exit 1, 504) · `core_version_mismatch`, `protocol_mismatch`
> (exit 1, 409) · `core_busy` (exit 1, 503) · `payload_too_large` ("body over 16 MiB", exit 2, 413).

- Code evidence: `src/error.rs:288-292` (`core_spawn`, `core_timeout`, `core_version_mismatch`,
  `protocol_mismatch`), `shards-host.rs` (`core_busy`, `protocol_mismatch`).
- Main's registry currently has no `core_*` or `protocol_mismatch` row, so `tech-resident-core-api.md`
  and `…lifecycle.md` cite kinds that the registry does not define.
- **Verdict: PORT AS-IS** in the same PR series (it is the vocabulary the port depends on), and add
  `body_too_large` only if the port keeps that spelling.

`tech-performance-budgets.md` and `tech-invariants.md` already match between the sets (no diff) —
no action.

---

## 8. Summary of decisions the canonical set must make once

| Decision | Recommendation | Items |
|---|---|---|
| State dir + key | `$XDG_RUNTIME_DIR/shards/<key>/` else `~/.shards/run/<key>/`, `key` = 16 hex of sha256(canonical path), 0700/0600, `core.{sock,lock,json,token,log}` | L1, L2, T3, ML3, ML6 |
| Socket auth | Peer credentials only on the socket; token only on loopback TCP and tailnet | T2, T6, MS2 |
| Lock loser | `--service` loser prints owner pid, exits 0; consumer loser becomes a client; inode CAS only | L3, L4, L7 |
| Readiness | 2 s budget, 5 ms poll, ~100× 17.9 ms; timeout kills only our child, names the log | L6, L7 |
| Idle exit | 120 s (A) — **owner may override to 300 s**, but one number for lifecycle + design + code | L11, D1 |
| Token lifetime | Network token persistent across idle exit/`--shutdown`; only loopback dev token per launch | L12, L16, S7 |
| Body cap | 16 MiB (A), above the 4 MiB document limit; exit 2 for domain over-limit | P6, S12, C8 |
| Version refusal | protocol integer + semver major (M/L8); kinds `protocol_mismatch` vs `core_version_mismatch` | L8, P9 |
| `host_*` scope | Served locally, 404 on the network (A) | P10, S9 |
| Harness | Strict: never links under a receipt (A); 5 s bound (M) | C4 |
| App lifecycle | May spawn, never kill; `--pin` = no idle exit, not stop-on-quit | C5, C3 |
| Fallback | Only when no core can exist (M) | C7, ML1 |

---

## 9. Port order (for the child cards)

1. `tech-resident-core-lifecycle.md` — L1–L17 + ML1–ML8. Owns the state-dir/lock/readiness
   contract everything else cites.
2. `tech-resident-core-transport.md` — T1–T11 + MT1–MT8. Owns the socket/token listener table and
   the client resolution ladder.
3. `tech-resident-core-api.md` — P1–P16. Owns the wire shapes and the status table.
4. `tech-resident-core-consumers.md` — C1–C12 + MC1–MC5. Owns the per-consumer behaviour.
5. `tech-resident-core-network-threat-model.md` — S1–S16 + MS1–MS6. Written last among these so it
   can cite the final numbers rather than restate them.
6. `tech-resident-core-design.md` — D1–D5 (separate child, `t_99c2ac39`).
7. `tech-core-contracts-1.md` registry rows — §7.

Do **not** port: A's exact-version rule (L8), `getpeereid` (T4), `--rotate-token` as the user-facing
command (L12/MT4), `[core].bind` as the config key (T11), the absolute no-fallback rule (C7), the
one-file `shards-<hash12>.core.*` naming (L1), and A's `core.token` filename if the network token
ends up named differently in code (`core.http-token` is the loopback one only).

---

## 10. Code follow-ups this audit surfaces (not part of the spec port)

These are defects on `origin/main` today, caused by the same split. They need their own card; the
spec port must not be used to "fix" code.

| # | Defect | Evidence |
|---|---|---|
| **CF1** | Client and server do not meet at the same socket. Client: `~/.shards/run/shards-<hash12>.core.sock`; server: `<state-dir>/core.sock`. | `src/core_client.rs:132-133,454-471` vs `crates/shards-host/src/core_service.rs:40-66`, `shards-host.rs:87-98` |
| **CF2** | Health schema mismatch: client requires `{status, …, idle_exit_in}`; server sends `{ok, …, idle_ms}` → deserialisation failure even if paths matched. | `src/core_client.rs:102-110` vs `shards-host.rs:188-199` |
| **CF3** | Client requires a token file for the socket; socket-only core writes none → `TokenMissing`. | `src/core_client.rs:165-176` (`check_socket_owner` then `read_token`) vs `shards-host.rs:516-517` / `core_service.rs:27-29` |
| **CF4** | Client's transport-kind whitelist lacks `protocol_mismatch`, `core_spawn`, `core_timeout`, `payload_too_large`; server emits `protocol_mismatch`. | `src/core_client.rs:403-421` vs `shards-host.rs:412-431`, `src/error.rs:288-292` |
| **CF5** | Client's single 5 s deadline has no mutating 30 s variant. | `src/core_client.rs:28` vs T8 |
| **CF6** | No server-side body cap yet (phase 1); when added it must be 16 MiB, not 1 MiB. | `shards-host.rs` (no cap) vs P6 |

Severity: **CF1–CF3 are P0 for phase 3** — the first consumer wired to `CoreClient` fails
immediately. CF4 silently downgrades every transport refusal to a generic error. They are cheap
fixes (path derivation from `state_dir_for`, health struct fields, drop the token read for UDS)
but they are code, not spec.

---

## Provenance

- `origin/wt/t_f6a157fd` is retained deliberately and must not be deleted: it is the record of the
  reviewer-approved wording behind the `--service` trigger, lock-loser semantics, state-dir layout
  and readiness budget. PR #172 (closed) → PR #173 (`44eed50`) is how two workers ended up writing
  the same contract twice from one card (`t_f6a157fd`) with no shared intermediate contract.
- This note changes no `tech-*` file. The port is `t_5a14bc59`, the design rewrite `t_99c2ac39`,
  the provenance section `t_76bbbbcf`.
