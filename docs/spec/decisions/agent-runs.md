---
type: decision
updated: 2027-01-01
applies: "src/domain/tasks.rs, src/sync/**, crates/shards-host/**, apps/desktop/src/**"
---

# Assignment, execution and review

**Decision.** Keep the assignee, executing session and human acceptance separate. A person
can ask a question without a claim. Task execution requires a fresh, verified claim. A
completed turn supplies an answer or draft. Only an explicit finish closes the task.

## Start and stop

- Run manually by default. A separate local rule may opt one identity and trusted preset
  into new desktop assignments on this machine. Only a successful create-with-owner or
  owner change can issue a receipt. Ignore unchanged saves, backlog, sync, imports, CLI,
  MCP, routines and Undo. Deduplicate by mutation ID, binding and resulting task revision.
- After 30 seconds or Run now, queue the receipt once. Neither bypasses pause or capacity.
  Cancel keeps the assignment. Toast duration and session Undo stay unchanged.
  Require live desktop authority at dispatch. A visible background menu can retain it.
  Invalidate pending launches on Quit, control loss or a change of workspace binding.
  Undo invalidates the intent first. Reverse only the expected revision under lock, including
  restoring no owner or reversing a creation. Stop a live run before reversal and disclose
  existing side effects. Never delete a concurrently edited task.
- Approve the unattended input up front. Limit it to assigned task content, role, selected
  instructions and provider. No ambient tools, history, file access beyond approved inputs,
  MCP servers, shell, direct edits or network tools. Require verified adapter enforcement.
  Otherwise offer manual Run. Revoke the rule on trust, role, binding or preset changes.
- When a slot opens, recheck readiness, dependencies, owner, revision, occurrence and absence of a
  claim under the domain lock. Never adopt or force. On linked vaults require exclusive
  hub confirmation of actor, harness and unique session. Offline or tentative is insufficient.
  Stop on loss of authority. Only the matching claim can be released.
- Preserve [accountable delegation](../concepts/product/product-requirements-2.md) and
  [enrolled hooks](../tech/surfaces/tech-surfaces-local-agent-harness-1.md). The daemon
  writes authorized claims, intent, progress, evidence, checkpoints and releases as the agent,
  independently of adapter tools. Refuse competing or unverifiable enrolled lifecycles.
  Record the result and next actor before release. Finish only against the reviewed revision, owner and
  expected occurrence with no competing claim. Reconcile uncertain outcomes before any retry.

## Bounded work

- Default to two concurrent processes, one per identity and task, with one cooperating
  writer per target. Queue eligible work fairly. Allow independent cancellation and pause.
  A pending permission occupies a slot. Count work through cleanup to prevent idle exit.
- Default to one turn. Opt into a goal with explicit criteria, a deliverable and shared
  limits of three turns or 15 minutes. Permit one corrective turn against failed objective
  checks and one reviewer turn. Stop on stalled progress, denial, cancel or exhausted budget.
  Require reliable usage accounting for a hard cost cap. People judge subjective results.
- A consultation gets a bounded excerpt. Independent delegates need linked child tasks
  and their own verified claims. Limit delegation to one level, propagate cancellation
  and release a waiting parent's process slot. Hide unsupported native child controls.
- Keep a bounded, private local run journal outside the vault. Redact secrets and allow
  ephemeral chat and clearing history. Recover interrupted work and reconcile claims.
  Never replay an uncertain prompt. Durable work belongs in the workspace.

**Why.** Launching from file changes or inferring completion from a model response can
duplicate work across devices and advance a recurring task twice.

Parent: [Tech](../tech.md) · [Execution](agent-execution.md) · [Experience](agent-experience.md).
