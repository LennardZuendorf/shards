# Native ACP conversations

## Context

**Serves:** [Native experience](../../spec/decisions/agent-experience.md) and
[agent workspaces](../../spec/decisions/agent-workspaces.md).
**Constrained-by:** [Execution](../../spec/decisions/agent-execution.md),
[run lifecycle](../../spec/decisions/agent-runs.md) and
[daemon compatibility](../../spec/tech/architecture/tech-resident-core-compatibility.md).

## Decisions

Use Link, Inspect, Ask, Poll and Stop from the main Tauri window. Only Link can select
an executable, through an OS picker and explicit native trust dialogue. Support
standalone text-only ACP adapters whose operator verifies they disable inherited
tools and MCP. Ship an example for local inference. No fallback to a detected CLI,
login environment, vault cwd, MCP, permission grants or filesystem callbacks.
An adapter remains same-user code. Never present process cleanup as isolation.

Keep one private link per desktop session, binding and recipient. Pin the role folder
or a private Assistant home. Refuse collisions and changed bindings. Supply role
instructions and only selected skill references. Each Ask executes an explicit prompt
on a daemon worker. Stream visible text by polling snapshots. Retain the same ACP
session for follow-ups until Stop, expiry, failure, relink or control loss. Enforce two
live processes, one per identity, including cleanup. Keep model work off the UI and
vault worker pool. No claims, automatic task edits, remote control or persistent history.

## Shape changes

Expose native-only operations under a separate authenticated Unix socket route
and Tauri commands. Require a live UI session plus private daemon bootstrap secret,
pinned instance, protocol, vault and config. Never send secrets to the webview.
No generic host, browser, MCP, CLI or network control. Preserve the existing
clipboard option for older hosts and browser preview.
