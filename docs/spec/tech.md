---
type: hub
updated: 2027-01-01
---

# Shards — Tech

The [daemon design](tech/architecture/tech-resident-core-design.md) defines the process boundary. The [consumer contract](tech/architecture/tech-resident-core-consumers.md) covers the UI, CLI, local MCP and the server connection.

- [architecture](tech/architecture/README.md).
- [Resident core spec sets](decisions/resident-core-spec-sets.md): `tech-resident-core-*` is the one canonical set; `tech-core-service-*` was the folded draft.
- [Hosted hub](decisions/hosted-hub.md): self-hosted Docker server for remote MCP and task sync.
- [Agent workspaces](decisions/agent-workspaces.md) separate shared knowledge from each agent's environment.
- [Agent execution](decisions/agent-execution.md) defines the local ACP boundary and workspace access.
- [Agent runs](decisions/agent-runs.md) cover assignment, concurrent work and recovery.
- [core](tech/core/README.md).
- [surfaces](tech/surfaces/README.md).
- [CI](tech/ci.md): checks, change rules and where tests go.

Task views (desktop app):

- [Task views engine](decisions/task-views-engine.md): TanStack Table over a pure pipeline.
- [Task views scope](decisions/task-views-scope.md): Board, Table reorder, saved views, no host change.
- [View state v2](concepts/view-state-v2.md), [Filter query](concepts/filter-query.md), [Saved view](concepts/saved-view.md).
- [Task layout](concepts/task-layout.md), [Dimension and drop plan](concepts/dimension-and-drop-plan.md).
- [Pure modules](areas/task-view-pure-modules.md), [Engine and layouts](areas/task-view-engine.md), [Saved views UI](areas/saved-views-ui.md).
- [Task view rules](tech/task-view-rules.md).

- [Product](concepts/product/README.md).
- [Technical architecture](tech/architecture/README.md).
- [Design](tech/design-system/README.md).
- [Implementation plan](flows/delivery/README.md).
- [Lessons](lessons.md).
