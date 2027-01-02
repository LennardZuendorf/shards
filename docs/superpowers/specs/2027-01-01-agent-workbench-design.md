# Agent workbench foundations

## Context

**Serves:** [Workspace and identity boundaries](../../spec/decisions/agent-workspaces.md)
and [native setup](../../spec/decisions/agent-experience.md).

**Constrained-by:** [Execution policy](../../spec/decisions/agent-execution.md),
[run lifecycle](../../spec/decisions/agent-runs.md) and
[daemon compatibility](../../spec/tech/architecture/tech-resident-core-compatibility.md).

## Scope

First let people inspect the existing agents directory separately from the active vault.
Settings distinguishes disabled discovery from a host that cannot report the path.
The existing agent show command lists only skill manifests belonging to the selected role.
Expose relative paths so duplicate names remain distinct. Never read or activate a skill
through a link. Leave all configured roots, existing files and Notes in place.

Then establish a Rust ACP transport for a single manual turn. Accept only a caller-supplied
transport. Exchange ACP v1 initialize, session/new and session/prompt with no MCP servers
or client capabilities. Forward visible text for this session, ignore private reasoning,
deny tool permissions and bound frames. Exercise the protocol with a scripted peer.
No launch, claim, browser endpoint or implicit authorization. Wiring real adapters needs
a separate trusted local binding and daemon supervision.

## Shape changes

Add optional agents_dir to host_status and relative skills to agent show. Document how
to set sibling paths and inspect an identity. Keep the protocol below the UI.
