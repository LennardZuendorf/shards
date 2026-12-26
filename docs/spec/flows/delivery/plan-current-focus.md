---
type: flow
updated: 2026-12-25
---

# plan: Current Focus

## Current Focus

Order set with the owner on 2026-12-25. The [hosted hub](../../decisions/hosted-hub.md) stays first.

1. **Deploy the hub** with throwaway tasks
   ([hub/3](../../../superpowers/plans/2026-12-22-shards-hub.md)). It needs the owner's Cloudflare
   account. Local memory use (about 170 MB above idle) is over the 128 MB limit per isolate.
2. **Release 0.8.0** from `main`.
3. **Use it daily.** The hub's seven-day check (hub/8) is the start of the 30 dogfood days.
4. **Polish** (17): friction, onboarding and updater; Mac builds stay unsigned.
5. **Memory** (16c): evals, instructions, separation, hub sync.
6. **Workspaces** (16d): replaces flat scratchpads and adds the agent folders.
7. **Agent UI** (16a), after workspaces.

Running alongside: plugin MCP registration and `shards setup` (hub/6), then the wakeup steps
(16e); security alerts, flaky tests ([#251](https://github.com/LennardZuendorf/shards/issues/251),
[#263](https://github.com/LennardZuendorf/shards/issues/263),
[#265](https://github.com/LennardZuendorf/shards/issues/265)), the id allocation defect
([#258](https://github.com/LennardZuendorf/shards/issues/258)) and the hub's missing CI steps.

### Dogfood gate

K1 needs 30 consecutive owner days: **0 of 30**. The window dated 2026-12-13 to 2027-01-11 in the
[horizons](../../concepts/roadmap/product-roadmap-roadmap-horizons-1.md#dated-milestones) did not
start. New dates are not set.

### Owner-blocked

- **Hub deployment.** Cloudflare account access.
- **DR1–DR6 and DR8.** Defaults applied on silence after 2026-10-22, and no decision-log row records
  them ([register](../now/plan-now-decision-register.md#decision-register)).
- **Local harness activation.** [#12](https://github.com/LennardZuendorf/shards/issues/12) stays
  open; every check in [sequence 2](plan-feature-sequence-2.md#local-harness-activation-follow-up)
  is open.
- **Private MCP (16p).** Its
  [deployment acceptance](plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance)
  is unrun; the hub design retires it after hub acceptance.

Parent: [Section index](README.md).
