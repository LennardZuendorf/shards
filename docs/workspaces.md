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
shards agent new triage     # creates triage in the configured agent root, overwrites nothing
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

Set the sibling agent root with this command.

```bash
shards config set agents.dir ~/agents
```

You can also set `[agents].dir` to a path relative to the workspace. Set it to `false` to disable agent folder discovery and creation. Settings > Vault > Agents folder shows the effective path.

A vault linked to a hub sends agent names when you run `shards sync setup`. Run it again after you add
an agent.

## Chat in the desktop app

Open **Chat** from the toolbar, command menu, Agents, or with Cmd/Ctrl+J. Choose **Ask**,
**Research**, or **Review**, then select Shards Assistant or a discovered role. Choose **Link
adapter**, pick the local ACP executable, and review the recipient and path in the native
dialog before choosing **Trust and Link**. Linking records your choice. **Send** starts the
adapter on your first message. Replies stream in the sheet, and follow-ups use the same session.

Use **Ask about task** to include the task ID, title and up to 1,200 characters of its
saved description. You can remove the excerpt before sending or copying. If you change
recipients in the sheet, use **Add task context** to include the same excerpt for the new recipient.
Draft messages, modes and skill selections stay separate by workspace binding and recipient
until the app reloads. Open a task explicitly when you want to attach its excerpt again.

The first prompt includes the role's instructions, if you selected a role. You can select
skill references by relative path. Chat sends the selected paths as text. Chat has no Shards
task tools, claim actions, MCP servers, or filesystem callbacks.

Link only an adapter you trust and have verified disables inherited tools and MCP servers.
The adapter runs as your OS user and can use the files, credentials, and network available to
that account. It can send prompts, task excerpts, and supplied instructions to its model provider.
Process supervision provides no sandbox.

Shards snapshots the selected executable. Choose a standalone adapter of at most 128 MiB
that works outside its installation directory, without command-line arguments. Shards clears
the inherited environment and supplies a private `HOME` and `PATH=/usr/bin:/bin`. The working
directory is the selected role's folder or, for Shards Assistant, the private home. On macOS,
Shards refuses to link an executable with quarantine metadata or when it cannot check that metadata.

Shards allows up to two concurrent adapter processes, one per identity, with up to 128
turns per conversation and 15 minutes per turn. **Stop** ends the session. A session also
ends after five idle minutes, if the adapter fails, or if the desktop loses its connection
to the selected workspace. Use **Stop** to clear a remaining link, then link again to start
fresh. If the sheet offers **Check session**, use it to recover the current turn after an
interrupted request. The conversation stays in memory while the app is open.

### Try the local Ollama adapter

Install [Ollama](https://ollama.com/download) and start its local server. If it is already
running on its default address, use that instance. To start it from a terminal, run
`OLLAMA_HOST=127.0.0.1:11434 ollama serve` and leave it running.

In another terminal, pull the model and build the example from the root of the Shards checkout.

```bash
ollama pull llama3.2:3b
cargo build --example ollama_acp
```

In **Chat**, link the executable at `target/debug/examples/ollama_acp`. It sends text and
in-memory conversation history directly to the Ollama chat endpoint at
`http://127.0.0.1:11434/api/chat` using `llama3.2:3b`. The example uses no proxies, redirects,
tools or MCP servers. If inference fails, check that Ollama is running and the model is
installed. [Example source](../examples/ollama_acp.rs)

## Prepare a handoff

The browser preview and desktop hosts without native chat offer **Prepare handoff** from the
toolbar, command menu, Agents, or Cmd/Ctrl+J. Choose a mode and recipient, then expand
**Clipboard preview** to inspect the exact text. **Copy handoff** writes that text to the
clipboard for you to paste into an external session.

## Work and personal

Keep company and personal material in two workspaces with separate config files. Configure a different agent root in each file to keep their agent identities separate. Configurations that point to the same agent root share those identities.

```bash
shards --config ~/.shards/work.toml init --path ~/work-brain
shards --config ~/.shards/work.toml config set agents.dir ~/work-agents
SHARDS_CONFIG_PATH=~/.shards/work.toml shards agent new triage
```

Set `SHARDS_CONFIG_PATH` for every agent that belongs to the work workspace.
