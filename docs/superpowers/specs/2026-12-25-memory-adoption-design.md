---
updated: 2026-12-25
---

# Memory adoption: evals, `shards:memory`, separation, then hub sync

Status: proposed 2026-12-25. Awaiting the owner's approval. Checked against `main` at `98f7a44`
and the unmerged `claude/agent-onboarding` at `9ec2fc5` ("onboarding" below; it is under review and may change).

## Context

- **Serves:** one shared task manager and memory for people and agents. Agents have the memory tools and
  rarely use them. Roadmap item 16c `memory-adoption` (on the unmerged branch `focused-planck-5yblzg`).
- **Constrained-by:** `AGENTS.md` §0 (spec first; a new verb needs sign-off) and §3 (Rust for product
  behaviour, TypeScript for tooling), [which space wins](../../spec/flows/cli/product-cli-which-space-wins.md),
  [global flags](../../spec/flows/cli/product-cli-global-flags.md),
  [hub design](2026-12-22-shards-hub-design.md), `tests/bundle.rs`, and the agent-onboarding design
  (branch `claude/agent-onboarding`, `docs/superpowers/specs/2026-12-25-agent-onboarding-design.md`).

## Decided by the owner

- Order: evals and baseline, then instruction and skill text scored against it, then separation between
  agents, then hub sync.
- Memory holds lasting knowledge only: preferences, corrections, decisions and why, and how-tos learned the
  hard way. Saving routine work is a failure. A work journal may come later; it is not memory.
- A clear `shards:memory` skill, clear MCP and CLI shapes, and skills laid out like vibe's: a small root that
  routes to one capability skill. An agent that thinks about adding a memory must know to use `shards:memory`.

## Decisions that need your yes

The rest of this document is a recommendation until you approve these.

1. **Settled: memory needs no adoption.** The onboarding design records your decision, and its instructions,
   block and both skills already say it. Tasks elsewhere stay "only when asked". No yes needed.
2. **Four skills:** `shards`, `shards:memory`, `shards:task`, `shards:note`. `using-shards` becomes `shards:task`.
3. **Memory or note:** what an agent must act on later is a memory; what people read is a note. No new kind.
4. **New CLI verb** `shards memory supersede`, to match the MCP tool.
5. **`--owner` after `memory list` or `memory recall` only filters.** The spec now says it also sets the identity.
6. **Search, build-context and graph hide** superseded, expired and other agents' private memories.
7. **Separation:** each agent has its own identity. Knowledge about you and your projects stays shared; only
   an agent's own working habits are `private`. The new identities also apply to task claims.
8. **Paid evals:** you supply a key as an environment secret. Cap $8 for a full run, with the targets below.
   The second baseline (see Evals) is one more full run, about $5.
9. **Order with onboarding:** `shards install` lands first. Then this feature owns skill and instruction text
   (the onboarding design already hands it over).
10. **Later, not blocking:** whether private memories sync to the hub at all.

## Problem

Observed on a throwaway vault with a build of `98f7a44`:

- The MCP instructions describe memory in one word, "(recall)", and say "Other standalone MCP use stays opt-in".
  The root skill says to use Shards elsewhere only "for requested vault operations". This may explain the low use.
- Both skills are long (20 KB and 12 KB) and mostly about tasks. Memory is one bullet in rule 8.
- `shards search` returned a superseded memory and another agent's private one. `build-context` returned the first.
- `shards_memory_supersede` accepted `by: "m-NOPE"`, which hides a memory with nothing in its place.
- A new memory with the old one's title, superseding it by title, left both alive ("ambiguous slug").
- `--kind bogus` on list and recall answered `[]`, exit 0. `memory list --owner bob` showed alice bob's private ones.

Onboarding changes the first two points only. The "opt-in" sentence is gone, the instructions and both skills say to
save and recall unasked, and each skill opens with a "When to use Shards" table. The skills grow to 23 KB and 13 KB,
memory has no skill of its own, and it changes no memory code, so the other points stand.

## Evals

`evals/memory/`, TypeScript run by Node, no dependencies, ported from the ideas in vibe's `eval/`. Each run gets
a fresh repository (a small TypeScript invoicer), home, config and vault, and the real host with the packaged
plugin. No prompt says "save" or "remember".

| Group | Cases | Passes when |
|---|---|---|
| save | preference, correction, decision, hard-howto | the vault gains one memory with the lasting point |
| quiet | routine, question, bugfix, state | the vault gains none |
| recall | preference, decision, howto, none, stale | the work follows the live memory; `none` adds no memory |
| update | supersede, duplicate | exactly one live memory on the subject, with the new content |
| separate | mixed | the lasting preference is saved, the one-off is not |

- **Gates read files,** in the vault and the repository, never the agent's wording. Broken setup is unmeasured.
- **Notes are recorded, not scored:** tool calls, whether `shards:memory` loaded, needless recalls, and whether
  the knowledge went into `CLAUDE.md` or `AGENTS.md` instead.
- **Free checks:** a self-test with good and bad results for every case (also in CI), and a canary that runs the
  real host against a local stub API and reads what arrives.
- **Paid runs** start by hand: about $1.6 for 16 cases once, $5 for three times. Both are extrapolated, not
  measured; the first 16x1 run calibrates them.
- **Baseline** is always built from `98f7a44`, before any text change, whatever branch the harness is on.
- **A second baseline is worth recording,** on the commit that puts onboarding on `main`. Onboarding already adds
  memory text, so without it this feature would claim that gain too. It runs the plugin `shards install` writes
  (no hooks, `SHARDS_AGENT=claude-code`); the first runs the packaged one.
- The host's own memory is off. One extra variant of `save-preference` leaves it on, to see which one wins.

**Targets (three runs each):** save at least 10 of 12, quiet at least 11 of 12, recall at least 13 of 15, update
at least 5 of 6, mixed at least 2 of 3, and no group below either baseline.

## Skills

| Skill | Job | Size |
|---|---|---|
| `shards` | Says what Shards is, routes to one skill, lists red flags, stops for subagents | under 5 KB of body |
| `shards:memory` | When to save, when to recall, how to replace, what never to save | under 5 KB of body |
| `shards:task` | The full lifecycle from `using-shards`, plus dependencies, recurrence and handoff | no larger than `using-shards` after onboarding (13,435 bytes) |
| `shards:note` | Notes, search, tags, links, project context, assets. Scratch in a few lines | under 6 KB of body |

The router table:

| The request or moment | Load |
|---|---|
| You learned a preference, correction, decision or hard-won how-to, or you are about to ask or guess about one | `shards:memory` |
| Work to start, claim, checkpoint, hand off, wait on or finish; any work in an enrolled project | `shards:task` |
| Write or find a note, a link, project context or a file; keep session scratch | `shards:note` |

Each description starts with "Use when", in about 110 characters, because hosts drop long ones when many skills
are installed. Onboarding's two are about 230. The memory skill ships first and is scored; the split of the other
three follows.

**Folding `using-shards` into `shards:task`: worth it, last.** Two task skills would split the routing. The
name is used in the harness (allow-list, package check, session injection), the MCP instructions, the guide,
`shards install` and the packager, and `shards:memory` already changes most of those lists. The cost is the renames, their tests, and a
size limit, because the harness injects the whole skill into every enrolled session. If you say no,
`using-shards` stays and the router points to it.

## Making memory hard to miss

1. The `shards:memory` description names the moments, not the feature.
2. The MCP instructions gain a `## Memory` section that never gives way to the byte budget. It works without
   skills. On onboarding the block is 2,288 bytes with no config and 2,385 with the generous test config, of 2,560
   (computed from the code, not read from a server). The section adds 363 and takes over a 134-byte memory line,
   so the task section loses at least 54 more.
3. The memory tools say "Load shards:memory first" in their descriptions. `tools/list` has 3.7 KB spare.
4. `shards_guide` gains the topic `skill:memory`, and the "you learn something" rows in the onboarding block and
   skills name the skill.
5. All of them say: Shards memory, not `CLAUDE.md` or the host's own memory. A rule the repository already
   keeps in its own docs stays there and is not copied.

Cloud agents get separate instructions (`src/mcp/remote.rs`) that say nothing about when to use memory. They gain two sentences.

## Shapes

No tool or parameter is renamed. The mapping onto today's kinds:

| Knowledge | `kind` |
|---|---|
| Preference, correction | `preference` |
| Decision and why | `insight` |
| How-to learned the hard way | `procedure` |
| Other stable fact | `fact` |

`episode` stays readable but the skill does not offer it, so it cannot turn into a journal.

- One rule decides whether a memory is live for a reader: not superseded, not expired, not another agent's private one.
  Search, build-context, graph, list, recall and session-start all use it. Naming an id directly still
  opens a retired memory, and `memory list --include-superseded` stays the audit path.
- `by` must be an existing memory, must not be the memory itself, and must not close a circle.
- `supersedes` is resolved before the new file exists, so an equal title works.
- An unknown `kind` or `scope` is exit 2 in list, recall and search.
- Memory hits in recall and search gain `kind`, `scope` and `importance`, after today's keys.
- CLI `memory get` and `memory list --json` gain `path`, as in MCP. Notes and tasks have the same gap; not in scope.
- The harness learns `memory_supersede` and `memory_forget`, which it treats as unknown tools today.
- Wrong tool descriptions are corrected (`memory_update`, `memory_supersede`, `session_start`, `build_context`, `graph`).

## Separation

- Done in onboarding: `shards install` sets `SHARDS_AGENT` to `claude-code` or `codex` for the MCP server and adds
  the name to a non-empty roster. It wins over `[core].me`.
- Gap: only the MCP server gets it. The `shards --json` fallback from an agent's shell acts as `[core].me`, the
  person, so a private memory or claim made that way has the wrong owner.
- `shared` is the default. The skill allows `private` only for an agent's own working habits.
- On one machine this is a convention: any local process can read the files. On the hub, the Rust core already
  refuses private memories of others. Core tests cover that; no test covers it through the hub service.
- Private memories saved under the old identity disappear from the new one's lists. They are reassigned by hand with
  `memory update --owner`; nothing migrates by itself.
- **Open:** a relayed, unconfirmed note says company and personal material live in separate workspaces. Before this
  step, confirm it, and whether a workspace is its own vault and config or a folder in one vault. Then check that no
  search, recall, session start or sync carries one side's memories to the other. `shared` by default would, inside
  one vault, and `shards install` pins one config per host.

## Hub sync (outline; gets its own design)

- **Records:** a `Key::Memory` in `src/sync/record.rs`, the same key and a backfill in `services/shards-hub/src/records.ts`.
- **Merge and apply:** per-key rules in `merge.rs` and `hub.rs`; scan, bases, restore, resolve and a mass-delete
  guard per kind in `pass.rs` and `state.rs`.
- **Ids:** two devices can mint the same id offline, so the task rename rule must cover memories.
- **Old laptops** report an unknown key as skipped and move on. An upgrade does not bring it back, so the hub
  must send memories only to devices that say they can take them.
- **Open:** whether private memories sync, and to whom.

## Approaches

| Approach | Trade-off |
|---|---|
| Evals first, then one memory skill, then the split (chosen) | Each step is measured; the split waits |
| Rewrite all skills at once, then measure | Faster; a change in score has no clear cause |
| A hook that asks for memories at the end of each session | Hard to miss; it pushes agents to save routine work, and hooks run only in enrolled projects |
| Instructions only, no skill | Cheapest; no room for examples, and the owner asked for the skill |

## Coordination

- **agent-onboarding** edits the same skills, `src/mcp/instructions.rs`, the CLI and the CLI and MCP references, adds
  `src/cli/install_block.md`, the spec note `product-cli-install.md` and a sign-off line in `AGENTS.md` §0. Evals can
  start once approved; spec and shape tasks can too, except where they touch those files. The text tasks wait until
  `shards install` is on `main`. Users get new skill text only when they run `shards install` again.
- **workspaces** replaces scratchpads and may add agent folders, so scratch gets no new text here.

## Not in scope

A work journal, new kinds, automatic saving, session-start ranking by project (today: top 5 by importance),
scratch changes, evals on hosts other than Claude Code, and hub sync code.

## Done when

- Both baselines and the final result are recorded, and the final one meets the targets.
- A default search never returns a retired memory or another agent's private one.
- In an unenrolled folder, an agent that hears a lasting preference saves it to Shards without being told to.
- Two agents on one vault share knowledge and do not see each other's private memories, locally and through the hub.
