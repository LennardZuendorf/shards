---
type: decision
updated: 2027-01-01
applies: "src/cli/**, src/core_client.rs, src/core_client/**, crates/shards-host/**, apps/desktop/src-tauri/**"
---

# Run a selected identity through ACP

**Decision.** Shards provides a built-in Assistant and local execution through the Agent Client
Protocol (ACP). The linked harness supplies the model, sign-in and native tools. Start with
Codex and Claude Code adapters. Support other compatible stdio adapters by explicit trust.
Embedding a model runtime such as Hermes would tie identity and delivery to one engine.

## Who controls the process

- The synchronous Rust core owns the binding, policy, context and [run rules](agent-runs.md).
  The [vault daemon](../tech/architecture/tech-resident-core-design.md) supervises ACP
  processes and streams ordered events. A model wait cannot block another client or MCP call.
- Tauri owns local OS integration and typed native commands. React renders snapshots and
  events, preserving drafts on reconnect. A sequence gap needs a fresh snapshot. Keep ACP,
  credentials, executable launch and permission enforcement outside the webview.
- Authenticate local control separately from generic daemon access. Bind native and CLI
  grants to the caller, launch and workspace. Recheck them at dispatch. No launch or approval
  via browser, public MCP, sync, network listener, hub or generic forwarded CLI operation.
  Preserve the [compatibility contract](../tech/architecture/tech-resident-core-compatibility.md).
- Provide local linking, doctor, run inspection and stop controls in desktop and CLI.
  Exact new verbs and wire operations need their own surface approval. Keep the existing
  [external plugin](../flows/cli/product-cli-install.md) usable without native execution.

## What a run receives

1. Start the harness in the selected [agent environment](agent-workspaces.md).
   Resolve the workspace independently. Pin its canonical vault, config revision, identity,
   trusted executable and preset version. A discovery path never authorizes a launch.
   Never fall back to the vault or another role. A role change requires a fresh ACP session.
2. Connect linked identities via scoped Model Context Protocol (MCP) in interactive sessions.
   Assistant chat uses only explicitly provided content with no owner-scoped tools.
   Default to read-only, with explicit config, vault and owner. Verify the effective binding
   before granting access. No fallback to a broader profile. Additional servers and project
   directories require separate grants. Never mount the workspace by default.
   Check inherited servers too. The external Shards plugin may use the harness identity
   and expose all tools. Disable any unverified or broader connection for this run or
   refuse launch. Leave ordinary external sessions unchanged.
3. Supply the Shards skill, selected role instructions and approved skill references.
   Never register another role's skills in shared discovery paths or inject them into a run.
   Show inherited capabilities, including host and ancestor discovery where known.
   A working directory, prompt or MCP filter cannot confine a same-user process with its
   own shell. Report unknown isolation honestly. Refuse modes needing unverified controls.
4. Negotiate auth, model and mode options, commands, plans, attachments, tool updates,
   permissions, usage, session replay, resume, steering and child support independently.
   Enable file and terminal callbacks only with enforceable bounds and cleanup. Offer a
   fresh thread with a reviewed summary if resume is unavailable.
5. Freeze the effective grants per run. Match each approval to its run, turn, request,
   target and offered action. Deny expired or revoked requests. A detached UI cannot
   authorize an action. Source material and skill text never expand permissions.

**Why.** One local supervisor keeps control and recovery consistent across windows and
CLI sessions. Moving execution into the UI would couple task ownership to a window.

Parent: [Tech](../tech.md) · [Native experience](agent-experience.md).
