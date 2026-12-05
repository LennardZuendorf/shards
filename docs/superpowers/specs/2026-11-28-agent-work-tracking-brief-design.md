# Handover brief: agent work tracking with harness and deep links

Status: brief only. There is no design yet. Write the design next to this file (`2026-11-28-<topic>-design.md`) with the brainstorming skill, then the plan. Write no code before the user approves the plan.

## Goal (user, 2026-11-28)

"Better skills, local MCP and hooks to make sure that agents are more clearly prompted or forced to actually record which tasks they are working on right now, so I can oversee it all in shards. Optimally including a deep link (that would be great) and an indicator which harness is working on something (because I run Claude Desktop/Cowork, Claude Code, OpenCode, etc. all in parallel)."

Requirements:
1. Agents record the task they work on now, and they do it reliably. Prompting through skills is the minimum. Enforcement through MCP or hooks is preferred where the harness supports it.
2. Each active claim shows the harness, for example Claude Code, Claude Desktop/Cowork or OpenCode.
3. Each active claim gives a deep link back to the session, where the harness has one. This is a "nice to have, would be great".
4. The user oversees all of this in shards.

## Scope: GitHub issues on LennardZuendorf/shards

- #113 Support Shards MCP, skills and hooks across six agent hosts. This is the closest existing issue.
- #12 Validate native agent harness activation in real hosts.
- #110 Prove the shared human and agent kanban workflow. This issue covers the oversight view.

Read the bodies with `gh issue view <n> -R LennardZuendorf/shards`. Ask the user whether to link this work to #113 or open a new issue.

## Facts found in the chat session

- The repo folder and git remote are named `mesh`. The product and GitHub repo are named `shards`. The MCP server registers as `shards` and its tools are named `mesh_*`. The repo has `hooks/`, `plugins/` and `skills-lock.json` at the top level.
- The MCP server instructions already define a coordination protocol: check `claimed_by`, claim before work, release or finish after. The identity comes from `[core].agent` / `$MESH_AGENT`, which is `lennarddib` for every harness today. As a result, claims cannot show which harness or session holds them.
- Today `claimed_by` and `owner` are trusted strings that shards does not verify.
- The live vault is `/Users/lennarddib/Documents/brain`, with tasks at `Agents/tasks/{open,done}/t-*.md`. None of the 9 open tasks is claimed. The agents do not use claiming in practice.
- On 2026-11-28, `mesh_project` and `mesh_note_list` each took more than 120 s against this vault. Slow tools make agents skip the claim step, so include latency in the design.

## Questions to settle in the design (ask the user, do not guess)

1. Data model: new claim fields on the task (harness, session id, deep link, heartbeat), or a separate record per session.
2. Harness detection: an environment variable, client info from the MCP initialize handshake, or a hook-injected value.
3. Deep link format per harness. Claude Code and Claude Desktop/Cowork have session links. OpenCode and others may have none. Decide the fallback.
4. Enforcement per harness:
   - Skills: prompt only.
   - MCP: the claim requires a harness value.
   - Hooks: auto-claim, or block work when no claim exists. Some harnesses have no hooks.
5. Stale claims: what expires or releases a claim when a session dies (TTL or heartbeat).
6. The oversight view: which shards surface shows "who works on what now".

## Coordination with the other task

Task "shards todoist sync and obsidian task format (#114 #111)" (branch `villain/shards-todoist-sync-and-obsidian-task-format-114`) owns the task storage format. This task adds claim fields to that format. Agree the fields with that task's design before you change the schema, or keep the claim data in a separate record that does not depend on the format.

## Process rules (from the user's global AGENTS.md)

- This is a Big task: the spec comes first, then the plan, then the plan→impl approval gate, then TDD, then verification with real command output.
- Read `mesh/docs/spec/lessons.md` and `mesh/AGENTS.md` before you start.
- Commit only when the user asks.
