# Connect coding agents

`shards install` connects Claude Code and Codex. Any other client that can start a local MCP server takes a
short config entry. Back to the [README](../README.md).

Connecting gives an agent the tools. It does not make the agent do anything: see
[Agents that take tasks](agent-tasks.md).

## Install

Create a vault first (`shards init`), then:

```bash
shards install                    # every agent found on your PATH
shards install --agents claude    # or: codex
shards install --dry-run          # show each change, make none
shards install --undo             # remove what install added
```

In a terminal, `install` lists the agents it found and lets you leave some out. Restart the agent afterwards.

| Agent | Works as | What install writes |
|---|---|---|
| Claude Code | `claude-code` | a plugin in `~/.shards/plugin/claude/`, registered with `claude plugin` |
| Codex | `codex` | a plugin in `~/.shards/plugin/codex/`, registered with `codex plugin` |

The plugin starts `shards-mcp` and carries two skills: `shards` (how to use the vault) and `using-shards`
(when a piece of work needs a task). It has no hooks and no schedule. Checked with Claude Code 2.1.358 and
Codex CLI 0.180.0 on Linux.

## Tell a project to use Shards

```bash
shards install --local [folder]
```

This writes a marked block into the folder's `AGENTS.md`, and imports it from `CLAUDE.md`. The block tells
agents working there when to create and claim a task, and when not to. Text outside the markers is kept.

## Names

Each agent works under a name. That name owns its tasks and holds its claims.

- `shards install` sets `claude-code` and `codex`.
- For any other client, set `SHARDS_AGENT` in its MCP entry.
- If `[tasks].collections` lists names, each agent's name must be in it. `install` adds it for you.
- Two agents under one name share claims. Give a [scheduled agent](agent-tasks.md) its own.

Names are not access control. Shards believes what a local process says.

## Other MCP clients

```json
{
  "mcpServers": {
    "shards": {
      "command": "shards-mcp",
      "env": { "SHARDS_AGENT": "my-agent" }
    }
  }
}
```

If the client cannot find `shards-mcp`, use the full path from `command -v shards-mcp`.

For one Claude Code project without the plugin, save the same JSON as `.mcp.json` in its root.

| You want | Use |
|---|---|
| Memory only, not the rest of the vault | `"command": "shards", "args": ["mcp", "--tools", "memory"]` |
| A shell instead of MCP | `SHARDS_AGENT=my-agent shards … --json`, with [exit codes](cli-reference.md#errors) |
| Another vault | `SHARDS_CONFIG_PATH` in `env` |
| An agent in the cloud | Your [remote server](sync.md#remote-server) |

## Check that it works

```bash
shards task new "Connection check" --owner my-agent
```

Start a fresh session and ask: *"List my open Shards tasks. Do not claim or change anything."* The answer
should show that task. If it shows another name's tasks or none:

| Problem | Look at |
|---|---|
| No Shards tools | Restart the agent. In Claude Code, `/mcp` and `claude plugin list` show what loaded |
| Every call reports a config error | Run `shards config show` with the same `SHARDS_CONFIG_PATH` |
| `owner` is refused | `[tasks].collections` does not list the name |
| `outcome_unknown` | The write may have happened. Read the item before trying again |

The desktop app's **Agents → Set up an agent** shows the same check, and builds the guarded developer preview
described in the [MCP reference](mcp-reference.md#local-agent-harness).

## What to ask for

- "Take my next Shards task." The agent claims one and works on it.
- "Put this on the task list for codex." Another agent can then pick it up.
- "Remember that we deploy from the release branch." Saved as a memory for later sessions.
- "What did we decide about the package name?" Searched in notes and memories.
