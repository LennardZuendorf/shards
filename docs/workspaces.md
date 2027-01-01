# Workspaces

A workspace is one Markdown folder for your notes and tasks. Agent folders can live separately. For new setups, Shards suggests sibling paths:

```
~/workspace/
  notes/             knowledge; project notes go in notes/projects/
  tasks/  memories/  scratch/  assets/
  projects/<name>/   optional shared working files; Shards does not read them
~/agents/<name>/     one folder per agent
```

Nothing has to move to use it. Point a space at a folder you already have
([configuration](configuration.md)), or keep your files where they are. By default agent folders live in `agents/` inside the workspace.

## Agent folders

```bash
shards agent new triage     # creates agents/triage/, overwrites nothing
shards agent list
shards agent show triage    # files, skills, routines and unfinished tasks
shards task new "Sort the inbox" --owner triage
```

| File | Holds |
|---|---|
| `AGENTS.md` | What the agent is for and how it behaves |
| `STATE.md` | What is in progress |
| `ROUTINES.md` | Recurring jobs |
| `lessons.md` | Rules learned the hard way |
| `skills/` | Skills only this agent uses |

Shards discovers `SKILL.md` one folder below each role-local `skills/`, `.agents/skills/`, and `.claude/skills/` directory. `shards agent show` reports their relative paths, including duplicate names in different roots. It does not follow links to skills. Add any other files and subfolders; Shards leaves them alone.

A folder counts as an agent when it holds `AGENTS.md` or `CLAUDE.md`. Its name can own tasks, even when
`[tasks].collections` does not list it. In `ROUTINES.md`, each `## ` heading is a routine, and a
`Schedule:` line under it is shown as its schedule. Shards shows routines; it does not run them.

Agent files are not part of `shards search` unless they are inside the notes folder.

To use another folder, or none:

```toml
[agents]
dir = "~/agents"  # absolute sibling path; or "team" relative to the workspace, or false
```

A vault linked to a hub sends agent names when you run `shards sync setup`. Run it again after you add
an agent.

## Work and personal

Keep company and personal material in two workspaces. Each has its own config file, so tasks, memories
and agents never mix.

```bash
shards --config ~/.shards/work.toml init --path ~/work-brain
SHARDS_CONFIG_PATH=~/.shards/work.toml shards agent new triage
```

Set `SHARDS_CONFIG_PATH` for every agent that belongs to the work workspace.
