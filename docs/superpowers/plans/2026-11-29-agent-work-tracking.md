# Session-aware task claims Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A task claim records harness, label and session id atomically, refuses a competing session of the same actor, and the board shows it; agents get a `shards_guide` tool and teaching errors.

**Architecture:** Four optional frontmatter keys written inside the existing entity-locked claim (`claim_view`). The Rust guard (`src/bin/harness/runtime.rs`) checks `harness`/`session` args against hook-observed host/session on Claude Code and Codex. A read-only `shards_guide` tool serves the playbook embedded from the shipped SKILL.md. The desktop reads the keys through `Host::call`.

**Tech Stack:** Rust 1.94 (core, MCP, harness), React 19 + TypeScript + vitest (desktop).

**Spec:** `docs/superpowers/specs/2026-11-29-agent-work-tracking-design.md` (brief: `2026-11-28-agent-work-tracking-brief-design.md`). Tracks #113, cross-ref #110, #12.

## Global Constraints

- `unwrap`/`expect`/`panic`/`todo`/string byte slicing denied in `src/`; `cargo fmt --all --check` and `cargo clippy --all-targets --locked -- -D warnings` clean.
- All writes atomic, single-entity, idempotent; a no-op claim never rewrites the file (assert byte-for-byte).
- v1 tasks stay valid; the four new keys are written only when set, removed when cleared; unknown keys round-trip.
- Hooks and harness behavior are Rust only; no Node/Python at runtime.
- Baseline from code: `TOOL_NAMES` has 42 entries (`src/mcp/mod.rs:26`); `shards_guide` makes 43. Byte budgets: `BUDGET_BYTES = 2560` (`src/mcp/instructions.rs:23`), schema budget 40 KiB (`src/mcp/schema.rs:960`, `tests/mcp_cli.rs:520`); measure before and after.
- MCP tool schemas are byte-controlled; a new verb needs spec change plus sign-off (given in the design).
- `claim_label` max 60 chars, no control chars, links or markdown; `harness` is an allowlisted slug or `other:<slug>`; `claim_link` accepted by no tool in v1.
- Tests: build a valid fixture first, mutate one field per case.
- Commit only when the user asks; Conventional Commits, subject <=50 chars.

## Review Focus

- Two sessions of one actor claim concurrently: exactly one wins, the other gets `claim_conflict` (race test in `tests/race.rs`).
- A claim from an old caller with no session args against a session-held task: behaves as today (compatible), does not error.
- Hand-edited `claim_session: 123` or a list/map: a list/map reads as absent; a number reads as its text; round-trips untouched, never hides the task.
- Label of 61 chars, containing `[x](http://..)`, a newline, or a NUL: rejected with a message that shows the fix.
- Hook host passes `session` different from the hook-observed id: denied with the exact correct call in the reason.
- `shards_guide` with an unknown `topic`: returns the topic list, not an error; works with no vault configured.
- `task_next {claim:true}` and `task_release` from a second session of the same actor follow the same session rule as `task_claim`.
- Remote (gateway) callers passing `harness`/`session`/`label`: rejected, never trusted.
- Board card for a task whose `claimed_by` is set but the session keys are absent: renders as today, no chip.

---

# mesh

### Task 1: Claim-session model and validation

**Files:**
- Create: `src/domain/claim_session.rs`
- Modify: `src/domain/mod.rs` (declare module), `src/model/task.rs` (`TASK_FIELDS` end, `Task` fields, count test)
- Test: unit tests in `src/domain/claim_session.rs`, `src/model/task.rs`

**Interfaces:**
- Produces:
  - `pub struct ClaimSession { pub harness: String, pub session: String, pub label: Option<String> }`
  - `pub fn ClaimSession::parse(harness: &str, session: &str, label: Option<&str>) -> Result<ClaimSession, ShardsError>` (Validation errors whose text contains a corrected example call)
  - `pub fn ClaimSession::conflicts(&self, held: &HeldSession) -> bool`
  - `pub struct HeldSession { pub harness: Option<String>, pub session: Option<String> }` and `pub fn held_from_meta(meta: &Meta) -> HeldSession`
  - `apps/desktop/src/lib/types.ts` (:30, :80, :201) gains the same optional keys in Task 7; `Task` gains `claim_harness`, `claim_session`, `claim_label`, `claim_link: Option<String>` read with `scalar_text` (bad shape reads as absent)

- [x] **Step 0: Gate: reserve the four key names with the Todoist/Obsidian task (#114/#111)**
  Read that task's design/branch `villain/shards-todoist-sync-and-obsidian-task-format-114`; record in the spec that `claim_harness`, `claim_session`, `claim_label`, `claim_link` do not collide. Stop and report if they do.
- [x] **Step 1: Write failing tests** `parse_accepts_allowlisted_and_other_slugs`, `parse_rejects_label_over_60_chars`, `parse_rejects_markdown_link_newline_and_nul_in_label`, `parse_rejects_session_with_spaces_or_over_128_chars`, `conflicts_only_when_both_sessions_present_and_differ`, `task_fields_end_with_claim_keys` (order: `...todoist_digest, claim_harness, claim_session, claim_label, claim_link`; `TASK_FIELDS.fields().len() == TASK_V1_FIELD_COUNT + 18`; also update the field pins at `src/domain/tasks.rs:1841-1842`, `:2495` (`keys[..21]`) and `tests/task_v2_cli.rs:222`), `wrong_shaped_claim_session_reads_as_absent`.
- [x] **Step 2: Run** `cargo test -p shards claim_session task_fields_end_with_claim_keys` — Expected: FAIL (items undefined).
- [x] **Step 3: Implement** the interfaces. Slug allowlist: `claude-code claude-desktop cowork codex opencode`; session pattern `[A-Za-z0-9._:-]{1,128}`.
- [x] **Step 4: Run** the same command plus `cargo test -p shards model::task` — Expected: PASS.

### Task 2: Atomic session-owned claim

**Files:**
- Modify: `src/domain/deps.rs` (`task_next` claim loop :667 calls `claim_view`; thread the optional session through; tests :1021, :1073), `src/domain/tasks.rs` (`claim_view` ~1122, `claim_with` ~1111, release ~1230, `reopen` ~1052, every `insert("claimed_by", Null)` site found by `grep -n 'claimed_by' src/domain/tasks.rs`)
- Test: `tests/task_cli.rs`, `tests/race.rs`

**Interfaces:**
- Consumes: Task 1 `ClaimSession`, `held_from_meta`.
- Produces: `release_with` gains `session: Option<&ClaimSession>`; a same-actor release whose supplied session differs from the held one raises `ClaimConflict`, an absent session stays compatible. `finish`/`cancel` are not session-checked in v1 (documented limit). `claim_view` takes `session: Option<&ClaimSession>`; `deps::task_next` forwards it.
- Produces: `pub fn claim_session_with(cfg: &Config, id: &str, claimer: &str, strict: bool, takeover: bool, session: Option<&ClaimSession>) -> Result<(Task, Vec<String>)>`; `claim_with` becomes a wrapper passing `None`. New error text for session conflict reuses `ShardsError::ClaimConflict` with `existing_owner` = `"<actor> (<harness> session <id8>)"`.

- [x] **Step 1: Write failing tests** in `tests/task_cli.rs`: `same_actor_other_session_gets_claim_conflict`, `same_session_retry_is_noop_byte_for_byte`, `same_actor_without_session_is_compatible_with_held_session`, `claim_writes_four_keys_in_one_write`, `release_clears_session_keys`, `release_by_other_session_of_same_actor_conflicts`, `task_next_claim_records_session`, `takeover_replaces_session_and_records_previous_holder`. In `tests/race.rs`: `two_sessions_one_actor_exactly_one_wins`.
- [x] **Step 2: Run** `cargo test -p shards --test task_cli --test race session` — Expected: FAIL.
- [x] **Step 3: Implement** inside the existing lock: branch 2 (same-actor) consults `conflicts`; on fresh claim and takeover write the keys beside `claimed_by`; clear them wherever `claimed_by` becomes `Null`.
- [x] **Step 4: Run** the step 2 command plus `cargo test -p shards --test task_cli --test task_dep_cli --test race` — Expected: PASS (no regressions).

### Task 3: MCP and CLI surface plus teaching errors

**Files:**
- Modify: `src/mcp/schema.rs` (`shards_task_claim` ~502, `shards_task_next` ~774, `shards_task_release` ~513: params `harness`, `session`, `label` (release: `harness`, `session` only), all `Kind::OptStr`), `src/mcp/tools.rs` (`task_claim` ~727, `task_next`, `task_release`), `src/mcp/mod.rs:196` (`"initialize"` currently ignores params: store `clientInfo.name` in a new `Server.client_name: Mutex<Option<String>>` field), `src/mcp/remote.rs` (:146, :345: reject these args from remote principals; `call_in` tools.rs:305 builds a fresh `Server`, so remote callers get no client-name default), `src/cli/task.rs` claim subcommand (`--harness --session --label`; check :607-610 does not print new keys unexpectedly), `crates/shards-host/tests/host_tools.rs:755` (claim consumer)
- Test: `tests/mcp_cli.rs`, `src/cli/mod.rs` parse tests

**Interfaces:**
- Consumes: Task 2 `claim_session_with`, Task 1 `ClaimSession::parse`.
- Produces: tool args `harness`, `session`, `label`; harness defaults from MCP client info (`claude-code`, `codex`, `opencode`, `claude-desktop`, else `other:<slug>`) when `session` is given without `harness`; response JSON includes the four keys when set.

- [x] **Step 1: Write failing tests**: `remote_caller_session_args_rejected` (in `tests/remote_policy.rs`), `schema_and_instruction_budgets_hold`, `mcp_claim_with_session_returns_keys`, `mcp_claim_bad_label_error_contains_corrected_call`, `mcp_claim_harness_defaults_from_client_info`, `cli_task_claim_accepts_session_flags`.
- [x] **Step 2: Run** `cargo test -p shards --test mcp_cli claim` — Expected: FAIL.
- [x] **Step 3: Implement** schema/params and plumbing; update the claim description string (still "same-owner reclaim is a no-op"; add the session sentence). Confirm exact client-info names against a captured `initialize` from each host before pinning the map (lesson: verify observed payloads).
- [x] **Step 4: Run** `cargo test -p shards --test mcp_cli --test bundle` — Expected: PASS.

### Task 4: Guard enforcement on Claude Code and Codex

**Files:**
- Modify: `src/bin/harness/runtime.rs` (`READS` :15 gains `guide`; PreToolUse claim ~295 and `task_next` with `claim:true` get the same session check; PostToolUse claim ~504 checks `claim_harness`/`claim_session`), `src/bin/harness/hosts.rs` (host to slug)
- Test: `tests/harness_runtime.rs`, `tests/harness_native_edges.rs`

**Interfaces:**
- Consumes: Task 3 tool args and result keys.
- Produces: `fn host_slug(host: &str) -> Option<&'static str>` (`claude`→`claude-code`, `codex`→`codex`).

- [x] **Step 0: Verify** with the existing Codex fixtures (`hosts.rs` tests, `tests/fixtures/`) that a Codex PreToolUse denial reason reaches the agent. If not, record it in the spec as a Codex limit and limit step 3 to Claude Code plus PostToolUse repair evidence.
- [x] **Step 1: Write failing tests**: `claim_without_session_args_is_denied_with_exact_call`, `claim_with_foreign_session_is_denied`, `claim_with_matching_session_is_allowed_and_reserved`, `post_claim_result_must_carry_observed_session`, `label_is_not_checked_against_hook`, `guide_is_allowed_before_any_claim`, `task_next_claim_without_session_is_denied`.
- [x] **Step 2: Run** `cargo test -p shards --test harness_runtime session` — Expected: FAIL.
- [x] **Step 3: Implement** the Pre check beside `strict:true`/`claimer` (deny reason contains `shards_task_claim {task_id, strict:true, harness:"<slug>", session:"<event.session_id>"}`), and the Post equality check on `claim_harness`/`claim_session`.
- [x] **Step 4: Run** `cargo test -p shards --test harness_runtime --test harness_native_edges` — Expected: PASS.

### Task 5: `shards_guide` tool

**Files:**
- Create: `src/mcp/guide.rs`
- Modify: `src/mcp/mod.rs` (`TOOL_NAMES` 42→43; pin at :284), tool-count pins in `tests/mcp_cli.rs:340,348,352`, `tests/harness_runtime.rs:750`, `README.md:23,838`, `plugins/shards/skills/shards/SKILL.md:290`, `AGENTS.md` (the "40" at :175 and :290), the plugin manifests and both SKILL.md `allowed-tools` lists (`tests/bundle.rs:418-437` pins `2 * (TOOL_NAMES.len() - 2)`, now 82), `src/mcp/schema.rs`, `src/mcp/tools.rs`, `src/mcp/remote.rs` (`policy`: excluded remotely in v1), `src/mcp/instructions.rs`
- Test: `tests/mcp_cli.rs` (name list ~397), `tests/remote_policy.rs`, `tests/bundle.rs`

**Interfaces:**
- Produces: tool `shards_guide { topic?: "claim"|"workflow"|"install"|"skill:shards"|"skill:using-shards" }` with `Ann::ReadOnly`; `pub fn guide(topic: Option<&str>, client: &str, version: &str) -> serde_json::Value` returning `{version, topic, text, claim_template, topics}`; text built from `include_str!` of both `plugins/shards/skills/*/SKILL.md` files; `skill:<name>` returns the whole file (frontmatter included) so a host with only the MCP can use it as a skill. MCP resources/prompts are out of v1 (they change declared capabilities).

- [x] **Step 1: Write failing tests**: `guide_returns_claim_template_for_client`, `guide_unknown_topic_lists_topics`, `guide_works_without_vault`, `guide_text_matches_skill_source`, `guide_skill_topics_return_full_skill_files`, `guide_is_not_exposed_remotely`, `tool_names_include_guide_and_count_is_43`.
- [x] **Step 2: Run** `cargo test -p shards --test mcp_cli --test remote_policy --test bundle guide` — Expected: FAIL.
- [x] **Step 3: Implement** and update server instructions to say "call `shards_guide` once per session; pass `harness`, `session`, `label` on claim".
- [x] **Step 4: Run** `cargo test -p shards` — Expected: PASS.

### Task 6: Skills and docs

**Files:**
- Modify: `plugins/shards/skills/shards/SKILL.md`, `plugins/shards/skills/using-shards/SKILL.md`, `AGENTS.md` (tool count 42→43 where pinned), `README.md`, `docs/spec/` (through the `spec` skill), `docs/spec/lessons.md`
- Test: `tests/bundle.rs`

- [x] **Step 0: Use `superpowers:writing-skills`.** Run a baseline with a fresh subagent and no skill: ask it to claim a task on a given host and record whether it invents `session`/`harness`. Rewrite both SKILL.md files, rerun with the skill, and keep the wording only if the agent passes the real values. Record both runs in the spec.
- [x] **Step 1: Write failing bundle test** `skill_documents_session_args_and_guide_tool` pinning the strings `harness`, `session`, `shards_guide`.
- [x] **Step 2: Run** `cargo test -p shards --test bundle` — Expected: FAIL.
- [x] **Step 3: Update** both SKILL.md files (claim call with `harness`, `session` from the SessionStart `Session:` line, `label`), docs, and one lessons entry per failed command during the work.
- [x] **Step 4: Run** `cargo test -p shards --test bundle` and `vibe-spec validate` — Expected: PASS.

### Task 7: Desktop chip

**Files:**
- Create: `apps/desktop/src/components/agent/harness.ts`, `harness.test.ts`
- Modify: task type in `apps/desktop/src/components/task/model.ts`, `TaskRow.tsx`, `TaskBoard.tsx`, `TaskDetail.tsx`
- Test: `harness.test.ts`, `locale-surfaces.test.tsx`

**Interfaces:**
- Produces: `export function harnessBadge(task: Pick<Task,"status"|"claimed_by"|"claim_harness"|"claim_session"|"claim_label">): { slug: string; icon: string; label: string | null; sessionShort: string | null; selfReported: boolean } | null`. `null` unless `status === "claimed"` and `claim_harness` set. `icon` is a monogram (`CC`, `CX`, `OC`, `CD`, `CW`, `?`). `sessionShort` is the first 8 chars. `selfReported` is true unless slug is `claude-code` or `codex` (documented limit: a hook-less project on those hosts is also unverifiable).

- [x] **Step 1: Write failing tests**: `badge_null_without_session_keys`, `badge_null_when_not_claimed`, `badge_known_slug_monogram`, `badge_unknown_slug_generic_icon_with_raw_string`, `badge_self_reported_for_opencode`, `badge_short_session_is_8_chars`.
- [x] **Step 2: Run** `pnpm -C apps/desktop test harness` — Expected: FAIL.
- [x] **Step 3: Implement** `harnessBadge` and render the chip in row, board card and detail; label text is rendered as plain text, never HTML/markdown.
- [x] **Step 4: Run** `pnpm -C apps/desktop test`, `pnpm -C apps/desktop build`, `pnpm -C apps/desktop lint` — Expected: PASS; then check the card in the browser tool (lesson: verify visuals in the real surface).

### Task 8: Verification and issue links

- [x] **Step 1: Run** `cargo fmt --all --check`, `cargo clippy --workspace --exclude shards-desktop --all-targets --locked -- -D warnings`, `cargo test -p shards`, `cargo test -p shards-host`, `./scripts/smoke.sh` — Expected: all clean, real output shown.
- [x] **Step 2: Run** the `code-review` skill on the final diff (`backend-review` does not apply: not a DIB backend repo); fix must-fix findings and rerun.
- [ ] **Step 3: With the user's OK, comment on #113 and #110 linking the PR; record real-host evidence plan under #12.**
