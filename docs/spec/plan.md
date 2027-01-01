---
type: hub
updated: 2027-01-01
---

# Shards — Plan

The [daemon rollout](flows/delivery/plan-resident-core-rollout.md) leads with a local milestone across UI, CLI and MCP. It tracks implementation evidence.

**Current focus:** complete acceptance of the container [Hub](decisions/hosted-hub.md) on the owner's host. The Fly.io deployment has passed initial checks. [Order of work](flows/delivery/plan-current-focus.md).

## Agent direction

First establish [workspace and identity boundaries](decisions/agent-workspaces.md) so
changing a harness preserves the work and its owners. Then build [ACP execution](decisions/agent-execution.md)
and the [native experience](decisions/agent-experience.md) against those boundaries.
Include setup, operation, recovery and access limits in the desktop and CLI guides and README
with the second stage. The [delivery sequence](flows/delivery/plan-feature-sequence-1.md)
keeps the existing release gates.

- [delivery](flows/delivery/README.md).
- [now](flows/now/README.md).
- [release](flows/release/README.md).

- [Product](concepts/product/README.md).
- [Technical architecture](tech/architecture/README.md).
- [Design](tech/design-system/README.md).
- [Implementation plan](flows/delivery/README.md).
- [Lessons](lessons.md).

## Feature sequence

| Feature | Contract | Plan |
|---|---|---|
| Shared local daemon | [Process and surface boundaries](tech/architecture/tech-resident-core-design.md) | [Local milestone and rollout](flows/delivery/plan-resident-core-rollout.md) |
| shards-rebrand | [Product](features/shards-rebrand/product.md) | [Plan](features/shards-rebrand/plan.md) |
| task-model-v2 | [Product](features/task-model-v2/product.md) | [Plan](features/task-model-v2/plan.md) |
| desktop-app | [Product](features/desktop-app/product.md) | [Plan](features/desktop-app/plan.md) |
| task-table-views (DONE) | [Product (R43, R44)](features/desktop-app/product.md) | [Engine decision](decisions/task-views-engine.md), [view state](concepts/view-state-v2.md), [saved view](concepts/saved-view.md) |
| private-remote-mcp | [Contract](tech/surfaces/tech-surfaces-private-remote-mcp-1.md#private-remote-mcp) | [Deployment acceptance](flows/delivery/plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance) |
| brand-v3 (ACTIVE, shard icons, empty-state art and carnelian budget follow-up) | [Design system](tech/design-system/README.md) | [Row 16b](flows/delivery/plan-feature-sequence-1.md) |
| release-pipeline | [Product](features/release-pipeline/product.md) | [Plan](features/release-pipeline/plan.md) |
| shards-hub (ACTIVE, initial Fly.io checks passed) | [Decision](decisions/hosted-hub.md) | [Server guide](../../crates/shards-server/README.md) |
| sync | [Product](features/sync/product.md) | [Gates](flows/delivery/plan-feature-sequence-1.md) |
| remote-mcp | [Product](features/remote-mcp/product.md) | [Gates](flows/delivery/plan-feature-sequence-1.md) |
| todoist-sync | [Product](features/todoist-sync/product.md) | [Tech](features/todoist-sync/tech.md) |
