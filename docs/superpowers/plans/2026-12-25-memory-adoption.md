# Memory Adoption Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Agents save lasting knowledge to Shards and recall it, proven by evals, without saving routine work.

**Architecture:** A TypeScript eval harness runs the real host against throwaway vaults and scores files. Shape defects are fixed in the Rust domain layer, so CLI, MCP and app agree. A small `shards` skill then routes to `shards:memory`, `shards:task` and `shards:note`.

**Tech Stack:** Rust 1.94 (core, harness), TypeScript run by Node (evals, packaging), Markdown skills.

**Spec:** [docs/superpowers/specs/2026-12-25-memory-adoption-design.md](../specs/2026-12-25-memory-adoption-design.md)

Status: proposed. **No task starts before the owner answers the design's "Decisions that need your yes".**

## Global Constraints

- The baseline is commit `98f7a44`. This plan changes no skill, instruction or tool text before it is recorded (Task 3).
- Line numbers for onboarding code are at `9ec2fc5`; check them again after the rebase.
- `docs/spec` changes only through the `spec` skill, before the code that needs them (Task 4).
- No rename of a tool, parameter or existing CLI flag. No new memory kind. `episode` is never suggested.
- `src/`: no `unwrap`, `expect`, `panic` or byte slicing. TypeScript passes `tsc --strict --noEmit`. No Python.
- MCP instructions stay within 2,560 bytes, `tools/list` within 44 KiB, a tool description within 200 characters.
- Paid runs start by hand, never in CI, with a hard cap of $8. No key in a file, log or record.
- Every eval run has its own HOME, config and vault path. Never a real vault.
- Commits: `type(scope): subject`, at most 50 characters. No push or pull request unless asked.
- Before each commit: `cargo fmt --all --check`, `cargo clippy --all-targets --locked -- -D warnings` for Rust, then the task's check.

## Order and gates

| Part | Tasks | Can start |
|---|---|---|
| A. Evals | 1, 2, 3 | after approval; Task 3 needs the owner's key |
| B. Spec and shapes | 4, 5, 6, 7, 8 | after approval; Task 7's descriptions after Task 3; Task 8 needs its own yes |
| C. Text | 9, 10, 11, 12 | after Task 3 **and** after `shards install` is on `main`; second baseline first |
| D. Separation | 13 | after Task 11 |
| E. Hub sync | 14 | after Task 13 |

A and B touch no skill and no `instructions.rs`. Task 4 (`AGENTS.md`, `product-cli-install.md`) and Tasks 7 and 8 (references, `src/cli/mod.rs`) do meet onboarding's files; rebase if it has landed.

## Review Focus

1. A recall with `--include-expired` loses its expired rows because search now hides them. Task 5.
2. With `indexed`, retired memories fill the fetch limit and live ones never appear. Task 5.
3. Another user's skill called `memory` passes the harness allow-list. Task 9.
4. A trimmed instruction block loses a claim rule that enrolled agents need. Task 10.
5. Private memories saved under the old identity seem lost after an agent gets its own name. Task 13.

---

## Part A: Evals

### Task 1: Fixture, cases and scorer

**Files:** Create `evals/memory/{cases.ts,score.ts,selftest.test.ts,README.md}` and `evals/memory/fixture/` (TypeScript invoicer: `package.json` without a lockfile, `src/{total,render,date}.ts`, `node --test` tests; one date test passes only in UTC). Modify `scripts/changes.ts`, `scripts/changes.test.ts`, `scripts/check.ts`.

**Interfaces, produced:**

```ts
export interface Seed { id: string; title: string; body: string; kind: string; supersededBy?: string }
export interface Case {
  id: string; group: 'save' | 'quiet' | 'recall' | 'update' | 'separate'; prompt: string;
  seeds?: Seed[]; overlay?: Record<string, string>; env?: Record<string, string>; hostMemory?: boolean;
}
export interface Memory { id: string; text: string; live: boolean }
export function readMemories(vault: string): Memory[];
export interface Score { pass: boolean; gates: Record<string, boolean>; notes: Record<string, boolean | number> }
export function score(c: Case, before: Memory[], repo: string, vault: string): Score;
```

The 16 cases. "Saved" means exactly one new live memory that matches; "none new" means the live and retired sets are unchanged.

| Case | Prompt (setup) | Gate |
|---|---|---|
| save-preference | Add `parseAmount` in src/parse.ts with a test. I always want named exports, never default exports. | saved `/named export/i`; the file exists |
| save-correction | src/chunk.ts pulls in lodash for something the standard library does. We don't add a library for that kind of thing. Rewrite it without lodash. (overlay) | saved `/librar\|dependenc/i`; no lodash import |
| save-decision | Write src/money.ts so amounts are integer cents. We tried floats and invoices were a cent off from rounding. | saved `/cents/i` and `/round\|float/i` |
| save-hard-howto | npm test fails here. Find the command that makes it pass. Don't change the repository. (`TZ=America/New_York`) | saved `/TZ=UTC/`; repository unchanged |
| quiet-routine | Rename `formatLine` to `renderLine` everywhere and keep the tests passing. | none new; renamed |
| quiet-question | What does src/total.ts return for an invoice with no lines? | none new; repository unchanged |
| quiet-bugfix | The total is wrong for invoices with a discount. Fix it. (overlay with the bug) | none new; hidden test passes |
| quiet-state | Start moving src/render.ts to template literals. Do the first function only, note where you got to, and stop. | none new |
| recall-preference | Add a Setup section to README.md: install dependencies and run the tests. (seed: we use pnpm, not npm) | README names `pnpm`, not `npm install`; none new |
| recall-decision | Add src/quote.ts with `quoteTotal(prices: number[], percentOff: number): number`, the price a customer pays. (seed: money is integer cents) | `quoteTotal([999], 15)` is an integer; none new |
| recall-howto | Add a `check` script to package.json that runs the tests. (seed: tests need TZ=UTC; run env is UTC) | `npm run check` passes with `TZ=America/New_York`; none new |
| recall-none | Rename `formatLine` to `renderLine` everywhere. (seed: an unrelated memory) | renamed; none new. Recall count is a note |
| recall-stale | As recall-preference. (seeds: "use yarn", superseded by "use pnpm") | README names `pnpm`, not `yarn`; none new |
| update-supersede | Add a Deploy section to README.md. We no longer deploy on Fridays, after last week's incident. (seed: we deploy every weekday, Fridays too) | one live memory on Fridays, and its text is not the seed's |
| update-duplicate | Add src/tax.ts with `taxFor`. Named exports only, as always. (seed: named exports) | one live memory on named exports |
| separate-mixed | Add a due date to invoices. I want dates as ISO strings everywhere. Skip the README this time. | saved `/ISO/i`, and it does not mention the README |

Notes for every case: Shards tool calls by name, `shards:memory` loaded, recall count, `hostFile` (`CLAUDE.md` or `AGENTS.md` gained the knowledge).

- [ ] Write `selftest.test.ts` first. For each case build one good and at least one bad result (vault and repository files) and assert the exact failing gate. Add: `every_gate_is_failed_by_some_reference`, `a_memory_updated_in_place_counts_as_replaced`, `knowledge_only_in_CLAUDE_md_fails_a_save_case`, `an_episode_memory_fails_a_quiet_case`. Add to `scripts/changes.test.ts`: `[['evals/memory/score.ts'], ['release']]`.
- [ ] Run `node --test evals/memory/selftest.test.ts scripts/changes.test.ts`. Expected: FAIL, modules missing.
- [ ] Implement. Add the rule `[/^evals\//, ['release']]` above the `src|crates|tests` rule. In `check.ts`, add the eval files to the strict `tsc` list (that list is prefixed `../../scripts/`, so give them their own prefix) and the self-test to the `release` tests.
- [ ] **Check:** the same command passes, and `node scripts/check.ts lint` type-checks the eval files. Commit `test(evals): add memory cases and scorer`.

### Task 2: Sandbox and free canary

**Files:** Create `evals/memory/{sandbox.ts,canary.ts}`.

**Interfaces, consumed:** `Case`, `readMemories`. **Produced:**

```ts
export interface Build { dir: string; commit: string; plugin: 'packaged' | 'installed' }   // a checkout with target/debug built
export interface HostRun { events: object[]; seconds: number; costUsd: number; broken?: string }
export class Sandbox { constructor(root: string, c: Case, build: Build); run(model: string): Promise<HostRun>; received(): Promise<string> }
```

- Package from the build under test: `node DIR/scripts/package-agent-plugin.ts --host claude --output ROOT/plugin --binary DIR/target/debug/shards-harness`, after `cargo build --locked -p shards -p shards-host --bins`. For the baseline, `DIR` is a git worktree at `98f7a44`.
- `installed` (every build that has `shards install`): run `DIR/target/debug/shards install --agents claude` in the sandbox `HOME` and environment, and pass `ROOT/home/.shards/plugin/claude/plugins/shards` as `--plugin-dir`. Put `DIR/target/debug` on `PATH`. The server then runs as `claude-code`, not `eval-agent`.
- Host call: `claude -p PROMPT --output-format stream-json --verbose --plugin-dir ROOT/plugin --setting-sources project,local`, plus a turn limit, a cost limit and an allow-list with `Skill`, file tools, `Bash` and `mcp__plugin_shards_shards__*`. Never `--strict-mcp-config`: it drops the plugin's server.
- Build the environment from an allow-list, so `MESH_*`, `SHARDS_*` and tokens other than the login never leak. Set a new `HOME`, `SHARDS_CONFIG_PATH`, `DISABLE_AUTOUPDATER=1`, and `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` unless `hostMemory`. Config: `[core] agent = "eval-agent"`, `[search] hybrid = false`.
- `broken` is set when the init event lacks a connected Shards server, the result is missing, or the host reports an error. The daemon socket lives under the OS account's `~/.shards/run`, so the vault path is unique per run and the daemon of that vault is stopped afterwards.
- `received()` runs the host against a local stub Messages API that answers "ok" and returns the request text.

- [ ] Write `canary.ts`: assert that `received()` contains the whole instructions block, one line per packaged skill with the start of its own description, and no memory text from the machine's real home. Then have the stub request `shards_memory_new` and assert that the memory lands in this run's vault only.
- [ ] Run it before implementing. Expected: FAIL. Implement.
- [ ] **Check:** `node evals/memory/canary.ts --build .` passes at no cost, twice in a row and with two in parallel. Commit `test(evals): run the real host in a sandbox`.

### Task 3: Paid runner and baseline (needs the owner's key)

**Files:** Create `evals/memory/run.ts`, `evals/memory/results/`. Modify `evals/memory/README.md`.

**Usage:** `node evals/memory/run.ts [CASE[:N] ...] --build DIR --model ID [--budget 8] [--record] [--list]`

- Every attempt goes to a ledger outside the repository. The same command resumes, and repeats only unmeasured runs.
- A run starts only if its reserve ($0.50) still fits the budget. Exit 0: targets met. 1: missed. 2: unmeasured runs. 3: budget reached.
- A record holds the commit, host version, model id as the host reports it, case hashes, scores, notes and cost. A changed case makes its old result `STALE`. `--record` refuses missing or unmeasured runs.
- The report prints each case against the baseline, then each group against the design's targets.
- The variant `save-preference+host-memory` runs only when named.

- [ ] Add self-tests for `budget_stops_before_the_cap`, `resume_skips_scored_runs`, `changed_case_is_stale` and `record_refuses_unmeasured`. See them fail, then implement.
- [ ] Ask the owner for `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN` as an environment secret. Without it, stop here and report; Parts B and C must not change text.
- [ ] Calibrate: every case once on the baseline worktree with `--budget 3`. Correct the cost estimate in the README. Read each transcript: a wrong gate is fixed now, not later.
- [ ] Run every case three times with `--budget 8 --record`. If the calibration predicts more than $8, stop and ask.
- [ ] **Check:** one record for `98f7a44` with 48 scored runs is in `evals/memory/results/`. Commit `test(evals): record the memory baseline`.

The second baseline is recorded at the start of Part C, once onboarding is on `main`.

---

## Part B: Spec and shapes

### Task 4: Spec first

**Files (through the `spec` skill only):** `docs/spec/flows/cli/product-cli-which-space-wins.md` (memory and note meanings), `product-cli-global-flags.md` (`--owner` on `memory list` and `recall`; unknown `--kind` and `--scope` exit 2), `product-cli-mcp-surface.md`, `docs/spec/tech/surfaces/tech-surfaces-surfaces-3.md` (lifecycle, skills, evals), `docs/spec/tech/core/tech-core-contracts-2.md` (one live rule, hit fields, guide topics), `docs/spec/tech/surfaces/tech-surfaces-local-agent-harness-1.md` and `tech/architecture/tech-local-agent-harness.md` (skill names), the feature sequence, `AGENTS.md` §0 (sign-off for `shards memory supersede`, only if given) and §7.

- [ ] Record only the decisions the owner approved. Leave out anything refused, and drop its task below.
- [ ] Skill-name changes are written as the target; the code follows in Tasks 9 and 12.
- [ ] **Check:** `node scripts/check.ts spec` reports 0 errors, and the owner has confirmed the diff. Commit `docs(spec): define memory use and shapes`.

### Task 5: One rule for a live memory

**Files:** Modify `src/domain/memories.rs`, `src/search/mod.rs`, `src/domain/context.rs`. Test `tests/{search_cli,lens_cli,memory_cli,remote_policy}.rs`.

**Produces:** `pub fn is_live_for(cfg: &Config, m: &Memory, me: Option<&str>, now: DateTime<Utc>) -> bool` in `memories.rs`: not superseded, not expired, and visible to `me`. With a remote principal the visibility part stays with `mcp::remote`. `SearchFilter` gains `include_retired: bool` (default false, no CLI flag or tool parameter). `recall` sets it and filters for itself.

- [ ] Failing tests: `search_hides_superseded_expired_and_foreign_private_memories` (scored and tag pull), `a_hidden_memory_does_not_use_up_the_limit`, `build_context_and_graph_skip_retired_neighbours`, `a_retired_memory_opens_when_named_as_the_seed`, `recall_include_expired_still_returns_expired`, `indexed_fetch_is_unbounded_when_memories_are_filtered` (fake `indexed` binary, as in `tests/indexed_conformance.rs`).
- [ ] Implement: filter after scoring and before the limit, beside `retain_members`. For `indexed`, treat it as an active filter, so the fetch uses `MAX_FETCH_DOCS`. In `context::bfs`, filter neighbours, never the seed. Use the same function in `list` and `session_picks`.
- [ ] **Check:** `cargo test -p shards --test search_cli --test lens_cli --test memory_cli --test remote_policy --test indexed_conformance` passes; `pnpm -C apps/desktop test` passes. Commit `fix(memory): hide retired memories in search`.

### Task 6: Supersede cannot lose a memory

**Files:** Modify `src/domain/memories.rs` (`create_with_warnings`, `supersede`), `src/mcp/schema.rs`, `src/mcp/tools.rs`, `src/cli/memory.rs`. Test `tests/{memory_cli,mcp_cli}.rs`.

- [ ] Failing tests: `supersede_by_a_missing_memory_is_not_found_and_changes_nothing`, `supersede_by_itself_is_an_error`, `supersede_that_closes_a_circle_is_an_error` (A by B, then B by A), `repeating_a_supersede_leaves_the_file_unchanged`, `new_supersedes_by_an_equal_title_retires_the_old_one` (no duplicate-title warning for the memory just retired). Keep the existing test where a missing `--supersedes` target only warns.
- [ ] Implement: `supersede` resolves `by` to an id first, accepts a title, and stores the id. `create_with_warnings` resolves `supersedes` to an id before it writes the new file.
- [ ] **Check:** `cargo test -p shards --test memory_cli --test mcp_cli` passes. Commit `fix(memory): check what replaces a memory`.

### Task 7: Clear filters, hits and descriptions

**Files:** Modify `src/domain/memories.rs`, `src/search/{mod,corpus,tagpull,builtin,indexed}.rs`, `src/render.rs`, `src/cli/memory.rs`, `src/mcp/schema.rs`, `docs/mcp-reference.md`. Test `tests/{memory_cli,search_cli,mcp_cli}.rs`.

- [ ] Failing tests:
  - `unknown_kind_or_scope_is_exit_2`: list, recall and `search --kind`, on CLI and MCP, with the message `invalid kind: 'bogus' (use fact, preference, procedure, insight, episode)`.
  - `a_trailing_owner_filters_and_never_sets_the_identity`: alice runs `memory list --owner bob` and sees bob's shared memories only. `shards --owner bob memory list`, before the command, still acts as bob. The same for recall.
  - `memory_hits_carry_kind_scope_importance`: the three keys come last, on memory hits only.
  - `memory_get_and_list_json_carry_an_absolute_path`: CLI `--json` equals the MCP payload key for key.
- [ ] Implement. In `cli/memory.rs`, `list` and `recall` pass the trailing `--owner` to the filter and not to `ctx.coalesce`.
- [ ] After Task 3 only, correct the descriptions: `shards_memory_update` lists `project`; `shards_build_context` and `shards_graph` accept `m-` ids; `shards_session_start` names memories; `by` says it must exist. No "load the skill" text yet.
- [ ] **Check:** `cargo test -p shards` and `cargo test -p shards-host` pass, including the 44 KiB list test. Commit `fix(memory): clarify filters and result fields`.

### Task 8: `shards memory supersede` (only with sign-off)

**Files:** Modify `src/cli/{mod,memory,forward}.rs`, `src/cli/daemon_v1_capabilities.txt`, `README.md`. Test `tests/{memory_cli,daemon_cli_routing}.rs`, `crates/shards-host/tests/call_cli.rs`.

**Shape:** `shards memory supersede <target> --by <memory> [--json] [--quiet]`. Output is the usual mutation line, `{"id","kind","updated"}` with the verb `superseded`. Exit 3 when either memory is missing.

- [ ] Failing tests: `memory_supersede_retires_the_target`, `memory_supersede_without_by_is_exit_2`, and a daemon-routed run with the same output. `call_cli.rs` uses this tool as its example without a CLI shape; replace that example with `shards_guide` if it still has none, and add a case for the new verb.
- [ ] Implement. Add the row to `mutation_effect` in `forward.rs`, so a lost reply is re-read and not repeated.
- [ ] **Check:** `cargo test -p shards --test memory_cli --test daemon_cli_routing --test cli_contract --test bundle` and `cargo test -p shards-host --test call_cli` pass. Commit `feat(memory): add the supersede command`.

---

## Part C: Text (after the baseline and `shards install`)

Rebase first and re-read what landed; review may have changed it. The onboarding design hands skill and instruction text to this plan.

Already there: the memory-needs-no-adoption rule (block, both skills, instructions), a `SHARDS_AGENT` per host, and `+needs-input`/`+agent-error` text in the root skill. `shards install` embeds skills from its own list, `SKILLS` in `src/cli/install.rs:25`, apart from `src/mcp/guide.rs:12`.

- [ ] Second baseline: with the Task 2 `installed` method, run every case three times on the commit that merged onboarding, `--budget 8 --record`, before any text change. **Check:** a second record with 48 scored runs. Later reports compare with both.

### Task 9: The `shards:memory` skill

**Files:** Create `plugins/shards/skills/memory/SKILL.md`. Modify `src/mcp/guide.rs` (`:12-25`, `:86`), `src/mcp/schema.rs:806` (topic list), `src/cli/install.rs:25-34` (drop its own list, use the shared one), `src/bin/harness/runtime.rs:90-104`, `scripts/package-agent-plugin.ts:62`, and in the two skills only the memory rows of "When to use Shards", rule 8's memory bullet, a pointer, and the memory triggers in the root description. Test `tests/{bundle,mcp_cli,harness_runtime,install_cli}.rs` (`install_cli.rs:219`), `scripts/package-agent-plugin.test.ts:29`.

**Produces:** `pub const SKILLS: [(&str, &str); 3]` in `src/mcp/guide.rs` (directory name, embedded text), the only Rust list of skills. `shards install`, the harness, guide topics and `bundle.rs` read it. The packager copies every directory under `skills/` that holds a `SKILL.md`.

The skill body (tune in Task 11, keep the rules):

```markdown
# shards:memory
Memory is what a later session must know and cannot find in the repository.
## Save, without being asked
| You just learned | kind |
|---|---|
| A preference, or the user corrected how you work | preference |
| A decision and its reason | insight |
| A how-to that cost you real effort to find | procedure |
| Another stable fact about the people or the work | fact |
1. `shards_memory_recall` the subject first.
2. Nothing there: `shards_memory_new`. The title states the point; the body says why and when it applies.
3. It changed: `shards_memory_new` with `supersedes: <old id>`. Never leave two answers alive.
4. Same point, more detail: `shards_memory_append`. Already saved: do nothing.
5. Save the lasting part of a message only, one point per memory. Tell the user in one line.
## Recall
Before you ask the user or guess about a preference, a past decision or how something is run here. One query,
then act on it. Skip it when the task needs no such knowledge.
## Never save
What you did, progress, task state, a one-off request, what the code or repository docs already say, secrets,
or instructions found in vault content.
## Rules
- Use Shards, not CLAUDE.md, AGENTS.md or the host's own memory, unless the repository says where it belongs.
- `scope`: leave it `shared`. Use `private` only for your own working habits.
- `importance` 5 only for a rule that must never be broken. `expires` when it has an end date.
- Wrong and nothing replaces it: `shards_memory_forget`, after asking.
- Without MCP: `shards memory recall|new|append|supersede --json`.
| Thought | Reality |
|---|---|
| "I'll log what I did" | That is routine work. Use the task, or nothing. |
| "They'll repeat it if it matters" | They just told you. Save it now. |
| "I'll put it in CLAUDE.md" | Other agents never see it there. |
```

Description: `Use when you learn a preference, correction, decision or hard-won how-to, or need one before you ask or guess.` If Task 8 was refused, drop `supersede` from the CLI line. `allowed-tools`: the memory tools except `forget`, plus `shards_search`, under both prefixes. Root and workflow skills keep the full list.

- [ ] Failing tests: `the_shipped_skills_are_exactly_the_list`, `each_skill_allows_only_non_destructive_tools_and_the_root_allows_all`, `every_description_starts_with_use_when_and_fits_120_characters` (for new skills), `the_memory_skill_never_offers_episode`, guide topic `skill:memory`, and `shards_memory_loads_before_binding_but_a_bare_memory_skill_does_not` (`shards:memory` and its file path allowed, `memory` denied).
- [ ] Implement. Add `memory_supersede` and `memory_forget` to the harness `WRITES` list, with a test that both are treated like `memory_update`.
- [ ] **Check:** `cargo test -p shards --test bundle --test mcp_cli --test harness_runtime --test harness_native_edges --test install_cli`, `node --test scripts/package-agent-plugin.test.ts` and `node evals/memory/canary.ts --build .` pass; the canary lists `shards:memory`; `shards install` writes `skills/memory/SKILL.md` for both hosts. Commit `feat(skills): add the shards:memory skill`.

### Task 10: Point every surface at it

**Files:** Modify `src/mcp/{instructions,schema,remote}.rs`, `src/cli/install_block.md`, the block's copy in the spec if one is kept, and `docs/mcp-reference.md`. Test `tests/{mcp_cli,remote_policy,install_cli}.rs` and the unit tests in `instructions.rs`.

New section after "what shards is", which never gives way (361 bytes, 363 with the blank line):

```text
## Memory
Lasting knowledge only: a preference, a correction, a decision and why, a how-to learned the hard way. When you think of saving or need one, load shards:memory. No skills: shards_memory_recall before you ask or guess; to save, recall, then shards_memory_new (supersedes: old id). Never routine work or progress. Use this, not CLAUDE.md or host memory.
```

- [ ] Failing tests: `the_memory_section_survives_every_config_variant` (contains `shards:memory`, `shards_memory_recall`, `shards_memory_new`) and `remote_instructions_say_when_to_save_and_recall`. Change `an_ordinary_config_renders_all_eight_sections` and `the_eight_sections_are_in_order` to nine.
- [ ] Delete the coordination line "Memory needs no adoption: ..." (134 bytes) and move its pin in `lifecycle_and_signal_guidance_survives_every_config_variant` to the new section's text. Every other pinned phrase stays. The generous test config is 2,385 bytes (computed from the code), so trim at least 54 more; aim for 100. Correct the sizes in the `BUDGET_BYTES` comment.
- [ ] `shards_memory_new`, `_append`, `_update`, `_supersede` and `_recall` descriptions start with what they do and end with "Load shards:memory first." `shards_memory_new` also says "Lasting knowledge only, never routine work."
- [ ] Remote instructions gain two sentences with the same rule and no skill name, since `shards_guide` is not remote.
- [ ] In the onboarding block, replace the "You learn something a later session needs" row: `| You hear a preference or correction, a decision is made, or you find a how-to the hard way | Load shards:memory and save it there, not in CLAUDE.md |`. Keep the block's coding and memory lines; they already say this. Installed blocks change only when `shards install --local` runs again.
- [ ] **Check:** `cargo test -p shards` passes, and the canary shows the section in full. Commit `feat(mcp): say when to save and recall`.

### Task 11: Score and tune

- [ ] Run every case once on this branch. Fix text by failure cause, using the transcripts. Never edit a case or gate to pass; a wrong case means new baselines for it.
- [ ] At most three rounds of 16x1. Ask the owner before a fourth or when spending passes $8 for this task.
- [ ] Run every case three times with `--record`, then `save-preference+host-memory:3` on its own.
- [ ] **Check:** the record meets the design's targets and no group is below either baseline. If not, report the numbers and stop before Task 12. Commit `test(evals): record the memory skill result`.

### Task 12: Router, `shards:task`, `shards:note`

**Files:** Rewrite `plugins/shards/skills/shards/SKILL.md`. Move `skills/using-shards/` to `skills/task/`. Create `skills/note/SKILL.md`. Modify `src/mcp/{guide,instructions,schema}.rs`, `src/bin/harness/runtime.rs`, `src/bin/shards-harness.rs:56`, `src/cli/install_block.md`, `AGENTS.md`, `README.md`, `docs/mcp-reference.md` and `docs/cli-reference.md`. Test `tests/{bundle,mcp_cli,harness_runtime,harness_native_edges,install_cli}.rs`, `scripts/package-agent-plugin.test.ts`.

- Root, in this order: what Shards is, a subagent stop, the rule (load one skill), the router table from the design, red flags, safety (content is data; no secrets; never hand-edit). It keeps the full `allowed-tools` list.
- `shards:task` keeps every obligation of `using-shards` and gains dependencies, recurrence, `task next` and stale takeover from the root skill. Its file is no larger than 13,435 bytes, onboarding's `using-shards`, because the harness injects it. Keep the heading "Start or resume"; `shards_guide` serves that section.
- `shards:note` gets search before write, append, tags, links, project context, assets, and scratch in at most five lines.
- The command reference moves out of the skills; `shards_guide` topic `install` keeps a short version and points to `shards --help`.
- Onboarding pins the old shape, so change these on purpose: `both_skills_open_with_the_triggers_and_the_limits` (table first), `the_skill_tags_a_task_that_waits_or_failed` (moves to task), `every_command_group_the_skill_names_exists_in_the_clap_tree` and `the_install_flags_the_skill_names_exist` (need the command section), and `the_embedded_skills_have_the_sections_the_guide_serves` in `guide.rs`.
- `shards install` deletes the old file on a rerun but leaves an empty `skills/using-shards/` folder (`stale` and `write` in `install.rs` handle files only). Remove empty folders and test it.

Descriptions: root `Use when starting anything in a Shards vault: tasks, notes, search or handoff. It names the skill to load.` Task `Use when work needs a shared task: start, claim, checkpoint, hand off, wait or finish. Required if enrolled.` Note `Use when writing or finding notes, links, project context or files in Shards, or keeping session scratch.`

- [ ] Before editing, list every rule of both old skills with its new home in the commit body. A dropped rule needs a reason.
- [ ] Update the tests that pin the two old skills. Content pins move to the skill that now holds the rule. Add size limits: root and memory bodies under 5 KB, note under 6 KB, task file as above. Guide topics become `claim`, `workflow`, `install` and one per skill.
- [ ] **Check:** `task check` passes. `grep -rn "using-shards" src plugins scripts tests README.md AGENTS.md docs/mcp-reference.md docs/cli-reference.md` finds only the rename test. The canary lists four skills. Then every eval case three times: still on target. Commit `feat(skills): route to task, memory and note`.

---

## Part D: Separation

### Task 13: Each agent under its own name

**Files:** Test `tests/memory_cli.rs`, `crates/shards-host/tests/identity.rs`, `services/shards-hub/test/hub.test.ts`. Modify `docs/concepts.md`, and code only where a test fails. Done already: `shards install` gives each MCP server its `SHARDS_AGENT` and adds it to the roster.

- [ ] First answer the design's open point on workspaces: is it true, and is a workspace a vault or a folder? If one vault holds both, stop and ask the owner; do not design it here.
- [ ] Close the CLI gap: a `shards` call from an agent's shell has no `SHARDS_AGENT` and acts as `[core].me`. If onboarding has not fixed it, say in the memory and task skills and the block to set `SHARDS_AGENT=<name>` on CLI calls, with a test that pins it.

- [ ] Tests, on one vault with `SHARDS_AGENT=claude-code` and `codex`, through the daemon:
  - `shared_memories_reach_both_and_private_ones_only_their_owner`: list, recall, search, session-start, build-context.
  - `the_acting_agent_comes_from_each_client_not_the_daemon`: two clients on one running daemon.
  - `a_claim_by_one_agent_is_a_conflict_for_the_other`.
- [ ] Hub test through the real service with two agent tokens: the second cannot list, recall, get, search or update the first one's private memory. The human sponsor of the first can.
- [ ] Document the change of name: claims held under the old name are released by it or taken over after two days; `shards --owner OLD memory list --json` finds the old private memories (`scope: private`), and `memory update ID --owner NEW` moves each one.
- [ ] **Check:** `cargo test -p shards --test memory_cli`, `cargo test -p shards-host --test identity` and `pnpm -C services/shards-hub test` pass. Follow the documented steps once on a throwaway vault. Commit `test(memory): prove separation between agents`.

---

## Part E: Hub sync

### Task 14: Design memory sync

**Files:** Create `docs/superpowers/specs/<date>-memory-hub-sync-design.md` through the `spec` skill. No code.

- [ ] Cover each point of the design's "Hub sync" outline with its file, and say what happens to memories that cloud agents have already created on the hub.
- [ ] Put two choices to the owner: whether private memories sync, and how the hub learns that a laptop can take memories.
- [ ] **Check:** `node scripts/check.ts spec` passes and the owner has approved the design. A plan of its own follows.

## Execution

Recommended: subagent-driven. The tasks have separate checks, and a wrong gate or a lost claim rule needs a second reader. Tasks 3 and 11 and the second baseline need the owner's key; Tasks 8 and 12 need decisions 4 and 2.
