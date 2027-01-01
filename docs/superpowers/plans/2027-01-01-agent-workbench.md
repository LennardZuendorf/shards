# Agent workbench implementation

**Spec:** [Agent workbench foundations](../specs/2027-01-01-agent-workbench-design.md)

### Task 1: Inspect an identity

**Notes:** docs/spec/decisions/agent-workspaces.md, docs/spec/tech/architecture/tech-resident-core-compatibility.md

- [x] Add failing tests in tests/agent_cli.rs for absolute sibling roots, isolation, symlinks, duplicate names, stable ownership and unchanged quiet output. Implement sorted relative SKILL.md manifest paths under skills, .agents/skills and .claude/skills (one folder per skill) in src/domain/agents.rs and expose them in src/cli/agent.rs as skills and text lines. Verify with cargo test -p shards --test agent_cli.

### Task 2: Show effective agent storage

**Notes:** docs/spec/decisions/agent-workspaces.md, docs/spec/decisions/agent-experience.md, docs/spec/tech/architecture/tech-resident-core-compatibility.md

- [ ] In crates/shards-host/src/tools.rs extend host_status with agents_dir as resolved string or null. Test in crates/shards-host/tests/host_tools.rs via cargo test -p shards-host --test host_tools. In apps/desktop/src/views/settings/SettingsView.tsx show the path with copy support, disabled for null, unreported for older hosts. Test these cases using pnpm -C apps/desktop test --run src/views/settings. Update docs/workspaces.md with sibling paths and skill discovery.

### Task 3: Exercise ACP without a launch surface

**Notes:** docs/spec/decisions/agent-execution.md, docs/spec/decisions/agent-runs.md

- [ ] Implement src/acp.rs exported by src/lib.rs. Test first with a scripted duplex peer. Use synchronous generic buffered input and output and an event callback for one session. Match response IDs, reject invalid protocol/version and oversized or truncated frames, cancel permission requests, reject unsupported callbacks, filter unrelated sessions and reasoning, return stop reason. No process spawning or arbitrary tool access. Run cargo test -p shards --lib acp and cargo fmt --all --check.

Use the [ACP transport](https://agentclientprotocol.com/protocol/transports) and [prompt turn](https://agentclientprotocol.com/protocol/prompt-turn) contracts. Exchange newline-delimited UTF-8 JSON-RPC 2.0 objects up to 1 MiB per frame. Use distinct numeric request IDs in order, require protocolVersion 1 and a nonempty sessionId, stream agent_message_chunk text until a matching prompt result with stopReason. Return outcome {outcome: "cancelled"} inside the permission result. Answer unknown requests with -32601. Ignore unknown notifications and propagate peer errors without raw payloads.

**Approved:** 2027-01-01 "Get going already on implementing of the code parts, stacked on the strategy and using subagents." Implementation only.
