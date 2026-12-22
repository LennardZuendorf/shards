---
updated: 2026-12-11
---

# Agent setup and task handoff

A person using Shards Desktop can set up a local Claude Code or Codex session, assign a task to its Shards identity, and see when the session picks it up. Work starts when the person asks the agent in its own app. Scheduling, notifications, session launch from Shards, and hosted AI sessions are outside this release.

## Assignment

Assignment saves the selected identity as the task owner in the current vault. Open, unclaimed tasks appear in that identity’s queue. A claim records who is working on the task and, when available, which session holds it. Assignment can succeed before setup.

After assignment, show “Assigned to Triage in this vault. Open your AI app to start.” Offer **Copy handoff** for this task and **Set up agent** for its assignee. The agent’s detail page offers **Copy queue instructions** and shows queued and claimed work.

## Set up an agent

1. Put **Set up an agent** on the Agents page, including its empty state. Let the person add a local agent identity or select an existing one. Show its name, exact ID, and vault. A new identity can receive assignments before its first activity. Use the existing member configuration and allowed identity list.
2. Let the person choose Claude Code or Codex. Show the supported platform and host version, where to run the install command, and what to open afterward.
3. Generate copyable instructions that pin the absolute `SHARDS_CONFIG_PATH` for the current vault and set `SHARDS_AGENT` to the selected ID. MCP and any enrolled project hooks must resolve the same effective vault and actor even if the host launches MCP from a plugin cache or inherits a different default identity.
4. Explain how to start a fresh session or reload the plugin. For guarded use, explain hook trust and enrollment as distinct actions and enroll only the selected project. Basic pickup through MCP and the skills works in an unenrolled project.
5. Offer **Verify setup**. Let the person choose an open, unclaimed task assigned to this identity or explicitly create a uniquely identifiable test task. Have the receiving session find it through its own read-only queue query. A retry can reuse the same task.

### Install flows

Initial acceptance covers local Claude Code and Codex desktop on macOS, with Apple Silicon as the first verified target. List Intel or other combinations when they pass the same checks. Basic MCP and skills pickup is the launch requirement. Show guarded setup only for combinations that also pass hook trust and enrollment checks.

Distribute the existing Shards plugin with the matching native executable, Shards MCP, and both skills, `shards` and `using-shards`.

| Host | Flow |
| --- | --- |
| Claude Code | Copy the shell command to install Shards from the release marketplace at the displayed scope. Start a fresh Claude Code session or reload plugins. For guarded use, complete the host’s trust steps and enroll the chosen project. |
| Codex | Copy the shell command to add the Shards release marketplace. Open Plugins in Codex, choose the marketplace, and install Shards. Start a fresh local session with the selected context. For guarded use, review and trust the hooks in Codex and enroll the chosen project. |

Expected command forms are `claude plugin install shards --marketplace <verified-source>` and `codex plugin marketplace add <verified-source>`. Show runnable commands only once the host, platform, and release source pass the clean-install test. Until then, show that plugin setup is unavailable for that combination. The Homebrew CLI/MCP install is a separate route. [Claude Code installation](https://code.claude.com/docs/en/plugins/install) · [Codex packaging and installation](https://developers.openai.com/plugins/build/plugins)

## Handoff and discovery

Generate pasteable text scoped to the selected vault and identity. Include the stable ID for a single task. Copying produces text without a task write.

**Copy handoff**

> Use Shards in this project as `triage`. Find task `t-1234` in my Shards queue and confirm its owner is `triage`. If it’s ready, claim it for this session before starting. Report the claim result and the actual session ID if the host provides it. If it’s blocked, assigned to someone else, or held by another session, tell me what you found.

**Copy queue instructions**

> Use Shards in this project as `triage`. Show my unfinished assignments and active claims. Resume work this session already holds. Otherwise, when I ask you to start, pick my next ready assignment and claim it for this session. Tell me if the queue is empty or what is blocking pickup.

Use the existing Shards queue and strict claim operations. List unfinished work with `shards_task_list`, `mine: true`, and `status: "open,claimed"`. For fresh pickup, require a ready task owned by the configured identity. Use the host’s actual session information when available. Confirm the claim before starting, then follow the existing progress and completion guidance. Leave another session’s claim alone and report it. Blocked and resting tasks can appear in the queue while ready work is empty.

## Verification

Offer a **Copy verification prompt** that asks the receiving session to identify the expected task via its own Shards MCP queue query, report the exact ID and owner it found, and leave the task untouched. The initial workflow uses the operator’s confirmation in Desktop after they compare the host result with the displayed task ID and owner. No host callback or background telemetry is required.

- **Setup verified** records the operator’s confirmation for the selected host, vault, and agent ID. A context change clears that confirmation. A task lookup outside the receiving session’s queue is insufficient.
- Desktop shows **Claimed** when the vault records a claim on that task. Session-specific pickup requires a persisted claim by the selected agent and a match with the session ID observed in the receiving host. The handoff asks the agent to report the claim result and actual session ID when available, so the operator can compare them with the stored claim details. If the ID is unavailable, show the recorded actor claim and leave session pickup unverified.
- Explain whether MCP is unavailable, the vault or identity differs, or the connected queue is empty when there is enough evidence. If the result is ambiguous, show the expected vault, identity, and task and give the person a way to retry. During pickup, explain when a task was reassigned, blocked, or already held.

## Release acceptance

- For each supported host and platform, start with a clean local host profile. Follow exactly the command and app steps shown in Shards. Confirm both skills and MCP are available in a fresh session. For any documented guarded setup, also check trust and project enrollment.
- Assign a fresh test task in Desktop and see it queued under the intended identity. Put a higher-priority task under another identity and a blocked task under the intended identity. Confirm the receiving session finds the expected task and selects it as its next ready assignment.
- Paste the displayed handoff in that session. Confirm the agent claims the exact test task via MCP, verify the stored owner, claimant and session, and observe Desktop show the task as claimed. Repeat against a task already held by another session and confirm that claim stays intact.
- Try setup with MCP disabled, a different vault, and a different actor. Each attempt stays unverified. Confirm a working connection can show an empty queue after the available work is completed or removed.
- Record the host version, OS and architecture, Shards release and artifact, task ID, and observed queue and claim results. Gate support claims on the combinations that pass.

## Approaches

Guided setup and user-initiated pickup is the agreed first release. It uses the existing vault, claims and plugin, and lets the user verify the round trip. Documentation alone would cover installation but leave verification and handoff outside the assignment flow. A dispatch integration would provide a direct start action and require a separate contract for launching, targeting and observing sessions.

## Existing contracts

- [Shards MCP and local agent harness](../../mcp-reference.md#local-agent-harness-source-verified)
- [Local harness activation follow-up](../../spec/flows/delivery/plan-feature-sequence-2.md#local-harness-activation-follow-up)
- [Session-aware task claims](2026-11-29-agent-work-tracking-design.md)
