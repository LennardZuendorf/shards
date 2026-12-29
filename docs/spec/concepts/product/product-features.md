---
type: concept
updated: 2026-12-28
---

# product: Features

## Features

| Feature | Horizon | Covers |
|---|---|---|
| **[features/shards-rebrand/](../../features/shards-rebrand/product.md)** | Now | One name everywhere, plus the one-release mesh fallback (R12) |
| **[features/task-model-v2/](../../features/task-model-v2/product.md)** | Now | Todoist-parity fields, recurrence and date filters in the CLI and MCP (R1, R2, R4) |
| **[features/desktop-app/](../../features/desktop-app/product.md)** | Now | App prototype covering tasks, agents, memories, scratch, notes and live refresh (R1–R3, R9) |
| **[local milestone](../../flows/delivery/plan-resident-core-rollout.md)** | First runtime milestone, planned | One daemon serves the UI, CLI and local MCP across UI restarts (R4, R5, R9, R10) |
| **[local-agent-harness](../../tech/surfaces/tech-surfaces-local-agent-harness-1.md#local-agent-harness)** | Now, source DONE | Mandatory local lifecycle for enrolled Codex/Claude projects (R2, R4, R5, R10); installation, trust and real-host lifecycle acceptance pending |
| **[features/release-pipeline/](../../features/release-pipeline/product.md)** | Now, native builds pass; Homebrew lifecycle and first publication pending | Tested CLI/MCP and desktop distribution, custom Homebrew tap, prepared server release target; first Mac release unsigned |
| **[hosted hub](../../decisions/hosted-hub.md)** | Now, container not designed | Self-hosted MCP and task sync for cloud agents (R7) |
| **[features/sync/](../../features/sync/product.md)** | Next | Personal multi-device sync with no lost writes (R6) |
| **[features/remote-mcp/](../../features/remote-mcp/product.md)** | Next | Later identity scope for remote MCP: OAuth, tokens, scopes |

**Arcs with no folder yet:** app-polish (Next; outcomes AP1–AP12 in the roadmap, AP11
withdrawn), billing (18b, Next; [product-hosting.md](../hosting/README.md)), capture (19b, Next:
email-to-task, a capture + review PWA, an iOS Shortcut); multiplayer, web-mobile (target Q4
2027), integrations, e2ee (Later). [plan.md](../../flows/delivery/README.md)
owns the order and gates. Delivered mesh arcs: [tech-surfaces.md](../../tech/surfaces/README.md).

Private v1: [private-remote-mcp](../../tech/surfaces/tech-surfaces-private-remote-mcp-1.md#private-remote-mcp) delivers local-source forwarding without sync or UI (R13).
[Deployment acceptance](../../flows/delivery/plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance) remains UNPROVEN and unapproved.

Parent: [Section index](README.md).
