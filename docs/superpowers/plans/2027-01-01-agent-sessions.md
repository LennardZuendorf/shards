# Agent sessions

**Spec:** [Prepare agent sessions](../specs/2027-01-01-agent-sessions-design.md)

### Task 1: Supervise local ACP children

**Notes:** docs/spec/decisions/agent-execution.md, docs/spec/decisions/agent-runs.md, docs/spec/tech/architecture/tech-resident-core-design.md

- [x] In crates/shards-host/src/agent_sessions.rs and lib.rs implement a typed Rust-only supervisor over shards::acp::run_turn. Test real peers, pinned cwd and executable replacement, deadlines, cancellation, output limits, two slots, identity exclusion and cleanup with cargo test -p shards-host --lib agent_sessions.

Bound accumulated text to 1 MiB and elapsed time to 15 minutes or a shorter caller limit. Reap the process group on every path including blocked stdin and descendant-held stdout. Register no wire operations.

### Task 2: Inspect identities

**Notes:** docs/spec/decisions/agent-workspaces.md, docs/spec/tech/architecture/tech-resident-core-compatibility.md

- [x] In crates/shards-host/src/tools.rs and tests/host_tools.rs expose optional host_status.agent_roles as sorted {name, skills} records from existing domain discovery. No manifest contents. Test disabled and sibling roots with cargo test -p shards-host --test host_tools.

Return an empty list when disabled. Old hosts omit the field. Test sorted roles across multiple skill roots with paths only.

### Task 3: Compose handoffs

**Notes:** docs/spec/decisions/agent-experience.md, docs/spec/decisions/agent-workspaces.md, docs/spec/tech/design-system/design-tokens.md

- [x] Add a desktop composer under apps/desktop/src, using AppShell toolbar, command palette, Mod+J and task and Agents entries. Use host status, optional role references and removable task context. Test isolated drafts, exact clipboard payload and old host fallback with Vitest. Document boundaries and workflow in README and docs/workspaces.md.

Use HostStatus in apps/desktop/src/lib/types.ts. Combine agents_dir and role name for the environment. Offer Ask, Research and Review, explicit skill paths and exact preview. Key drafts by vault and identity. Use a temporary Base UI sheet with focus restoration over the existing Details pane so TaskDetail stays mounted. Wire AppShell, CommandPalette, TaskDetail and AgentsView.

**Approved:** 2027-01-01 "Once all review comments are addressed, get going on the next vibe task using subagents and in a new PR, wrapping up our agent workspaces and ACP agent work." Implementation and PR on existing surfaces.
