---
type: tech
applies: "**"
updated: 2026-12-05
---

# tech: Resident core spike — contract and measurements

The spike behind [the decision](tech-core-service-decision.md): one CLI verb and its MCP tool answered by `shards-host` over one IPC contract, byte-identical (release build, this box, 2026-12-02).

**Historical.** This note records what was measured; the transport it describes (loopback TCP + token, "no Unix socket", opt-in only) was **superseded on 2026-12-05** by demand-spawn plus a UDS default — see [transport](tech-core-service-transport.md) and [lifecycle](tech-core-service-lifecycle.md). The measurements below remain the cost argument: spawn is cheap enough to be invisible.

## Contract

- **Transport:** the host's existing `POST /api/call/{tool}` on `127.0.0.1:7878`; no new endpoint
  and no Unix socket. Loopback `Host`/`Origin` guard, `x-shards-client: 1`, the 0600 token at
  `~/.shards/run/host-<port>.token` (`$SHARDS_HOST_TOKEN_FILE` overrides).
- **Client:** `src/cli/forward.rs`, gated on `SHARDS_HOST_URL`, used by `recent-activity --json`
  only. `--space` stays local (the MCP tool has no such argument); unset ⇒ linked core, unchanged.
- **Failure:** no fallback. Core down ⇒ exit 1 naming the port; stale token ⇒ exit 1 refused; no
  version handshake, and `/api/health` answers plain `ok`.

## Reproduction

```bash
SHARDS_BIN=target/release/shards bash scripts/demo-vault.sh --force /tmp/shards-core-spike
target/release/shards-host --config /tmp/shards-core-spike/config.toml --port 7878 &
target/release/shards --config /tmp/shards-core-spike/config.toml --json recent-activity   # A
SHARDS_HOST_URL=http://127.0.0.1:7878 target/release/shards --json recent-activity         # B
```

C is any MCP client calling `shards_recent_activity`; compare `result.content[0].text`. A, B and C were 4,750 bytes each, `sha256 680b39fc…`, 20 rows; a copied vault with 2,000 extra notes matched too.

## Measurements (release, n=40 unless noted)

| Probe | min / median / p95 ms |
|---|---|
| `shards --version` | 2.4 / 2.8 / 5.1 |
| 31-file vault, linked CLI | 4.3 / 5.0 / 6.2 |
| 31-file vault, core CLI | 4.3 / 5.1 / 8.1 |
| 2,002-note vault, linked CLI (n=30) | 29.6 / 32.7 / 38.4 |
| 2,002-note vault, core CLI (n=30) | 28.6 / 31.1 / 45.3 |
| host start → health / first call / steady | 17.9 / 6.6 / 4.6–5.0 |
| two concurrent `shards_task_new` | both 200, `t-7J1A` + `t-RKCT`, both on disk |
| unknown argument (`space`) | 200, silently ignored, 5 rows |
| unknown tool name | 422 `unknown tool: 'shards_recent_activity_v2'` |

**Reading.** The IPC hop costs ~0.1 ms on a small vault and nothing measurable on a large one. The 10 ms budget is lost to the **vault walk** at ~2,000 files in both paths; a core cache wins it back only by storing derived state (invariant 3, unless provable).

## Known gaps

- Most verbs' CLI `--json` shape is not their MCP `structuredContent`; this verb was chosen because the two already agree, so the new API carries a `shape` parameter rather than assuming agreement.
- Exit-code fidelity: every 4xx except 422 collapses to exit 2, so not-found is not 3; the error envelope now carries `code`. No version negotiation, so a renamed tool fails at call time; `--space`, `--quiet` and human output stay local.

## Next (open issues, not the README roadmap)

1. #146 — take the `shards watch` interim Todoist loop (#114/#144) and freshness into `shards-host`; #114 parity on that loop; #112 tailnet MCP via `shards-gateway`.
2. #113/#12 the core behind each agent host once the client path covers writes; #99/#101/#102 unaffected. Transport and lifecycle work is scoped by the notes above, not by this list.
