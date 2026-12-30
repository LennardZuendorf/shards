# MCP reference

The Shards MCP server gives agents typed tools for the whole vault. It runs on your machine over stdio and
works with any MCP client that can start a local server. For agents in the cloud, a
[hub](../crates/shards-server/README.md#connect-claude-code) serves MCP over HTTP with [scoped keys](sync.md#extend-a-trusted-link). Back to the [README](../README.md).

## Connect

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

`SHARDS_AGENT` is the name the agent works under. Give each agent its own. `shards mcp` starts the same server. Per-host setup is in
[Connect coding agents](agents.md).

When a client connects, the server tells the agent its name, the vault path, which search is active and how
to claim work. If the config is missing or broken, the server still starts and each tool call explains the
problem.

### Choose a profile

Use `shards mcp --tools agent` for local work or set `SHARDS_MCP_TOOLS=agent` for
`shards-mcp`. On the hub, issue a key with `shards sync token create worker --profile agent`.
Reconnect after switching keys or profiles. A key can only expose operations granted by the
operator. Space permissions and the profile both apply. Local profiles help select tools and
do not isolate an agent that also has shell access.

| Profile | Maximum tools | Use |
|---|---:|---|
| `all` (default) | 43 | Original tool names |
| `memory` | 8 | Original memory tools |
| `compact` | 25 | Full operation set under grouped names |
| `agent` | 13 | Task workflow, recall, memory creation and append, scratch get and set |
| `tasks` | 10 | Task work and task-scoped context |
| `knowledge` | 9 | Notes, projects and assets |
| `readonly` | 11 | Reads including a non-claiming next preview when permitted |
| `memory_compact` | 5 | Grouped memory tools |

Grouped tools take an explicit `op`. Choose a branch from the current `tools/list` schema.
For example, use `shards_task_query` with `{"op":"list"}` or `{"op":"get","id":"t-example"}`.
Use `shards_task_update` with `{"op":"patch","task_id":"t-example","priority":"high"}`
or `{"op":"finish","task_id":"t-example","outcome":"Tests passed"}`. Preview with
`shards_task_query` and `{"op":"next"}`. Reserve work with `shards_task_assignment`
and `{"op":"claim_next"}`. Verify the returned holder. The owner is accountable for the task
and may differ from the agent doing the work.

Compact clients can discover Markdown templates such as `shards://task/{id}`,
`shards://memory/{id}` and `shards://note/{id}` when the corresponding get branch is available.
The guide uses `shards://guide`. The pickup and resume prompts describe the claim workflow.
Fetching a prompt changes no records. Tool-only clients can use the same query and context operations.

### Memory only

To give an agent memory without access to the rest of the vault, offer it only the eight memory tools:

```bash
shards mcp --tools memory           # or set SHARDS_MCP_TOOLS=memory for shards-mcp
```

## Tools

There are 43 tools. Each tells the client whether it only reads, is safe to repeat, or is destructive, so the client can decide
when to ask you.

| Area | Read | Write |
|---|---|---|
| Tasks | `shards_task_get` `shards_task_list` | `shards_task_new` `shards_task_next` `shards_task_claim`* `shards_task_append` `shards_task_update`* `shards_task_release`* `shards_task_finish` `shards_task_block`* `shards_task_unblock`* **`shards_task_cancel`** |
| Notes | `shards_note_get` `shards_note_list` | `shards_note_new` `shards_note_append` `shards_note_update`* `shards_note_adopt`* `shards_note_claim` `shards_note_release`* |
| Memories | `shards_memory_get` `shards_memory_list` `shards_memory_recall` | `shards_memory_new` `shards_memory_append` `shards_memory_update`* `shards_memory_supersede`* **`shards_memory_forget`** |
| Scratch | `shards_scratch_get` `shards_scratch_list` | `shards_scratch_set`* `shards_scratch_append` |
| Assets | `shards_asset_get` `shards_asset_list` | `shards_asset_attach`* |
| Overview | `shards_search` `shards_health` `shards_recent_activity` `shards_build_context` `shards_graph` `shards_project` `shards_session_start` `shards_guide` | |

\* Safe to repeat with the same input. **Bold** tools are marked destructive.

- `shards_task_next` with `claim: true` finds a ready task and claims it. Pass `mine: true` to take only
  tasks assigned to this agent. It picks by priority first, where the CLI's `task next` picks by due date.
- Nothing here starts an agent. See [Agents that take tasks](agent-tasks.md).
- `shards_task_finish` is not safe to repeat for a recurring task, because each call moves it to the next
  date. Pass the due date you saw as `expected_due` to prevent a double finish.
- `shards_guide` explains how to claim and hand over work.

Some actions are left to people: deleting notes, tasks or assets, clearing scratch, importing a file as an
asset, and administration. Use the CLI or the app for those.

A failed call returns the same error fields as the [CLI](cli-reference.md#errors). If it says
`outcome_unknown`, the write may have happened. Read the item before you try again.

<a id="local-agent-harness-source-verified"></a>

## Local agent harness

> [!WARNING]
> **Not ready for general use.** The plugin's tests pass, but no run from installation to finished task in a
> real Claude Code or Codex session is recorded. Plain MCP, as above, works without it.

The harness is the guarded build of the Claude Code and Codex plugin. It adds a set of hooks and bundles its own
binaries alongside the MCP server and two skills. The public build, which `shards install` registers, starts
`shards-mcp` from PATH and has no hooks. In projects you enroll, the hooks stop an agent from working until it
has claimed a task and noted what it plans to do. They ask it to record progress before it stops. They never finish, cancel or release a
task for it.

The hooks see only what the host passes to them, and hosted or specialised tools may skip them. Treat the
harness as a guard rail, not a security boundary.

### Build it

Each build is for one operating system and processor. You need Rust and Node 24.15.0 to build it, but not to
run it. The hook definitions live in `plugins/shards/guard/` (`hooks.json` for Claude Code, `codex.json` for
Codex), and the packager copies them into the output's `hooks/` folder. The output folder must not exist yet:

```bash
cargo build --release --locked -p shards -p shards-host --bin shards-harness --bin shards-daemon
node scripts/package-agent-plugin.ts --host claude --binary target/release/shards-harness --output /absolute/path/claude-plugin
node scripts/package-agent-plugin.ts --host codex --binary target/release/shards-harness --output /absolute/path/codex-plugin
```

Then load the folder as a local plugin in the host. Review its hooks before you trust them, and check that
both skills and the MCP server appear.

### Enroll a project

Add `.shards-harness.json` to the project's root:

```json
{
  "version": 1,
  "enabled": true,
  "config_path": "/absolute/path/to/config.toml"
}
```

Start the host with `SHARDS_CONFIG_PATH` set to the same file. If the two point to different vaults, the
hooks block work. Projects without this file are not affected. Set `enabled` to `false` to opt out.

### When work is blocked

- **No claim yet:** claim a task and append a short start note.
- **Task finished or cancelled elsewhere:** append a note with `State: handoff` and the fields `Changed`,
  `Checked`, `Remaining` and `Next`. The agent can then claim another task.
- **Connection problem:** fix the connection and leave the task unfinished. Do not repeat a write that may
  have worked.

You can allow one blocked call. The denial shows a request ID. While the agent's turn is still open, run this
yourself in another terminal:

```bash
/absolute/path/claude-plugin/bin/shards-harness --operator-exception REQUEST_ID --reason 'why this is fine'
```

It covers that exact call once. Agents must not approve their own exceptions.

The harness keeps its records in `$XDG_RUNTIME_DIR/shards/harness`, or `~/.local/state/shards/harness`. Do not
delete them to free a task. Another session may still depend on them.

The [technical contract](spec/tech/surfaces/tech-surfaces-local-agent-harness-1.md#local-agent-harness),
[activation checklist](spec/flows/delivery/plan-feature-sequence-2.md#local-harness-activation-follow-up) and
[test evidence](research/local-agent-harness/2026-10-31-native-agent-harness-verification.md) have the
details.
