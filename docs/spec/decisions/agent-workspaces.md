---
type: decision
updated: 2026-12-25
---

# Agent workspaces

**Decision (owner, 2026-12-25):** company and personal material live in separate workspaces, each
with its own config. Shards understands `agents/<name>/` folders: it lists them, lets them own
tasks and shows their routines.

- Agent files are plain Markdown beside the five spaces, not a sixth space.
- `[agents].dir` names the folder; the default is `agents`, `false` turns it off.
- A folder with `AGENTS.md` or `CLAUDE.md` is a valid task owner.
- New CLI verbs, chosen by the session under the owner's delegation: `shards agent list`, `show`
  and `new`. No MCP tool is added.
- Shards never runs a routine.

**Why:** agent definitions keep large, free-form folders that any editor must be able to change.

See the [design](../../superpowers/specs/2026-12-25-agent-workspaces-design.md).

Parent: [Tech hub](../tech.md).
