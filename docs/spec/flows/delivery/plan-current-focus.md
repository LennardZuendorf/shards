---
type: flow
updated: 2027-01-01
---

# plan: Current Focus

## Current Focus

Order set with the owner on 2026-12-25. The [hosted hub](../../decisions/hosted-hub.md) stays first.

1. **Complete Hub acceptance** on the owner's Fly.io deployment. Initial restart, task and Todoist
   sync, and fresh-session Codex MCP checks passed. Continue the [Hub operator checks](../../../hub-deployment.md#link-and-verify).
2. **Release 0.8.0** from `main`.
3. **Retire the private gateway** (`services/shards-remote`, `crates/shards-gateway`) after hub
   acceptance.
4. **Use it daily.** The hub's seven-day check is the start of the 30 dogfood days.
5. **Polish** (17): friction, onboarding and updater; Mac builds stay unsigned.
6. **Memory** (16c): evals, instructions, separation, hub sync.
7. **[Workspace and identities](../../decisions/agent-workspaces.md)** (16d). Keep shared
   work and scratchpads in the vault and configure the agents directory independently.
8. **[Native ACP agents](../../decisions/agent-execution.md)** (16a), after 16d and daily
   hub use. Include the CLI and desktop guides and README with the delivered behavior.

Running alongside: plugin MCP registration and `shards setup`, then the wakeup steps
(16e); security alerts, flaky tests ([#251](https://github.com/LennardZuendorf/shards/issues/251),
[#263](https://github.com/LennardZuendorf/shards/issues/263),
[#265](https://github.com/LennardZuendorf/shards/issues/265)), the id allocation defect
([#258](https://github.com/LennardZuendorf/shards/issues/258)).

### Dogfood gate

K1 needs 30 consecutive owner days: **0 of 30**. The window dated 2026-12-13 to 2027-01-11 in the
[horizons](../../concepts/roadmap/product-roadmap-roadmap-horizons-1.md#dated-milestones) did not
start. New dates are not set.

### Owner-blocked

- **DR1–DR6 and DR8.** Defaults applied on silence after 2026-10-22, and no decision-log row records
  them ([register](../now/plan-now-decision-register.md#decision-register)).
- **Local harness activation.** [#12](https://github.com/LennardZuendorf/shards/issues/12) stays
  open; every check in [sequence 2](plan-feature-sequence-2.md#local-harness-activation-follow-up)
  is open.
- **Private MCP (16p).** Its
  [deployment acceptance](plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance)
  is unrun; the [hub decision](../../decisions/hosted-hub.md) retires it after hub acceptance.

Parent: [Section index](README.md).
