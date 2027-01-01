---
type: decision
applies: "src/config.rs, src/domain/agents.rs, src/domain/owner.rs, src/cli/agent.rs"
updated: 2027-01-01
---

# Agent workspaces

**Decision.** Use one active Markdown workspace and one independently configurable
agents directory. For new setups recommend sibling paths such as `~/workspace/`
and `~/agents/`. Settings shows both. Separate configurations can still keep work
and personal data apart. A workspace switcher and cross-workspace runs are out of scope.

**Why.** People can change a role's instructions, skills or model without moving
their work. Putting every role in a shared skill directory exposes unrelated skills
to harness discovery. Keeping memories inside each role would fragment project knowledge.

## Identities and environments

- Shards Assistant has a managed home for chat even with discovery off. It cannot
  own or run tasks. **Create agent** sets up a separate home such as
  `~/agents/researcher/` on request. Existing folders and user files stay in place.
- Preserve `[agents].dir`. An absolute path can point outside the workspace. A relative
  path must stay inside it. Unset or `true` keeps the existing `agents/` default.
  `false` disables folder discovery. Read only the configured root, without merging
  other directories or silently falling back when it goes missing.
- Preserve `shards agent list|show|new`. An agent folder with `AGENTS.md` or `CLAUDE.md`
  supplies an owner ID even without a `[[members]]` entry. Keep `ROUTINES.md` informational.
  A member without an agent folder can receive assignments but cannot run them locally.
- Execution requires an explicit trusted local link between a valid owner ID, its
  unique agent folder and a harness for this workspace. Neither discovery nor roster
  membership grants trust. Block missing folders and collisions with humans or Assistant.
- Folder names remain owner IDs across display name, harness and model changes.
  Show unresolved owners after a rename or removal. Never rewrite past ownership.
- Each environment holds role instructions, specialized skills and references.
  Keep `skills/` and support role-local `.agents/skills/` and `.claude/skills/`.
  Supply the common Shards skill and only the selected role's approved skills.
  A skill describes a method. Installing one never creates an assignee.
- A harness runs the selected model. Snapshot the identity's preset for each run.
  Report inherited instructions and tools before [execution](agent-execution.md).

## Where work lives

Keep the five spaces and their configured paths. The following examples use defaults.

| Location | Ownership and purpose |
|---|---|
| `tasks/` | `owner` names the accountable assignee. A claim identifies the current worker and session. |
| `memories/` | Durable facts, preferences and lessons use `owner`, `scope` and optional `project`. Private scope filters recall without enforcing file access. |
| `scratch/<agent>/` | Each identity has named temporary pads. Concurrent runs use distinct names. |
| `assets/` | Shards manages attachments and their links to records. |
| Notes | Preserve existing location, contents and behavior. No wiki, starter notes or migration. |

A project's existing note ID links its tasks and memories. The user can explicitly
associate a working directory such as `projects/interviews/` for a brief, drafts
and deliverables. Creating a folder never creates a project or identifies one by
name. Respect existing space boundaries, including workspaces where Notes spans
the whole vault. A directory association alone grants no file access.

Parent: [Tech hub](../tech.md).
