---
type: flow
updated: 2027-01-01
---

# product-cli: Install and adoption

## `shards install`

- `shards install` registers the Shards plugin with every supported agent found (Claude Code, Codex).
  On a terminal the operator can deselect agents. `--agents` chooses without a prompt.
- The plugin is generated on this machine from the skills in the binary. It starts the installed
  `shards-mcp` with `SHARDS_AGENT` set to the host's name, and carries no hooks.
- `shards install --local [DIR]` writes a marked instruction block into `DIR/AGENTS.md`, and an
  `@AGENTS.md` import into `CLAUDE.md` when it would not otherwise be read.
- `--dry-run` changes nothing. `--undo` removes only what `install` added. A second run changes nothing.
- It runs in the CLI process, without the daemon, and is not an MCP tool.
- Installation grants no launch authority. The external host owns scheduled work as described in
  `docs/agent-tasks.md`. [Native ACP execution](../../decisions/agent-execution.md) requires
  a separate trusted link and manual start or approved local assignment rule.

## When agents use Shards

- Mainly for knowledge work. Multi-step knowledge work in an adopted folder or enrolled project has a
  claimed task.
- Coding needs no task outside an enrolled project: only handoff, lasting decisions, or on request.
- Questions, one-line edits and conversation need no task.
- Memory needs no adoption: lasting preferences, corrections and decisions are saved and recalled
  unasked. Routine work is never saved.

---

Parent: [Section index](README.md).
