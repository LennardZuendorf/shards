<div align="center">

<img src="docs/img/header.png" alt="shards: a task moving from open to claimed to done. Tasks for humans and agents, in Markdown you own." width="100%">

### The task manager you share with your agents

[![release](https://img.shields.io/github/v/release/LennardZuendorf/shards?include_prereleases&sort=semver)](https://github.com/LennardZuendorf/shards/releases)
[![CI](https://github.com/LennardZuendorf/shards/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/LennardZuendorf/shards/actions/workflows/ci.yml)
[![license: Sustainable Use](https://img.shields.io/badge/license-Sustainable%20Use-blue)](LICENSE)

[Install](#install) · [Quick start](#quick-start) · [Connect an agent](#connect-an-agent) · [Docs](#documentation)

</div>

You plan in a desktop app. Your agents pick up tasks from the CLI or over MCP. Everyone works on
the same folder of Markdown files, on your machine. There is no account and no database, and every
task, note and memory opens in the editor you already use.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/readme/project-dark.png">
  <img src="docs/screenshots/readme/project-light.png" alt="A project in the Shards desktop app, with a task that Claude Code has claimed open in the detail pane" width="100%">
</picture>

## Why Shards

- **One list for people and agents.** Every task has an owner who is accountable and a claimer who
  is working on it now. When two agents reach for the same task, one gets it and the other is told no.
- **Agents know what to do next.** Tasks can block each other. `shards task next --claim` hands an
  agent the next task that is ready, and finishing a task reports what it unblocked.
- **A task manager you would use anyway.** Due dates, deadlines, recurrence, subtasks, projects,
  labels and priorities, with list, table and board layouts, saved views and natural-language quick add.
- **Memory that outlives the session.** Agents keep memories and scratchpads beside your notes, where
  you can read, edit or delete them.
- **Your files stay yours.** Shards reads and writes plain Markdown with YAML frontmatter. Use it
  next to Obsidian, git or your sync client, and keep everything if you stop using it.

## Install

```bash
brew install LennardZuendorf/tap/shards-cli       # CLI and MCP server, macOS and Linux
brew install --cask LennardZuendorf/tap/shards    # desktop app, macOS 13.3+
```

On first launch, macOS asks you to [approve the app](docs/releases.md#first-mac-launch). The app then asks for a vault folder and your name, if you have not run `shards init`.

To build the CLI and MCP server from source, install Rust 1.94+ and run `./scripts/install.sh`.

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

Your IDs will differ. The vault is at `~/.shards/vault`, and each task is one file in it.

**Already have a vault?** `shards init --path ~/my-vault --obsidian` uses it as your notes and leaves
the existing files untouched. Read [Configuration](docs/configuration.md) first.

## Connect an agent

Run `shards install` to register Shards with Claude Code and Codex on this machine. It sets up every one it
finds on your PATH; in a terminal it lets you deselect some first:

```bash
shards install                    # Claude Code and Codex
shards install --agents claude    # one of them
```

To give a project the Shards instructions, run `shards install --local [folder]`. It writes a marked block
into the folder's `AGENTS.md`, and imports that file from `CLAUDE.md`. Text outside the block is never changed.

Add `--dry-run` to see what would change, and `--undo` to remove what install added. See the
[CLI reference](docs/cli-reference.md#shards-install).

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

The server tells the agent who it is and how to claim work. Agents that prefer a shell can use the CLI with
`--json`. See the [MCP reference](docs/mcp-reference.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/readme/agents-dark.png">
  <img src="docs/screenshots/readme/agents-light.png" alt="The Agents view: one agent needs input, and each agent shows its current tasks, memories and scratchpads" width="100%">
</picture>

## How it works

The app, the CLI and the MCP server share one Rust core and one folder, the vault. It has five spaces:

| Space | Holds |
|---|---|
| **Tasks** | Work to plan, claim and finish |
| **Notes** | Knowledge and projects, including Markdown you already have |
| **Memories** | What agents learned, ranked by match, importance and recency |
| **Scratch** | Each agent's working state |
| **Assets** | Files stored by content hash |

Keyword search works out of the box. To search by meaning, connect
[indexed](https://github.com/LennardZuendorf/indexed), a local semantic index
([setup](docs/configuration.md#search)).

## Good to know

- Shards is in public preview and runs on one machine. It does not sync between devices.
- Claims help agents you trust work together. They are not access control.
- Shards does not back up your vault. Use git, Time Machine or whatever you already have.

[Concepts](docs/concepts.md) explains how Shards treats your files.

## Documentation

- [CLI reference](docs/cli-reference.md): commands, flags, JSON output and exit codes
- [MCP reference](docs/mcp-reference.md): tools, permissions and the agent plugin
- [Configuration](docs/configuration.md): spaces, search, identity and existing vaults
- [Concepts](docs/concepts.md): how the spaces, claims and dependencies behave
- [Workspaces](docs/workspaces.md): one folder for notes, tasks and your agents
- [Development](docs/development.md): build and run everything from source

Contributing? Start with [AGENTS.md](AGENTS.md) and the [specification](docs/spec/README.md).

## License

Source-available under the [Sustainable Use License](LICENSE): free for personal, non-commercial and
internal business use. The desktop app includes
[animate-ui](apps/desktop/src/components/animate-ui/LICENSE.md) components under MIT + Commons Clause.
