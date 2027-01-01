---
type: concept
updated: 2027-01-01
---

# product-market: Positioning and differentiation

## Positioning and differentiation

**Positioning statement.** For people who run agents beside their own to-do list, Shards is the
shared task manager for you and your agents. It has Todoist-grade capture and planning, and
everything lives in plain Markdown you own. Agents claim work, report progress and keep their
memory and scratchpads in the same vault. Todoist and Linear lock your work in their cloud and
treat agents as visitors. Shards keeps the files yours and makes agents accountable co-workers.

**Long-term category (D2):** the multiplayer task manager for humans and agents.

**Public tagline, Now and Next:** "Todoist-grade tasks for you and your agents — on Markdown you
own." The word "multiplayer" enters public copy only at the Team launch, when verified
identities exist ([product-roadmap.md](../roadmap/README.md) § Principles and § Decision log).

**Taglines:** "Your tasks. Your agents. Your files." · "One vault. Many hands."

| # | Differentiator | Defensibility |
|---|---|---|
| 1 | Todoist-grade to-do UX on Markdown you own. Offline, with no account for solo use. | Medium-high. Incumbents will not move to files, and the Obsidian plugins run only inside Obsidian. |
| 2 | Tasks, memories, scratchpads and notes in one vault, so agents recall context next to the work | High. No competitor combines all four (research: market §2c, §4). |
| 3 | Accountable delegation: assignee plus delegate, session states, an actor on every write, and one "Waiting on me" queue of every agent question, error and task blocked on the operator, oldest first, answered inline (desktop-app R39). Tracked by KPI K22. | Medium. These are proven patterns, delivered local-first; no task app gives one cross-agent queue of what waits on the human. |
| 4 | Agents are free; seats are for humans only | Medium. It is a pricing stance that Kanbrio shares. |
| 5 | Three first-class surfaces over a shared vault daemon: desktop UI, CLI and MCP (local or hosted) | Medium. The atomic claim and derived readiness are already delivered. |
| 6 | Importers for Todoist and Obsidian Tasks | Medium. They lower the cost of switching. |

**What Shards does not compete on:**
- MCP access by itself (table stakes).
- Memory-recall benchmarks. The vendor numbers conflict: Mem0 reports 94.4 on LongMemEval, and an independent run measured ≈49 (research: market §4).
- General-purpose agent orchestration or coding sandboxes (Vibe Kanban, Devin).
  [Local delegation](../../decisions/agent-runs.md) stays tied to knowledge work in one workspace.
- Habit and focus tools.

Parent: [Section index](README.md).
