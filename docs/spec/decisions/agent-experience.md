---
type: decision
updated: 2027-01-01
applies: "apps/desktop/src/**, apps/desktop/src-tauri/**"
---

# Native agent experience

**Decision.** Keep the project or task visible while someone asks a question, delegates
work and reviews the result. The same thread follows the work across views.

## Connect an agent

- Offer Shards Assistant, existing identities and Create agent. Let the user inspect the
  workspace path and the separate agent environment in Settings. Setup stays optional.
- Detect installed harnesses without running them. Show provenance and access before linking.
  Offer one-click installation only for verified packages with rollback. Allow manual linking.
  Show sign-in, session readiness, MCP verification and skills separately in Doctor.
  A test message requires a separate action. A missing adapter leaves Copy handoff available.
- Select an identity, harness and model. Start with Ask, Research and Review presets.
  Let users save named combinations of settings, skills, access and limits. Show what the
  provider will receive. Never silently substitute a missing model or widen permissions.
  Changing identity or harness opens a new thread with explicit context transfer.

## Stay beside the work

- Open chat from the toolbar, command menu, Cmd/Ctrl+J, Agents or a task. Asking about
  a task adds removable context and sends nothing until submission. Run task is separate.
- Share the resizable Details slot with chat. Use one sheet at narrow widths. Preserve
  selection, scroll, drafts and keyboard focus when switching. Use the existing shadcn
  Base UI and Animate UI wrappers, accessible AI chat patterns and reduced-motion behavior.
- Keep one composer with context selection, skills and a queued follow-up. Fold tool steps,
  plan updates and attributed subagent work. Keep requests for permission visible. Show
  real state changes, never inferred progress or private reasoning.
- Link claims to matching source excerpts and flag changed or unverified evidence. Let
  the user compare a proposed draft against the current file, request changes, copy or save.
  Confirm the working directory. Preserve intervening edits. Distinguish proposed changes
  from changes an external tool already applied. Saving and finishing remain separate.

## Leave and return

- Group threads by Needs you, Running, Pending start and Recent. Only accepted runs
  can appear under Pending start. A task marked Queued may have no run. Show activity
  count, waiting reason, Stop and Pause new starts. Closing chat leaves work running.
- Respect unsaved edits. Closing the last window with work pending keeps visible menu
  controls for reopening and stopping. Without them, offer to stay open or stop the work.
  Explicit Quit offers to cancel quitting or stop and reap the managed processes. Leave
  other daemon clients alone. No automatic start at login or unattended service after Quit.
  These controls cover agent work only. General tray behavior and reminders stay in AP1.
- Keep unread results available on return. Notify once per transition for input, failure,
  blockage or completion. Prefer inline feedback when visible, a toast in the foreground
  or a redacted OS notification when enabled in the background. Recheck the binding before
  opening the original thread. Denied notification permission leaves the inbox usable.

**Why.** A separate chat application would hide the task context and split review from delivery.

Parent: [Design](../design.md) · [Workspaces](agent-workspaces.md) · [Runs](agent-runs.md).
