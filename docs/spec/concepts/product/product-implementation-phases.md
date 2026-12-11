---
type: concept
updated: 2026-12-10
---

# product: Implementation phases

## Implementation phases

| Horizon | Arcs | Exit criteria |
|---|---|---|
| **Now** (Q4 2026 – mid-Jan 2027) | shards-rebrand, task-model-v2, desktop-app | For 30 consecutive days the owner creates and completes every desktop-captured personal task and every agent task in Shards. Todoist is used only for phone capture, each use is logged, and the count stays within KPI K1. All MVP parity rows read "have". K20 is measured. |
| **Next** (mid-Jan – Jun 2027) | app-polish, sync (starts only when K20 is met), billing, remote-mcp, capture | All v1 rows read "have". Personal Sync is paid and generally available, with every hosted-service commitment met. Claude and ChatGPT connect over OAuth. |
| **Later** (H2 2027+) | multiplayer (after paying subscribers reach the KPI K9 threshold), web-mobile, integrations, e2ee | Team plan generally available; native mobile apps ship |

The first runtime milestone is the [local milestone](../../flows/delivery/plan-resident-core-rollout.md). It can be accepted on one machine with no hosted service. The other feature horizons retain their existing acceptance gates.

Target dates and the slip rule: [product-roadmap.md](../roadmap/README.md) § Dated milestones.
**Now exit review (day 30, target 2027-01-12).** If the criteria are not met, list each blocker
with the arc that owns it. Blockers of ≤ 2 weeks are fixed in a follow-up unit of feature 16.
Larger blockers re-scope app-polish before 17 starts. No Next arc starts until the review is
recorded in [product-roadmap.md](../roadmap/README.md) § Decision log.

Parent: [Section index](README.md).
