---
updated: 2026-12-25
---

# Agent workspaces: one Markdown workspace with agent folders

## Context

- **Serves:** roadmap row 16d. Notes, tasks, memories and agent definitions live in one Markdown
  folder that Shards understands.
- **Constrained-by:** `AGENTS.md` §0 (new verbs need sign-off), §6 (spaces, sandbox, one walk).
- **Owner answers (2026-12-25, relayed by the coordinating session):** company and personal material
  are separate workspaces. Shards should understand `agents/<name>/` folders: list them, assign
  tasks, show routines. Sessions decide other open points and list each choice.

## Goals

- A suggested layout that existing folders can adopt without moving files.
- A default place for agent files, with any depth of subfolders.
- An agent folder is an identity: it can own tasks.

## Non-goals

- Running routines or starting agents (16e, 16a).
- Writing the root `AGENTS.md` block: `shards install --local` owns it.
- A sixth space, a search corpus for agent files, or hub file sync.

## Layout

```
<workspace>/
  AGENTS.md          root instructions (written by shards install --local)
  notes/             knowledge; notes/projects/ holds project notes
  tasks/  memories/  scratch/  assets/
  agents/<name>/     AGENTS.md  STATE.md  ROUTINES.md  lessons.md  skills/  + any folders
  projects/<name>/   optional shared working folders; Shards does not read them
```

One workspace is one config file and one vault. Company and personal work use two:
`shards --config ~/.shards/work.toml init --path ~/work-brain`, and agents run with
`SHARDS_CONFIG_PATH` set to the one they belong to.

## Behaviour

**Agent folder.** A direct child of the agents folder that holds `AGENTS.md` or `CLAUDE.md`. The
folder name is the identity. Dot folders, symlinked folders and files that resolve outside their
folder are ignored.

**Config.** `[agents].dir`: a path relative to the vault (default `agents`), an absolute path, or
`false`. A relative path may not leave the vault. A missing folder means no agents.

**Assignment.** A folder agent's name is a valid owner even when `[tasks].collections` does not list
it. `host_members` includes folder agents as `agent`, so the desktop assignee list shows them.
`shards sync setup` sends their names to the hub.

**Commands** (CLI only):

| Command | Does |
|---|---|
| `shards agent list` | Name, routine count and unfinished task count per agent |
| `shards agent show <name>` | Folder, files, routines with schedule, unfinished tasks |
| `shards agent new <name>` | Creates the folder and any missing standard file; overwrites nothing |

**Routines.** Each `## ` heading in `ROUTINES.md` is one routine. A `Schedule:` line under it is its
schedule, as free text. Shards shows routines and never runs them.

## Approaches

| Approach | Trade-off |
|---|---|
| Agent folders as their own config entry (chosen) | No new space, no entity type; files stay plain Markdown that any tool edits |
| A sixth space with ids and verbs | Uniform, but imposes frontmatter on agent files and grows every surface |
| Point `scratch` at `agents/` and allow nesting | Reuses verbs, but scratch names are slugs, so `AGENTS.md` and `STATE.md` cannot be addressed |

## Decided by the session

- Three CLI verbs, no MCP tools: agents read their folder with their own file tools. The MCP table
  stays at 43.
- `agent new` is CLI only, so an agent cannot mint identities over MCP.
- Scratch is unchanged. Retiring it waits until agent folders are in daily use.
- No `init` flag: `agent new` is how the layout is suggested.
- Project working folders are a convention, not a feature.

## Later

Search over agent files, scratch retirement, `agent` MCP tools for hosts without file access, hub
member refresh without rerunning `sync setup`, and the desktop agent view (16a).
