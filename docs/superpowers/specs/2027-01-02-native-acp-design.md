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

## Local wire contract

Require a distinct 0600 secret and an active desktop event lease over the owner-only
Unix socket. Advertise versioned native support only there. Link via OS selection and
native confirmation of recipient, executable identity and restrictions. Recheck the
selection across the dialog. Derive cwd from admitted config. Reject missing roles,
human collisions, vault aliases and changed config. Use a private, fresh adapter home.
Snapshot role instructions with bounded no-follow reads. Send skill paths by explicit
selection. Retain the same context in follow-ups until the user ends the session.

Give each link an opaque generation. Require that generation, a unique request ID and
the last observed turn for Ask. Poll returns the current request ID, turn, state, partial
visible text and termination reason. A lost reply triggers inspection without resending.
Stop targets the generation. Revoke on desktop session loss, shutdown or workspace
change and count the worker through child cleanup. Show close confirmation during
agent work. Include an executable example using a fixed local Ollama endpoint.
