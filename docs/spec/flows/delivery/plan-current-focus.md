---
type: flow
updated: 2026-12-22
---

# plan: Current Focus

## Current Focus

**First priority (owner, 2026-12-22):** the [hosted hub](../../decisions/hosted-hub.md), so cloud agents and an offline laptop share tasks. It runs before the dogfood gate below.

The [shared local daemon](plan-resident-core-rollout.md#local-delivery-gates) remains the base for local surfaces. The following delivery snapshot is dated 2026-11-30.

- **On `main` at that snapshot:** the rename to `shards` (`Cargo.toml` package `shards`, **now 0.2.0**; the
  rename itself landed at 0.1.0, #14);
  task model v2 fields, recurrence and the v2 filters in CLI, MCP and schema (`src/model/task.rs`,
  `src/domain/recur.rs`, `tests/task_v2_cli.rs`); the app, `crates/shards-host` and the Flint slice
  (`apps/desktop/src/styles/flint.css`, [verification](../../../design/flint-verification.md),
  #45/#57/#73/#80/#81/#86); the private MCP local source (`crates/shards-gateway`,
  `services/shards-remote`, #64) with one loopback run recorded (#69).

### Product horizon gates recorded in the snapshot

K1 gates the Now exit: 30 consecutive owner dogfood days, **0 of 30 elapsed** — the window opens
2026-12-13 ([horizons](../../concepts/roadmap/product-roadmap-roadmap-horizons-1.md#dated-milestones))
and runs to 2027-01-11. task-model-v2 and desktop-app stand between this tree and day 1; the private
MCP deployment gates release, not the dogfood.

1. **15 task-model-v2 to DONE** (horizon milestone 15, target 2026-11-21). The count is stale at
   `ec92858` (2026-11-26: 3 DONE, 6 PARTIAL, 1 NOT STARTED); units 4–7 have since landed
   `--final`, the `none` selectors, the rest rule and `readiness_all`, so the named gaps are the
   cross-field recur rules (/3) and `[[members]]` in the core (/8)
   ([progress](../../features/task-model-v2/plan.md#progress)).
2. **16 desktop-app to DONE** (horizon milestone 16, target 2026-12-12). 22 of the 48 units are
   not DONE at `ec92858`, counted 2026-11-26: 26 DONE, 20 PARTIAL, 1 NOT STARTED (desktop-app/22),
   1 SUPERSEDED (/17). desktop-app/31 (delete to the OS Trash) is `PARTIAL`, not
   unstarted: #118 (`ba255ad`, 2026-11-23) moves every delete — host tools, CLI and core — to the
   platform Trash with a vault fallback, and `SHARDS_TRASH=off` refuses. Open for /31: an undo then
   a restore-from-Trash leaves two files with one id and nothing reports it, and the macOS Finder
   round trip is unrun. desktop-app/22's acceptance run then needs milestone 15 DONE in the core
   ([plan](../../features/desktop-app/plan.md) § Unit IDs, § desktop-app/22).
3. **16p private MCP deployment acceptance.** Image execution, real Tailscale and Vercel ingress are
   UNPROVEN and unapproved; local source plus one loopback run is all the evidence there is
   ([acceptance](plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance)).
   [#63](https://github.com/LennardZuendorf/shards/issues/63) is its guided-setup follow-up.

### Owner-blocked

- **DR1–DR6 and DR8.** Defaults applied on silence after 2026-10-22, and no decision-log row records
  them ([register](../now/plan-now-decision-register.md#decision-register)).
- **Day 1 of the dogfood.** 0 of 30 days; the window opens 2026-12-13, after desktop-app/31.
- **Local harness activation.** Source is DONE and
  [#12](https://github.com/LennardZuendorf/shards/issues/12) stays open: install, trust and
  enrollment wait on operator approval, and every check in
  [sequence 2](plan-feature-sequence-2.md#local-harness-activation-follow-up) is still open.
- **Merge queue.** #87, #88 (v0.2.0), #89 (re-stamp) here, plus vibe#98, which unblocks
  `fetch-depth: 0` in `quality / release-tools`: that shallow checkout
  (`.github/workflows/quality.yml`) never runs SF29, the `updated:` rule.

Parent: [Section index](README.md).
