<div align="center">

<img src="docs/img/header.png" alt="shards. Productivity for humans and agents, in Markdown you own." width="100%">

### The task manager you share with your agents

[![release](https://img.shields.io/github/v/release/LennardZuendorf/shards?sort=semver&label=release&labelColor=3A3733&color=A83D14)](https://github.com/LennardZuendorf/shards/releases/latest)
[![ci](https://img.shields.io/github/actions/workflow/status/LennardZuendorf/shards/ci.yml?branch=main&label=ci&labelColor=3A3733)](https://github.com/LennardZuendorf/shards/actions/workflows/ci.yml)
[![license: Sustainable Use](https://img.shields.io/badge/license-Sustainable%20Use-605B54?labelColor=3A3733)](LICENSE)

[Install](#install) · [Quick start](#quick-start) · [What you can do](#what-you-can-do) · [Connect an agent](#connect-an-agent) · [Docs](#documentation)

</div>

You plan in a desktop app. Your agents take tasks from the CLI or over MCP, once you
[set them up to](docs/agent-tasks.md). Everyone works on
the same folder of Markdown files, on your machine. There is no account and no database, and every
task, note and memory opens in the editor you already use. The app runs on macOS, the CLI and MCP
server on macOS and Linux.

## Why Shards

- **One list for people and agents.** Every task has an owner who is accountable and a claimer who
  is working on it now. When two agents reach for the same task, one gets it and the other is told no.
- **Agents know what to do next.** Tasks can block each other. `shards task next --claim --mine` hands an
  agent the next ready task assigned to it, and finishing a task reports what it unblocked.
- **A task manager you would use anyway.** Due dates, deadlines, recurrence, subtasks, projects,
  labels and priorities, with list, table and board layouts, saved views and natural-language quick add.
- **Memory that outlives the session.** Agents keep memories and scratchpads beside your notes, where
  you can read, edit or delete them.
- **Your files stay yours.** Shards reads and writes plain Markdown with YAML frontmatter. Use it
  next to Obsidian, git or your sync client, and keep everything if you stop using it.

## Install

| | Runs on |
|---|---|
| **CLI and MCP server** | macOS 13.3+ (ARM and x86-64); Linux x86-64 with glibc 2.35+ or ARM64 with glibc 2.39+ |
| **Desktop app** | macOS 13.3+, on Apple Silicon and Intel |

**Desktop app, with the CLI and MCP server**, from Homebrew:

```bash
brew install --cask LennardZuendorf/tap/shards
```

The app is not notarized by Apple, so macOS asks you to [approve it](docs/releases.md#first-mac-launch) on
first launch. The app then asks for a vault folder
and your name, if you have not run `shards init`.

**CLI and MCP server only**, from Homebrew:

```bash
brew install LennardZuendorf/tap/shards-cli
```

**CLI and MCP server from source**, with Rust 1.94+. This installs into `~/.cargo/bin`:

```bash
git clone https://github.com/LennardZuendorf/shards.git
cd shards
./scripts/install.sh
```

Without Homebrew or Rust, download an archive or disk image from the
[releases page](https://github.com/LennardZuendorf/shards/releases/latest).

Packaged installs give you the latest release; this page describes `main`.

## Quick start

Create a vault and two tasks, where one waits for the other:

```console
$ shards init
wrote config to /home/you/.shards/config.toml

$ shards task new "Ship the rename" --priority high
created t-1FEG

$ shards task new "Write the changelog" --due 2027-01-15
created t-1W56

$ shards task block t-1W56 --on t-1FEG
blocked t-1W56 by t-1FEG
```

An agent takes the next ready task and finishes it:

```console
$ SHARDS_AGENT=claude-code shards task next --claim
t-1FEG	claimed	claude-code	-	high	Ship the rename

$ SHARDS_AGENT=claude-code shards task finish t-1FEG
unblocked: t-1W56
finished t-1FEG
```

Without `--mine`, `task next` takes any ready task, yours included. Your IDs will differ. The vault is at `~/.shards/vault`, and each task is one file in it.

The desktop app opens the same vault. `shards --help` lists every command.

## What you can do

### Plan your work

The [desktop app](docs/desktop-app.md) has an inbox, Today, Upcoming and Waiting on me views, projects with
sections, and saved views as a list, table or board. Press `q` and type a task the way you would say it:

```text
Review PR #shards /backend @urgent-review p1 tomorrow 5pm every weekday {friday} +claude-code
```

That sets the project, section, label, priority, due date, recurrence, deadline and assignee. The CLI has
the same fields. Finishing a recurring task moves it to its next date:

```console
$ shards task new "Send the weekly report" --due 2027-01-04 --recur "FREQ=WEEKLY;BYDAY=MO"
created t-Z1DD

$ shards task finish t-Z1DD
recurring: t-Z1DD is next due 2027-01-11
finished t-Z1DD
```

More: [dates and recurrence](docs/cli-reference.md#dates-and-recurrence).

### Hand work to agents

In the desktop app, open **Chat** with Cmd/Ctrl+J, choose a recipient, and link a trusted local
text-only ACP adapter. Send a message to stream a reply, then follow up in the same session.
**Ask about task** attaches a removable excerpt. The browser preview and older hosts offer
**Prepare handoff** for copying a draft into an external session.
[Native chat and local Ollama setup](docs/workspaces.md#chat-in-the-desktop-app)

Assign a task to an agent, or let agents pull the next one that is ready. Start the session
yourself, or [schedule it](docs/agent-tasks.md) to check its queue. A claim belongs to one agent at
a time, so a second one is turned away:

```console
$ shards --owner codex task claim t-H99K
task t-H99K already claimed by claude-code
```

Agents log progress on the task, and hand it back with a note when they get stuck:

```bash
shards task append t-H99K "Renamed the crate, docs are left" --timestamp
shards task release t-H99K --note "Needs a decision on the package name"
```

More: [agents that take tasks](docs/agent-tasks.md), with setup for Claude Code and Codex.

### Remember across sessions

What an agent learns in one session, the next one can recall. Memories are Markdown files, ranked by match,
importance and recency:

```bash
shards memory new "Staging deploys need the VPN" --kind procedure --importance 4 \
  --body "Connect to the VPN first, then run task deploy."
shards memory recall "staging deploy"
```

Working state that only matters until the job is done goes into a scratchpad instead. More:
[memories](docs/concepts.md#memories).

### Search everything

One search covers tasks, notes, memories and assets:

```bash
shards search "vpn"
shards search "vpn" --space memories
```

Keyword search needs no setup. To search by meaning, connect
[indexed](https://github.com/LennardZuendorf/indexed), a local semantic index. More:
[search setup](docs/configuration.md#search).

### Use the Markdown you already have

Point Shards at an existing folder, from Obsidian or anything else. Your files become searchable and stay
unchanged until you edit or adopt them:

```bash
shards init --path ~/my-vault --obsidian
```

If Quick start already wrote a config, add `--force`, which replaces it. Shards adds its own folders beside
yours. Read
[Use a vault you already have](docs/configuration.md#use-a-vault-you-already-have) first.

### Sync your tasks

**With Todoist.** Copy your Todoist tasks into the vault, and send changes back for the projects you choose:

```bash
shards todoist connect
```

Deletes travel both ways, so read [how the sync behaves](docs/cli-reference.md#shards-todoist) before you
list a project.

**Through a remote server.** Run the server as a Docker container on your own host. It gives
cloud agents your tasks while your laptop is off, and keeps several laptops in step:

```bash
shards sync setup --hub https://hub.example.com
```

Build the remote server from source. The [deployment guide](docs/hub-deployment.md) has examples for Fly.io,
Railway and Render. Start with throwaway tasks. The [remote server operator guide](crates/shards-server/README.md)
covers tokens, backup and limits.

## Connect an agent

Run `shards install` to register Shards with Claude Code and Codex on this machine. It sets up every one it
finds on your PATH; in a terminal it lets you deselect some first:

```bash
shards install                    # Claude Code and Codex
shards install --agents claude    # one of them
```

To give a project the Shards instructions, run `shards install --local [folder]`. It writes a marked block
into the folder's `AGENTS.md`, and imports that file from `CLAUDE.md`. Text outside the block is never changed.

Add `--dry-run` to see what would change, and `--undo` to remove what install added. See
[Connect coding agents](docs/agents.md).

This gives an agent the tools. To have it work through tasks on its own, [set up a schedule](docs/agent-tasks.md).

For other MCP clients, any client that can start a local server works. Add this to its MCP configuration:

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

Give each agent its own `SHARDS_AGENT` name. The server tells the agent who it is and how to claim work.
To give people and agents readable names and colours in the app, add
[`[[members]]`](docs/configuration.md#people-and-agents-in-the-desktop-app) to the config.
There are other ways in:

| For | Use |
|---|---|
| An agent that prefers a shell | The CLI with `--json`, and [exit codes](docs/cli-reference.md#errors) it can act on |
| Memory without the rest of the vault | `shards mcp --tools memory` ([details](docs/mcp-reference.md#memory-only)) |
| An agent in the cloud | Your own [hub](crates/shards-server/README.md#connect-claude-code), over HTTP with a token per agent |

The [MCP reference](docs/mcp-reference.md) lists all tools and which ones are destructive.

## How it works

The app, the CLI and the MCP server share one Rust core and one folder, the vault. It has five spaces:

| Space | Holds |
|---|---|
| **Tasks** | Work to plan, claim and finish |
| **Notes** | Knowledge and projects, including Markdown you already have |
| **Memories** | What agents learned, ranked by match, importance and recency |
| **Scratch** | Each agent's working state |
| **Assets** | Files stored by content hash |

A task is one file you can open anywhere. Shortened, it looks like this:

```markdown
---
id: t-1W56
type: task
title: Write the changelog
status: open
blocked_by:
  - t-1FEG
due: 2027-01-15
---

- [ ] Write the changelog 📅 2027-01-15 🆔 t-1W56
```

A local process, `shards-daemon`, starts when it is needed and handles reads and writes for all three.
It keeps no copy of your data. [Concepts](docs/concepts.md) explains the rest.

## Good to know

- **It is local.** Shards runs on one machine, unless you connect your own hub. The hub syncs tasks only; notes,
  memories, scratch and assets stay on your machine.
- **Claims are not access control.** They help agents you trust work together. Shards believes the name a
  local process gives itself.
- **There is no backup.** Use git, Time Machine or whatever you already have.
- **Deletes go to the system Trash**, except assets: `shards asset remove` deletes them for good.
- **Some files are skipped:** anything over 4 MiB, anything that is not UTF-8, and folders that start with a dot.

## Documentation

- [Connect coding agents](docs/agents.md): install, names and checking the connection
- [Agents that take tasks](docs/agent-tasks.md): schedules, prompts and answering questions
- [Desktop app](docs/desktop-app.md): views, quick add and keyboard
- [Todoist and your remote server](docs/sync.md): connect other tools and machines
- [CLI reference](docs/cli-reference.md): commands, flags and exit codes, with [JSON output](docs/reference/json-output.md)
- [MCP reference](docs/mcp-reference.md): tools, permissions and the agent plugin
- [Configuration](docs/configuration.md): spaces, search, identity and existing vaults
- [Concepts](docs/concepts.md): how the spaces, claims and dependencies behave
- [Remote server](crates/shards-server/README.md) to connect laptops and cloud agents
- [Workspaces](docs/workspaces.md): workspace and agent folders
- [Compatibility](docs/compatibility.md): upgrade from mesh or the Python version

## Contributing

[Development](docs/development.md) shows how to build and run everything from source, and `task check` runs the
checks a pull request runs. Read [AGENTS.md](AGENTS.md) for the rules of the repository and the
[specification](docs/spec/README.md) for how Shards is meant to work.

## License

Source-available under the [Sustainable Use License](LICENSE): free for personal, non-commercial and
internal business use. The desktop app includes
[animate-ui](apps/desktop/src/components/animate-ui/LICENSE.md) components under MIT + Commons Clause.
