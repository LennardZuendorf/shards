# Prepare agent sessions beside the work

## Context

**Serves:** [Workspace identities](../../spec/decisions/agent-workspaces.md)
and [native agent experience](../../spec/decisions/agent-experience.md).

**Constrained-by:** [Execution policy](../../spec/decisions/agent-execution.md),
[run lifecycle](../../spec/decisions/agent-runs.md) and
[daemon compatibility](../../spec/tech/architecture/tech-resident-core-compatibility.md).

## Scope

Let someone prepare an Ask, Research or Review handoff without leaving their task.
Choose Assistant or a discovered role, inspect the role's environment and skill paths,
select references and preview exactly what will be copied. Include only explicitly
chosen task context. Preserve drafts across closing and reopening, separated by vault
and identity. Never send automatically, claim work or change Notes.

Give the Rust host a bounded, cancellable ACP process supervisor for trusted callers.
A prepared binding pins an absolute executable and working directory. Revalidate at
launch. Use private stdio, an explicit environment and no shell interpolation.
Limit active processes to two, one per identity, until cleanup. Return visible text
and stop reason only. Prove behavior with real scripted peers including failures.
A process group aids cleanup and does not sandbox a provider.

## Shape changes

Expose optional discovered role summaries on host_status. Keep the existing public
operations. No native launch until separate control admission and adapter-specific
verification of inherited tools are available. Discovery and copying grant no access.
