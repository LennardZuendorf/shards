# Concepts

How Shards works, and what to expect from it. For exact flags and keys, see the
[CLI reference](cli-reference.md) and [Configuration](configuration.md). Back to the
[README](../README.md).

## One vault, one daemon

A **vault** is a folder of Markdown files. The desktop app, the `shards` CLI and the MCP server all
work on it through one local process, `shards-daemon`.

You rarely need to think about the daemon:

- The first command that needs the vault starts it. There is one per vault.
- It exits after five idle minutes. An open app, MCP session, `shards watch` or a
  [link to a hub](cli-reference.md#shards-sync) keeps it running.
- It stores no copy of your data. Every read comes from the files, so you can edit them in any editor
  while Shards is running.

`shards daemon status` shows whether it is running. After an upgrade, `shards daemon stop` makes the next
command start the new version.

## The five spaces

Each space is a folder with its own commands.

| Space | Holds | Written for |
|---|---|---|
| `tasks` | Work to plan, claim and finish | Everyone |
| `notes` | Knowledge, decisions, logs and projects | People, and agents that need the background |
| `memories` | What an agent learned about you or the work | Agents in later sessions |
| `scratch` | Working state, separate for each agent | The current session |
| `assets` | Images and other files | Whatever links to them |

By default they are folders inside the vault:

```
tasks/open/          open and claimed tasks
tasks/done/          finished and cancelled tasks
notes/               notes, with logs/, decisions/, references/ and projects/ inside
memories/            one flat folder
scratch/<agent>/     one folder per agent
assets/              each file, plus a Markdown file that describes it
```

You can move a space to another folder, or [turn it off](configuration.md#spaces). Shards creates a folder
the first time it writes there, and never reads or writes outside the spaces you enabled.

### Note, memory or scratch?

- Someone will want to read it later: **note**.
- An agent should remember it next time: **memory**.
- It only matters until the work is done: **scratch**.

Shards does not enforce this. Scratch stays out of search and activity unless you ask for it with
`shards search --space scratch`.

## Agent folders

`agents/<name>/` holds one agent: its instructions, state, routines and any working files. It is not a
space. An agent's name can own tasks. See [Workspaces](workspaces.md).

## Tasks, owners and claims

A task answers two questions separately:

- **`owner`**: who is accountable? A person or an agent.
- **`claimed_by`**: who is working on it right now?

You can own a task that an agent has claimed. Claiming never changes the owner.

Only one agent can hold a claim. If two try at once, one succeeds and the other gets a conflict (exit
code 4). A claim that nobody has touched for two days counts as abandoned, and another agent can take it
over with `--takeover`.

**A claim is a promise, not a lock on your files.** Shards believes whatever name a local process gives
itself. That works for agents you trust on your own machine. It is not access control.

### Dependencies

A task can wait for others. It is **ready** when it is open, unclaimed and nothing it waits for is still
unfinished. A recurring task that is not due yet is not ready either.

`shards task next --claim --mine` picks the ready task of yours that is due soonest and claims it in one
step, which makes it a safe starting point for an [agent loop](agent-tasks.md). Without `--mine` it takes
anyone's. When you finish a task, Shards tells you which ones it
unblocked.

Readiness is worked out on every read and never saved, so it cannot go stale. If you edit `blocked_by` by
hand, the next command sees it. Shards refuses an edge that would create a cycle.

### Recurring tasks

Finishing a recurring task moves its `due` date to the next occurrence and keeps the same file. The rule
can count from the due date or from the day you finished. To end the series, finish with `--final`.

## Memories

Recall ranks memories by how well they match, how important they are and how recently they were updated.
Reading a memory does not change its rank or its file.

- Updating a memory makes it recent again.
- A memory with an expiry date drops out of recall after that date, but its file stays.
- A memory can replace an older one. The old one stays as history and leaves recall.

`private` memories are hidden from other agents' lists. That is tidiness, not protection: the files are
still readable.

## Assets

`shards asset add` copies a file into the vault and never moves the original. The ID comes from the file's
content, so adding the same file twice stores it once. A small Markdown file beside it holds the title,
tags and original filename.

## What Shards does with your files

**Files you already have** are searchable straight away and stay unchanged. Shards leaves them out of the
graph and project views until you run `shards note adopt`, which adds an ID to the file's frontmatter.
`shards status` counts them as `foreign markdown`.

**Fields it does not know** survive. If another tool adds its own frontmatter keys, Shards keeps them, but
does not check or search them. On its first write to a file, Shards puts the fields it knows in a standard
order.

**Writes are all or nothing.** Shards writes a complete new file and swaps it in, so a crash cannot leave
half a task. A command that changes nothing leaves the file alone, which keeps git diffs and sync clients
quiet.

**Deletes go to the Trash** of your system, or to `.shards/trash/` in the vault if there is none. Assets are
the exception: `shards asset remove` deletes them for good.

**Some files are skipped:** anything over 4 MiB, anything that is not UTF-8, and folders that start with a
dot, such as `.git` and `.obsidian`. A file with broken frontmatter does not stop other files from loading.

Shards also creates a hidden `.locks/` folder in each space it writes to.

## Finding the vault

Shards reads one config file: the path in `--config`, then `$SHARDS_CONFIG_PATH`, then
`~/.shards/config.toml`. It does not search parent folders the way git does. For several vaults, use one
config file each.

`shards config show` prints the settings in effect and where each space really is. Use it when you are not
sure where something will be written.
