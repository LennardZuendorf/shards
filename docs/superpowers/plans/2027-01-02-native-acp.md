# Native ACP

**Spec:** [Native conversations](../specs/2027-01-02-native-acp-design.md)

### Task 1: Interactive execution
**Notes:** docs/spec/decisions/agent-execution.md, docs/spec/decisions/agent-runs.md

- [x] Extend src/acp.rs and crates/shards-host/src/agent_sessions.rs for a long-lived session with bounded per-turn I/O and incremental text. Add daemon-owned conversation manager, slot/expiry/cancellation tests and a two-prompt scripted peer. Run cargo test -p shards-host --lib and cargo test -p shards --lib acp.

### Task 2: Local controls
**Notes:** docs/spec/decisions/agent-execution.md, docs/spec/tech/architecture/tech-resident-core-compatibility.md, docs/spec/decisions/agent-workspaces.md

- [x] Connect daemon UDS-only admission to CoreClient, DesktopBridge and native picker/commands. Exercise a real daemon through the bridge, denied channels, stop, role and linkage checks. Check Tauri build.

### Task 3: Native chat
**Notes:** docs/spec/decisions/agent-experience.md, docs/spec/decisions/agent-runs.md

- [ ] Implement chat inside the desktop composer with linking, turn history, partial output, stop, re-entry and stale response guards. Cover UI with Vitest and build. Document and verify a local text-only adapter and setup.

**Approved:** 2027-01-02 "Approved, go ahead with the native control operations. I want actual ACP chat and agent execution inside Shards, not clipboard handoffs. Use vibe task and subagents, stack on #324 and keep fixing and re-reviewing until clean."
