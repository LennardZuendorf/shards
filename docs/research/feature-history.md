# Earlier designs and implementation evidence

The [specification](../spec/README.md) governs current behavior. The originals below are
snapshots from the last main revision before the agent strategy. Use them to recover
the reasoning and test procedures. An unchecked box in an old plan can refer to shipped
work, and a merged change can still need device or deployment checks.

For offline access, list the originals with `git ls-tree -r --name-only 7134e3c docs/superpowers`
and read one with `git show 7134e3c:<path>`.

## Agents and knowledge work

| Topic | Original | Current contract and remaining checks |
|---|---|---|
| Work tracking brief | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-11-28-agent-work-tracking-brief-design.md) | The [claim contract](../spec/tech/core/tech-core-contracts-2.md) separates the accountable owner from the worker. |
| Work tracking | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-11-29-agent-work-tracking-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-11-29-agent-work-tracking.md) | Session-aware claims shipped. [Real-host activation](../spec/flows/delivery/plan-feature-sequence-2.md) still needs competing session and recovery evidence. |
| Handoff | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-11-agent-setup-and-handoff-design.md) | [Desktop handoff](../spec/features/desktop-app/product.md#requirement-truthful-contextual-handoff-r48) changes the owner. Check the queue, vault, actor and session in a fresh profile. |
| Agent installation | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-25-agent-onboarding-design.md) | [Installation](../spec/flows/cli/product-cli-install.md) shipped separately from execution. Clean macOS and Linux host checks and unprompted adoption remain to verify. |
| Agent folders | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-25-agent-workspaces-design.md) | Folder identities shipped. The [workspace decision](../spec/decisions/agent-workspaces.md) replaces the proposed layout and preserves legacy folders and Notes. |
| Memory | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-25-memory-adoption-design.md) | Keep the [evaluation proposal](proposals/memory-adoption.md) for 16c. Paid evaluations, the skill split and CLI changes remain proposals. |

## Sync and hosting

| Topic | Original | Current contract and remaining checks |
|---|---|---|
| Remote daemon | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-06-remote-mcp-daemon-design.md) | The [hosted hub](../spec/decisions/hosted-hub.md) supersedes this deployment proposal. |
| Hub | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-22-shards-hub-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-22-shards-hub.md) | The [Docker server](../spec/decisions/hosted-hub.md) replaced the Workers design. The laptop uses `shards sync setup`. The proposed `shards setup` remains unbuilt. |
| Desktop hub management | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-29-hub-desktop-management-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-29-hub-desktop-management.md) | [Connection and credentials](../sync.md) shipped. Verify token replacement and revocation, restart and vault switching on each target host. |
| Unified MCP | [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-30-unified-mcp.md) | [Hosted acceptance](../hub-deployment.md) still needs write, memory and linked-vault checks. Check recovery, downgrade and profiles before changing defaults or retiring the private gateway. |

## Desktop

| Topic | Original | Current contract and remaining checks |
|---|---|---|
| Desktop feedback | [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-08-desktop-feedback.md) | [Desktop units 49–54](../spec/features/desktop-app/plan.md) cover the changes. Verify composited title clearance and physical window dragging on Mac. |
| Refinement | [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-11-shards-refinement.md) | Section 5 remains a proposal. Review inline editing, view options, CLI editing, metadata and candidate ranking separately. |
| Layout | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-11-desktop-layout-scroll-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-11-desktop-layout-scroll.md) | Use the current [layout rules](../spec/tech/design-system/design-layout.md) for scrolling and responsive controls. |
| Colors | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-11-desktop-semantic-colors-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-11-desktop-semantic-colors.md) | The [graphite palette](../spec/tech/design-system/design-colors.md) supersedes the earlier accent choices. |
| Readiness and recurrence | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-11-desktop-task-correctness-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-11-desktop-task-correctness.md) | The [task model](../spec/features/task-model-v2/tech.md) governs full-graph readiness and recurrence. Preserve raw rules through edits. |
| Desktop audit | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-24-desktop-audit-fixes-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2026-12-24-desktop-audit-fixes.md) | [Desktop requirements](../spec/features/desktop-app/product.md) cover undo, keyboard use and errors. VoiceOver, custom Quit and fullscreen need native verification. Dock Quit and logout have separate OS limits. |
| Daily use | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2026-12-25-polish-daily-use-design.md) | Quick Add and vault setup shipped. The updater and remaining [polish work](../spec/flows/delivery/plan-feature-sequence-1.md) are separate. |
| Shared components | [Design](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/specs/2027-01-01-unified-desktop-ui-design.md) · [Plan](https://github.com/LennardZuendorf/shards/blob/7134e3cf09608b7f663b7259a9669f5674a10f90/docs/superpowers/plans/2027-01-01-unified-desktop-ui.md) | The [motion rules](../spec/tech/design-system/design-motion.md) cover the new UI. A registry handshake did not prove live component retrieval. ACP remains planned. |
