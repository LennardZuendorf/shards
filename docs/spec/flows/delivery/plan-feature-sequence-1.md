---
type: flow
updated: 2027-01-01
---

# plan: Feature Sequence (1/3)

## Feature Sequence

Binary gates: a downstream feature leaves NOT STARTED only when its upstream is DONE or CLOSED (leftovers moved to issues). Units
(`feature/n`) live in feature plans only. Rows 1–13 are delivered history, condensed from the
pre-pivot plan. Their contracts live in [tech-core.md](../../tech/core/README.md) and [tech-surfaces.md](../../tech/surfaces/README.md).

| # | Feature | Deliverable | Test | Status | Starts when |
|---:|---|---|---|---|---|
| 1 | notes + tasks | `note` and `task` verb families (Python era, re-delivered in Rust) | `tests/note_cli.rs`, `tests/task_cli.rs` | DONE | — |
| 2 | daemon | Background accelerator, later **removed** by row 11 | replaced by optional `shards watch` | DONE | — |
| 3 | search | `search` verb, `indexed` wrapper, built-in BM25-lite engine | `tests/search_cli.rs` | DONE | — |
| 4 | memory | Memories space, MCP tools, session lenses | `tests/memory_cli.rs` | DONE | — |
| 5 | tasks-graph | Derived readiness, `block`/`unblock`, strict claim (exit 5), `task next` | `tests/task_dep_cli.rs` | DONE | — |
| 6 | mesh-rebrand | Historical tree-wide rename to "mesh" (superseded by row 14) | — | DONE | — |
| 7 | cli-toolset-rework | `graph`/`project` lenses, CI startup guard | `tests/lens_cli.rs` | DONE | — |
| 8 | vault-agnostic | `[core].vault_path` + permanent aliases | `tests/cli_contract.rs` | DONE | — |
| 9 | core-hardening | Lock compare-and-swaps, structured errors | `tests/race.rs` | DONE | — |
| 10 | team-awareness + agent-usability | Inbound mentions, `task append`/`release`, `session-start --team`, MCP instructions, `init` | `tests/mcp_cli.rs` | DONE | — |
| 11 | rust-rewrite | Whole `src/` and `tests/` in Rust; five spaces; no daemon | `cargo test -p shards` | DONE | — |
| 12 | note-adoption + project-envelope | `note adopt/claim/release`, `--mine`, envelope lens, `--project` filters, 40-tool parity | `tests/note_cli.rs`, `tests/mcp_cli.rs` | DONE | — |
| 13 | dashboard-tui | Read-only live TUI dashboard | `tests/dashboard_cli.rs` | DONE | — |
| 14 | shards-rebrand | Everything renamed, compat fallbacks, rewritten `docs/spec/`, README, AGENTS.md | `cargo test -p shards`, rename grep gate | CLOSED (owner, 2026-12-25): rename shipped; leftovers in [#274](https://github.com/LennardZuendorf/shards/issues/274) | — |
| 15 | task-model-v2 | v2 fields, recurrence, date/parent/section filters in CLI + MCP + schema | `cargo test -p shards`, `tests/task_fields_cli.rs` | CLOSED (owner, 2026-12-25): v2 fields, recurrence and filters shipped; core `[[members]]` done with [#275](https://github.com/LennardZuendorf/shards/issues/275) | — |
| 16 | desktop-app | `shards-host` + Tauri shell + UI prototype (Inbox, Today, Upcoming, Waiting on me, Completed, Projects list/board/table with project management, Table and Board layouts with multi-level grouping, multi-sort, filter queries and saved views (task-table-views: DONE, see [R43 and R44](../../features/desktop-app/product.md) and the [engine decision](../../decisions/task-views-engine.md)), Labels, Search, Agents, Memories, Scratchpads, Notes, ⌘K, quick add, detail pane, live refresh) | `cargo test -p shards-host`, `pnpm -C apps/desktop test` | CLOSED (owner, 2026-12-25): app shipped; leftovers and the unrun acceptance in [#276](https://github.com/LennardZuendorf/shards/issues/276) | — |
| — | shared vault daemon | One packaged `shards-daemon` for UI, CLI and local MCP | [Cross-surface acceptance](plan-resident-core-rollout.md#local-delivery-gates) | STRATEGY APPROVED; resident-service code and partial CLI routing exist; full local milestone open | Build on the existing host, CLI and desktop paths. The [hub](../../decisions/hosted-hub.md) does not forward to this daemon. |
| 16p | private-remote-mcp | [Private MCP adapter + local Rust gateway](../../tech/surfaces/tech-surfaces-private-remote-mcp-1.md#private-remote-mcp), actor/space grants | [receipt](../../../research/private-remote-feasibility.md), [deployment acceptance](plan-private-mcp-deployment-acceptance.md#private-mcp-deployment-acceptance) | DONE (local source only) | After feature 13; real Vercel topology PASS before release |
| 16r | release-pipeline | Tested CLI/MCP and desktop candidates, custom Homebrew tap payload, prepared server release workflow | [per-unit evidence](../../features/release-pipeline/plan.md) | IMPLEMENTED; v0.5.1 is the latest published release. v0.7.0 never published and its tag is not on `main`; next release 0.8.0 | Explicit plan approval; distribution brought forward from AP8 at owner request; no server image is published |
| 16b | brand-v3 | Brand v3 rollout: [design system](../../tech/design-system/README.md) tokens, Geist, Shards icons, mark R7.1, agent identity, [CLI terminal styling](../cli/product-cli-tty-styling.md), `[[members]] avatar`; follow-up (2026-12-05): shard icons for projects and views, [empty-state art](../../tech/design-system/design-empty-states.md), carnelian budget | `pnpm -C apps/desktop test`, contrast test, `cargo test -p shards` | ACTIVE (owner-approved 2026-12-04; follow-up 2026-12-05) | — |
| 16h | shards-hub | [Self-hosted container hub: always-on MCP, task sync, Todoist and `shards setup`](../../decisions/hosted-hub.md) | `cargo test -p shards-server`, `task e2e` | ACTIVE. Owner Fly.io deployment passed initial sync and MCP checks. Complete the remaining hub acceptance before retiring the private gateway | Owner approval 2026-12-28; runs before the dogfood gate |
| 16c | memory-adoption | Evaluate when agents save and recall, then improve instructions and per-agent separation. | [Proposed evaluation cases](../../../research/proposals/memory-adoption.md#evals) | DESIGN | Establish a baseline before changing instructions. Decide per-agent separation before accepting [hub memory sync](../../decisions/hosted-hub.md). |
| 16d | workspaces | [One workspace and independent agent environments](../../decisions/agent-workspaces.md) | Change the agents path and verify discovery and stable ownership without moving workspace records or touching Notes. | — | Feature plan approval |
| 16e | agent-wakeup | In-app steps and a default prompt for externally scheduled agent routines | Setup starts no work | — | Plugin MCP registration works |
| 16a | agent-ui | [Native ACP execution](../../decisions/agent-execution.md), chat, setup, CLI, guides and README | Switch harnesses without losing ownership. Verify [assignment, review and recovery](../../decisions/agent-runs.md). | — | After 16d, daily hub use and feature plan approval |
| 17 | app-polish | First: friction in daily use, onboarding, updater (no signing: owner will not get an Apple Developer account). Later: AP1, AP2, AP4–AP9 and AP12 (tray and reminders, global quick add, calendar, importers, Homebrew, task links) | `pnpm -C apps/desktop test` | ACTIVE (owner, 2026-12-25) | Now; the earlier Now-exit gate is lifted |
| 18 | sync | Sync API beyond the hub's task sync in `shards-server` + daemon-side sync client controlled from app and CLI; personal multi-device | `cargo test -p shards-server` | NOT STARTED (16h delivers task sync; what remains here is an open owner decision) | same as 17 (runs beside 17, exception below), and K20 met at the Now exit review; otherwise re-scope (self-host-first or capture-first) and record it in [product-roadmap.md](../../concepts/roadmap/README.md) § Decision log |
| 18b | billing | Paddle checkout, Personal Sync plans, 14-day trial, entitlement checks, cancel/downgrade, dunning | `cargo test -p shards-server` | NOT STARTED | 18 reaches beta; DONE before 18 is DONE |
| 19 | remote-mcp | OAuth AS, PATs and account scopes for the `shards-server` MCP endpoint | `cargo test -p shards-server` | NOT STARTED | after 16h, and feature 18 completion for the paid hosted release |
| 19b | capture | Email-to-task, capture + review PWA (Today, Upcoming, Inbox; complete, reschedule, quick add), iOS Shortcut | TBD in feature spec | NOT STARTED | 18 DONE |
| 20 | multiplayer | Workspaces, roles, invites, shared projects, comments, mentions, activity feed, presence | TBD in feature spec | NOT STARTED | 19 DONE, 19b DONE and paying Personal Sync subscribers at the KPI K9 threshold |
| 21 | web-mobile | Full web client, native mobile apps, push reminders (target Q4 2027) | TBD in feature spec | NOT STARTED | 19b DONE |
| 22 | integrations | Calendar sync, GitHub/Linear bridges, webhooks | TBD in feature spec | NOT STARTED | 20 DONE |
| 23 | e2ee | Per-workspace E2EE (no remote MCP for those workspaces) | TBD in feature spec | NOT STARTED | 20 DONE |

**Local-agent-harness parallel arc.** DONE for native source and packaging on 2026-10-31;
the [persistent contract](../../tech/surfaces/tech-surfaces-local-agent-harness-1.md#local-agent-harness) and
[verification record](../../../research/local-agent-harness/2026-10-31-native-agent-harness-verification.md)
replace its transient designs/plans. This source closure does not reorder rows 14–23,
authorize remote deployment or establish candidate hook execution. Activation remains
separately gated below.

Parent: [Section index](README.md).
