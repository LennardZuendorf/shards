# Shards MCP reference

The stdio MCP server, its tool table, and the local agent harness. Back to the
[README](../README.md).

---

```bash
shards mcp        # the stdio MCP server
shards-mcp        # the same server, as its own binary (what the plugin bundle wires up)
```

JSON-RPC 2.0 over stdio, newline-delimited, protocol `2025-06-18`. On connect the server sends an
`instructions` block built from your live config — your resolved identity, the valid-owner
roster, the vault path, the current search mode and which-space-wins guidance — so a client is
oriented before making any tool call, with no separate skill required. A config that fails to
load is never fatal: tools then fail per call with a structured `config_missing` error.

**43 tools**, each carrying explicit `readOnlyHint` / `idempotentHint` / `destructiveHint`
annotations (RO = read-only, IDEM = idempotent):

| Family | Tools |
|---|---|
| notes | `shards_note_get` (RO), `shards_note_list` (RO), `shards_note_new`, `shards_note_append`, `shards_note_update` (IDEM), `shards_note_adopt` (IDEM), `shards_note_claim`, `shards_note_release` (IDEM) |
| tasks | `shards_task_get` (RO), `shards_task_list` (RO), `shards_task_new`, `shards_task_append`, `shards_task_claim` (IDEM), `shards_task_release` (IDEM), `shards_task_finish`, `shards_task_update` (IDEM), **`shards_task_cancel` (DESTRUCTIVE)**, `shards_task_block` (IDEM), `shards_task_unblock` (IDEM), `shards_task_next` |
| memories | `shards_memory_new`, `shards_memory_append`, `shards_memory_update` (IDEM), `shards_memory_supersede` (IDEM), **`shards_memory_forget` (DESTRUCTIVE)**, `shards_memory_get` (RO), `shards_memory_list` (RO), `shards_memory_recall` (RO) |
| scratch | `shards_scratch_set` (IDEM), `shards_scratch_append`, `shards_scratch_get` (RO), `shards_scratch_list` (RO) |
| assets | `shards_asset_get` (RO), `shards_asset_list` (RO), `shards_asset_attach` (IDEM) |
| search + lenses | `shards_search` (RO), `shards_health` (RO), `shards_recent_activity` (RO), `shards_build_context` (RO), `shards_graph` (RO), `shards_project` (RO), `shards_session_start` (RO) |
| guide | `shards_guide` (RO): the claim protocol and playbook, served from the shipped skills; local only, not exposed remotely |

`shards_task_finish` carries no `idempotentHint`: a recurring finish advances the series, so a
repeat is not a no-op.

Memory is the one space an agent curates rather than only appends to: `shards_memory_supersede`
retires a belief in favour of the memory that replaces it, and `shards_memory_forget` deletes one
outright. Both are the `destructiveHint` set together with `shards_task_cancel` — cancelling a task
and forgetting a memory are the only two writes nothing can undo. **Not exposed over MCP:**
`note delete`, `task delete`, `scratch clear`, `asset remove`, `asset add` (it reads an arbitrary
filesystem path — a human act), `asset gc`, and all admin (`init`, `status`, `reindex`, `watch`,
`dashboard`, `config`, `completions`, `daemon`). No registered tool name contains `delete`,
`daemon`, `reindex` or `status`. Failures
cross as the same structured envelope the CLI emits under `--json`, never a stack trace.

A client may mount a subset instead of the whole table: `shards mcp --tools memory` (or
`SHARDS_MCP_TOOLS=memory` for the `shards-mcp` shim) lists and accepts only the eight memory tools,
so a cloud session can be given a memory without being given the vault.

Register the server by hand with any MCP-capable client:

```json
{
  "mcpServers": {
    "shards": {
      "command": "shards-mcp"
    }
  }
}
```

## Local agent harness (source verified)

The candidate harness packages Shards MCP with two shared skills: `using-shards`
requires task intake, verified claims, progress and checkpoints in operator-enrolled
projects; `shards` supplies the vault-coherence playbook. Command hooks add startup
context and tested lifecycle guards. They add no core verb, task field or daemon.
Standalone MCP use in an unenrolled project retains its existing behavior.

**Activation is pending.** Candidate hooks have not been installed, trusted or run
inside the real hosts. Disposable probes observed hook primitives and packaged
read-only MCP calls with a deterministic localhost model on Claude Code `2.1.314`
and app-bundled Codex `0.165.0-alpha.1.2` on macOS. These are exact tested pins,
not minimum versions. Other versions, native desktop conversation wiring and
uncovered tool paths need separate verification. See the
[capability report](research/local-agent-harness/2026-10-30-local-agent-harness-capabilities.md)
and [package-loading evidence](research/local-agent-harness/2026-10-30-package-loading.md).

Installed hooks run the packaged Rust `shards-harness` executable. They require
an initialized Shards configuration with a valid acting identity, but require
neither Python nor Node. The local MCP adapter connects to the vault’s daemon. The plugin ships a matching daemon beside the harness. Each native package targets a specific operating system and
CPU architecture; use a package built for the destination machine.

Package development uses the existing Rust toolchain and Node `24.15.0` for the
TypeScript builder and tests. It adds no third-party dependency.

Build separate host artifacts from the repository root. Each output directory must
be absent, with an existing parent. The output directory itself is the plugin:

```bash
cargo build --release --locked -p shards -p shards-host --bin shards-harness --bin shards-daemon
node scripts/package-agent-plugin.ts --host claude --binary target/release/shards-harness --output /absolute/absent-claude-directory
node scripts/package-agent-plugin.ts --host codex --binary target/release/shards-harness --output /absolute/absent-codex-directory
```

`--source /absolute/plugin-source` optionally selects another `plugins/shards`
source tree. Packaging creates files only; it neither installs nor trusts hooks.
Claude uses `.claude-plugin/plugin.json`, `.mcp.json` and `hooks/hooks.json`.
The tested Codex parser requires the legacy `.codex-plugin/plugin.json`, with
`hooks: "./hooks/codex.json"`, `mcpServers: "./mcp.json"` and
`skills: "./skills/"`. Its artifact deliberately has no root `plugin.json`:
the portable root manifest's hook preview was silent on the tested build.
Both artifacts use the release-managed Shards package version and share the native
executable and skills. `native-target.json` records the verified executable target
and SHA256 digest; the packaged binary has executable mode `0755`.

After the owner approves activation, load the relevant artifact through that host's
normal local-plugin flow, review the six hook commands and grant normal host hook
trust. Confirm both skills and the Shards MCP connection before enrolling a
project. Installation, trust, enrollment and an observed lifecycle run are separate
checks. Do not edit installed plugin caches. The
[activation checklist](spec/flows/delivery/plan-feature-sequence-2.md#local-harness-activation-follow-up)
keeps these checks open until each host has run the candidate.

Enrollment is an explicit `.shards-harness.json` at the requested project root:

```json
{
  "version": 1,
  "enabled": true,
  "config_path": "/absolute/path/to/shards-config.toml"
}
```

Use an absolute config path. A missing profile leaves the project unenrolled;
`enabled: false` disables participation. Malformed profiles block work with a
repair message. The nearest profile applies within the repository boundary.
Launch the host with the existing `SHARDS_CONFIG_PATH` set to that same config,
then reconnect MCP. The guard compares the inherited effective core, spaces and
sandbox with the enrolled config and refuses a mismatch, so MCP and hooks cannot
silently use different vaults.

Before supported work tools run, the agent must verify its claim and append a start
record. Shards orientation, skill loading, clarification and bounded connection
repair remain possible before binding. A shell command does not bypass the guard
merely because it contains `shards`. The skills allow the observed safe MCP
namespace aliases; their `allowed-tools` list the 41 non-destructive tools, with
`shards_task_cancel` and `shards_memory_forget` withheld so they always ask first.
A passing guard returns `{}` and leaves the host's native approval policy in force.

After work, the agent records evidence and the next actor before yielding. Hooks
permit at most one stop continuation and never automatically finish, cancel or
release a task. Runtime receipts live under
`${XDG_RUNTIME_DIR:-$HOME/.local/state}/shards/harness`, outside the vault.
Verified retirement permits a next task, resume or handoff and rejects late
callbacks from an earlier binding generation. If another surface finishes or cancels
the task, further work and generic progress appends stay blocked. Only a complete
`State: handoff` checkpoint with `Changed`, `Checked`, `Remaining` and `Next` fields
can reconcile that terminal observation. The guard verifies the actual new append
through the canonical reader and retires local binding ownership, so the session
can bind its next task. This records an observation; it neither invents a successful
finish/cancel call nor changes the task lifecycle.

Ordinary work stops before receipt capacity is exhausted. Append a current
checkpoint, then release/finish or record the terminal handoff to retire the binding
before taking the next task. Existing full receipts retain two lifecycle recovery
slots. Each new generation starts a bounded active reference set; retired snapshots
and original call reservations remain on disk to reject older replays. Runtime
storage therefore grows with retired generations; do not delete markers to reclaim
ownership. Unknown foreign sessions still require explicit host-state evidence.

If recording fails, keep the task unfinished, diagnose the CLI/config/MCP connection
and reconnect. Do not blindly retry an uncertain mutation or remove another
session's binding. A denial can emit a request ID for a one-use operator exception.
The operator runs this command outside participating agent tools:

```bash
/absolute/plugin-directory/bin/shards-harness --operator-exception REQUEST_ID --reason 'specific approved reason'
```

Keep the denied native question/turn active while the operator grants the request.
The grant applies once to the exact project/config, host, session, delegate, turn,
tool name and input digest. A different turn does not inherit it. The grant keeps
native host approvals and remains a local cooperation convention, not authenticated
operator identity. Agents must not self-grant. Literal searches such as
`rg -- '--operator-exception' README.md` follow the ordinary binding and native
permission checks; they do not invoke the grant command.

Coverage remains bounded by host hook delivery. Hosted or specialized tools may
skip hooks, and `write_stdin` does not repeat PreToolUse for a running process.
PostToolUse cannot undo effects. Tested guard logic and a loaded package do not
establish live enforcement. The
[persistent technical contract](spec/tech/surfaces/tech-surfaces-local-agent-harness-1.md#local-agent-harness)
records the lifecycle and local-trust boundary. The
[verification report](research/local-agent-harness/2026-10-31-native-agent-harness-verification.md)
records observed checks and their limits.

---
