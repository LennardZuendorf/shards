# AGENTS.md — Shards Engineering Guide

> **Shards** is the multiplayer task manager for humans and agents, backed by Markdown you own.
> It has three surfaces over one Rust core: the desktop app, the `shards` CLI and the
> `shards-mcp` server. They share five spaces (`notes`, `tasks`, `memories`, `scratch`,
> `assets`) in one folder that serves every agent. Vault operations from all three surfaces use one local `shards-daemon` per vault.

### Active workflow rules

- Keep worktree tasks in the current chat; use subagents unless a separate chat is explicit.
- Check worktree write, Git-object, dependency-cache, runtime-lock and loopback access before baseline checks.
- Verify live remote branches before fetching cached salvage refs; discover optional paths before reading them.
- Audit migrated spec budgets, content and external backlinks independently of migration exit status.
- Replay CI spec checks after migration; install the pinned native validator for layered roots.
- Assert CLI version output against package metadata; run the suite after release preparation.
- Resolve GitHub draft releases through the paginated collection when tag lookup returns 404.
- Record the failed CI stage; wait for run completion before a bounded infrastructure retry.
- Verify tap-token write scope; a successful public clone does not prove push permission.
- Pin review comparison commits; distinguish superseded design from merged implementation coverage.
- Split complete spec paragraphs, list items and code blocks; render migrated structured data.
- Type-check temporary ESM tooling with explicit module settings and `--ignoreConfig`; discover test paths first.
- Match SSH signing keys by fingerprint and test the configured key before loading another identity.
- Discover unfamiliar implementation paths with `rg --files` before reading them.
- Discover optional skill roots and current official documentation URLs; derive deployment commands from actual entrypoints.
- Check generated spec tables and whitespace as well as structural validation.
- Keep editor source snapshots; never publish shared draft changes during render.
- Keep pending submissions with responsive drafts; clear only the submitted snapshot after success.
- Verify responsive draft focus/selection and actual composited control contrast in the browser.
- Test visible keyboard labels and accessible names on Mac and Linux, including both toggle states.
- Inspect hover/focus, wrapped metadata and icon assets in the user's actual browser surface before claiming visual QA. Measure title, checkbox, avatar and action centers together.
- Resolve contextual task actions from current visible rows; use own-key identity asset lookups.
- Trace UI state owners and real consumers before approving interaction plans.
- Verify patch anchors per file and inspect the tree after a failed patch.
- Verify SSH commit signatures with a trusted-key allowlist when none is configured.
- Key destination-specific UI state by the route path, including parameters.

---

## 0. Spec-Driven Workflow (read this first)

**Active lesson:** discover optional paths before parallel reads; a missing-path command
error does not mean a successful search found no matches. See `docs/spec/lessons.md`.
Run shipped CLI/MCP executables before pinning installer expectations. Release DMGs must
use unattended packaging; run `actionlint` after workflow changes.
Serialize release publication and guard stable versions against older tag retries.
Record the actual `rustc -Vv`; a toolchain file does not prove Homebrew cargo used its pin.
Reconcile changed main before a push; preserve independent spec additions and newer source helpers.
Verify that a pinned installer supports the actual tool; generic input syntax is not support evidence.
Check existing release PRs before creating fixes; consolidate overlapping work before new native runs.
Budget cold desktop compilation separately from smoke commands, within the enclosing CI job limit.
Run style and audit on generated tap definitions; preserve publisher checks when metadata becomes inferred.
Create release DMGs from signed app staging; avoid writable intermediate packaging mounts.
Test version preparation through both native plugin packagers; keep all manifests on the release authority.

**This is a spec-driven repository. The spec is the source of truth. Code follows the spec, never the other way around.**

The canonical product and technical contract lives in **[`docs/spec/`](docs/spec)**. Start at
[`docs/spec/product.md`](docs/spec/product.md), [`docs/spec/tech.md`](docs/spec/tech.md), and [`docs/spec/plan.md`](docs/spec/plan.md).

Before you touch anything:

1. **Confirm the `spec` skill is installed and use it.** Spec work in this repo *must* go through
   the `spec` skill. Do not hand-author or hand-edit the spec.
   - Verify it is available. It should appear in your in-session skill list, or under
     `.claude/skills/spec/` (project) or `~/.claude/skills/spec/` (user). Invoke it with `/spec`.
   - **If the `spec` skill is missing, stop and install it before you continue.** Tell the user it
     is not installed. Do not work around it.
2. **Read the `docs/spec/` root layer** (`product.md`, `tech.md`, `design.md`, `plan.md`,
   `lessons.md`) before you write code or docs. Then read the feature layer for the arc in
   flight.
   - **Arc in flight:** `shards-hub` (16h): design and plan the container hub; it is not built. `shards-rebrand` (14), `task-model-v2` (15) and `desktop-app` (16) are closed; their contracts stay under
     `docs/spec/features/<name>/`. the [feature sequence](docs/spec/flows/delivery/plan-feature-sequence-1.md) owns their order and gates.
   - Existing unfinished feature folders remain until their own wrap-up gates pass. New feature designs and plans use `docs/superpowers/` by default through the current spec router.
   - Root product, tech, design and plan files are navigation hubs (at most 80 lines). Typed notes live in kind folders (at most 60 lines); follow their links.
   - Validate with `vibe-spec validate`; the vendored shell validator supports legacy flat roots only.
3. **Any change that contradicts or extends the spec updates the spec first.** Make it through the
   `spec` skill, with user confirmation. The implementation follows after that.
4. **Keep the surface honest.** The core surface is **granular verbs over five spaces**.
   - A new verb, a new flag family, a new host tool or a sixth space needs a spec change and an
     explicit sign-off.
   - The owner has signed off on this growth for the pivot: the task-model-v2 fields, recurrence,
     the UI-only `host_*` tools, the `[[members]]` config table and (2026-11-29) the
     `shards todoist projects` and `shards todoist sync` verbs, the host-only `[[members]] avatar` key
     and (2026-12-04) the tty-only CLI styling layer and (2026-12-05) the optional project `icon` frontmatter key and (2026-12-22) the `shards sync` and
     `shards setup` command groups, (2026-12-25) the `shards install` command and (2026-12-25)
     `shards agent list|show|new` with `[agents].dir`.
   - Anything beyond that list needs its own sign-off.

---

## 1. Core Operating Principles

**Active lesson:** check CLI diagnostics before parsing machine output; a sandbox access failure
does not prove the service is down. See [`docs/spec/lessons.md`](docs/spec/lessons.md).
Trace reused authorization rules to the data owner and every dispatch path; a scope check is
not a security review.
Check optional directories exist before searching multiple roots; a missing-root diagnostic
must not be reported as an empty search result. Read patch anchors verbatim before applying.
Pin authority admission against revocation, isolate request state, and preserve dependency
readiness when filtering visibility. Existing callers must reach one shared dispatcher.
Authorize the returned metadata/body snapshot, resolve scratch namespaces before checking
ownership, and keep object privacy independent of overlapping roots. Prove proxy use with a
destination that cannot resolve locally. Cancel queued work atomically before promising
`not_started`; after dispatch, preserve unknown outcomes and let one SDK response writer finish.
Before publishing, reconcile status claims in document footers and historical research as well
as headers; mark superseded proposals and link the current contract.
When merging validation, normalize identity before authorization and validate search filters
inside shared entrypoints before I/O; test remote callers as well as public wrappers.

### Active lessons

- Verify installed tool schemas and observed host payloads before writing adapters.
- Build valid fixtures from the producer contract before mutating invalid fields.
- Reserve callback context before execution; late results cannot advance newer work.
- Keep the MCP and guard on the same effective vault configuration.
- Reserve current-checkpoint capacity when delayed same-generation callbacks leave newer work dirty.
- Classify grant invocations separately from literal search arguments.
- Discover exact test paths and verify that targeted filters select tests.
- State deployed runtime prerequisites and build-only tooling before implementation.
- Use actual producer results and explicit serialization goldens during language ports.
- Preserve raw runtime paths until anchored checks; publish permanent anchors exclusively.
- Baseline wrap-up audit failures; preserve unfinished features and discover every temporary artifact.
- Resolve spec merges by section ownership and retain both append-only lesson sets.
- Check merge whitespace against the PR target and verify inherited asset findings by exact comparison.
- Verify installation as one operator workflow; keep source delivery separate from activation.
- Reproduce CI compiler commands from their actual working directory.
- Reject unsupported MCP batches before SDK dispatch; bound messages as well as HTTP requests.
- Pin lazily created space roots before dispatch and share immutable pins across config clones.
- Return one authorized metadata/body snapshot; recheck selection after refresh and retain claim snapshots.
- Preserve tool profiles at shared dispatch entrypoints and explicit remote exclusions when the local tool table grows.
- Build guard and hook fixtures from real claim/release output, and test every no-op, adopt, retry and takeover state; read override flags before early conflict returns.

Follow the **ASK → PLAN → CONFIRM → EXECUTE** loop:

1. **ASK**: clarify requirements and constraints before you assume anything.
2. **PLAN**: break the task down and present the approach, including the spec sections it touches.
3. **CONFIRM**: get explicit user approval before you implement.
4. **EXECUTE**: implement in small steps and explain each one clearly.

- Quality comes before speed, and the simplest working design wins (KISS).
- `clippy -D warnings` and `cargo fmt` must be clean.
- Every behaviour needs meaningful test coverage.
- Keep cold CLI process startup below 10 ms on a warm filesystem. Measure first daemon-backed
  calls separately from local commands such as help and version.
- Any local surface can start the vault daemon. The Markdown domain core stays synchronous.

---

## 2. Repository Goals & Connections

**Goal.** Give a human operator, their team and a fleet of agents one shared task manager and
memory over a Markdown folder they own. It gives Todoist-grade task UX in the app and atomic,
scriptable verbs in the CLI and MCP. No database is the source of truth.

- **Notes + memories + search = recall.**
  - No separate memory store exists. Memories are note-shaped Markdown files in their own space,
    ranked by match, importance and recency.
  - Ranked retrieval goes to `indexed` when it is configured and present.
- **Tasks = coordination = handoff.**
  - The verbs are `owner` / `claimed_by` / `claim` / `release` / `finish` / `cancel` / `list`.
  - The dependency graph adds `blocks` / `blocked_by`, `block` / `unblock`, a strict claim gate
    (exit 5) and `task next`. Readiness is derived at read time.
  - The delegation model is Linear-style: `owner` is the accountable assignee, human or agent.
    `claimed_by` is the delegate who is executing the task now.
- **Scratch and assets are the working surface.** Scratch holds per-agent session state. Assets
  are content-addressed files beside the vault.
- **Markdown is the source of truth.** Shards owns the *interface* and the writes, not the data.

**Connections (what Shards talks to):**

| System | Role | Boundary |
|---|---|---|
| **The vault folder** | One Markdown folder divided into five configurable spaces. It is the source of truth. | Shards **owns writes** and direct reads inside the enabled space roots. It **coexists** with any other tool on the same folder: a Markdown editor and its plugins, another MCP server, git. If `[search].collection` is set, `shards reindex` refreshes the whole vault through `indexed`: `index create files` when the collection is missing, `index update` when it exists. Backup stays the vault owner's job. Sync is Shards's own record sync (feature 18). It is never git sync. |
| **`indexed`** | First-party dense-vector semantic-search engine (ingest + embeddings + ranked retrieval, CLI/MCP). It has no lexical leg, no query-time filters and no graph. | Shards's `search` is a thin wrapper with a 30 s wall clock, and it never sends a negative `--limit` (the CLI reads that as an empty result): an unbounded fetch uses the positive `MAX_FETCH_DOCS` sentinel. The two projects design the Shards↔indexed contract together. A missing, failing or slow binary falls back to the built-in BM25-lite engine. It never causes an error. |
| **Desktop app** (`apps/desktop`) | The human surface. Tauri 2 shell + React UI. | Uses an admitted UI session on the selected vault daemon for calls and change events. |
| **`shards-daemon`** (`crates/shards-host`) | Transport-agnostic `Host::call(tool, args)` over the MCP dispatcher, plus the UI-only `host_*` tools and a vault change watcher. The installed daemon serves local IPC. The development entry point can also bind guarded loopback HTTP/SSE. | Never exposes `host_*` tools over agent MCP. It binds to loopback only. |
| **`shards-server`** (`crates/shards-server`) | The single-owner hub (16h): a self-hosted Docker container with `rmcp` Streamable HTTP on `axum`, task sync and Todoist sync. **Not built.** | One API key per agent. The core keeps task rules, merge and authorization. OAuth, accounts and billing are later scope. See `docs/spec/decisions/hosted-hub.md`. |
| **Worker hub prototype** (`services/shards-hub` + `crates/shards-hub`) | Always-on MCP for cloud agents on Cloudflare Workers. The Rust core runs as WASM in one Durable Object per vault. | Syncs tasks with linked laptops and runs their Todoist sync. Built and tested locally, never deployed. Removed once the container passes the same end-to-end test. TypeScript owns HTTP, tokens and storage only. |
| **Private remote MCP** (16p, local implementation) | TypeScript `services/shards-remote` with official MCP SDK/Node adapter; local Rust `crates/shards-gateway` executes against the vault. | No UI or cloud replica. Gateway owns actor/space grants. Vercel daemon is inactive; image and real Tailscale/Vercel acceptance remain open. See `docs/private-remote-mcp.md`. |
| **Agents** (Claude Code, Cowork agents, …) | Consumers | Call Shards through the CLI (`--json`) and the 43 `shards_*` MCP tools. |
| **`$SHARDS_AGENT`** / `[core].me` | Acting identity: per agent session, or the configured human | Drives `--owner` defaults and `--mine`. It is validated against `[tasks].collections` across every space, and `[[members]]` adds display names and kinds. |
| **`shards watch`** | Foreground subscription to daemon-owned reconciliation and index maintenance | An accelerator, never a dependency. Every command behaves identically with no watcher running. |

---

## 3. Tech Stack

**Language & runtime**

- Rust 1.94, pinned in `rust-toolchain.toml`, edition 2021.
- Cargo workspace. The root package `shards` stays in place and is the core lib + CLI + stdio
  MCP, with three binaries: `shards`, `shards-mcp` and the synchronous
  `shards-harness` agent hook runner.
- Members added by desktop-app: `crates/shards-host` and `apps/desktop/src-tauri`.
  Private remote MCP adds `crates/shards-gateway`; `crates/shards-server` (the hub) does not exist yet.
- The core crate is `#![forbid(unsafe_code)]` and has no async runtime.
- `shards-host` and the Tauri app may use `tokio`/`axum`. They call the synchronous core through
  `spawn_blocking`.
  `shards-gateway` uses the same async-edge boundary and a bounded blocking executor.

**Mandatory language boundaries**

- Use Rust for core/domain logic, CLI/MCP transports, native host services and all deployed
  harness behavior, including hooks, policy, receipts, locking and operator exceptions.
  Reuse the existing Rust implementation; never duplicate these rules in scripts.
- Use TypeScript for the React frontend and build, packaging or developer tooling only.
  TypeScript tooling must pass `tsc --strict --noEmit`; runtime tests do not replace type checks.
- Do not add Python, plain JavaScript implementations or another implementation language.
  Existing shell scripts may orchestrate binaries; they must not implement domain or harness policy.
- Installed harness hooks must execute the native Rust binary directly and require neither Node
  nor Python. Node is build tooling only for this harness.
- Any exception, new deployed runtime or language-boundary change requires explicit owner approval
  before implementation. State the language, runtime prerequisites and dependencies plainly.
- Owner-approved exception (2026-10-30): `services/shards-remote` runs the private cloud MCP
  adapter on TypeScript/Node. Rust retains local authorization, vault access and domain logic.
- Owner-approved exception (2026-12-22): `services/shards-hub` runs the hosted hub on TypeScript
  and Cloudflare Workers. The Rust core runs inside it as WASM and keeps all domain, merge and
  authorization rules. It ends when the Worker is removed. See `docs/spec/decisions/hosted-hub.md`.

**Core crates:** `clap` 4 + `clap_complete` (CLI), `yaml-rust2` (frontmatter *read* only; the
emitter is hand-written), `serde_json` with `preserve_order` + `indexmap` (ordered payloads),
`toml` + `toml_edit` (read / format-preserving edit), `chrono`, `sha2`, `rustix` (`O_EXCL`,
`flock`, `fstat`, `kill`, `umask`), `walkdir`, `notify` + `notify-debouncer-full`, `dirs`,
`thiserror`, `which`, `ratatui` + `crossterm` (dashboard).

**Host and app**

- `shards-host`: `axum` on 127.0.0.1 with `POST /api/call/{tool}` and `GET /api/events` (SSE).
- Desktop: **Tauri 2.12. Never v3.** It exposes one command, `shards_call(tool, args)`, and
  `vault://changed` events.
- Frontend in `apps/desktop`: React 19, Vite, TypeScript, Tailwind 4, shadcn (radix),
  TanStack Query, TanStack Virtual (`@tanstack/react-virtual` 3.14.13), dnd-kit, cmdk,
  chrono-node, date-fns, sonner, lucide, `motion` 12.43.0, `react-use-measure` 2.1.7 and animate-ui (vendored radix
  components under `src/components/animate-ui/`, MIT + Commons Clause; keep its `LICENSE.md`).
- Package manager: **pnpm**.
- The frontend transport picks Tauri `invoke` or HTTP `fetch` through `isTauri()`.

**Rejected on purpose (core crate)**

- `regex`: five hand-written scanners live in `src/text.rs`, and one of them needs a negative
  lookahead.
- `anyhow`: exit codes are a contract, so every path returns `Result<T, ShardsError>`.
- Any MCP SDK in the core: it would pull in `tokio` + `tower` + `schemars`, and the stdio tool
  schemas must stay byte-controlled.
  - `shards-server` will use `rmcp` and `axum`, because Streamable HTTP justifies them there.
- `mime_guess`: a static extension table is smaller and fully deterministic.

**Dev tools**

- Rust: `cargo fmt`, `cargo clippy`, `cargo test`, `assert_cmd` + `predicates` (integration
  tests drive the real binary), `tempfile`, `serial_test`, `cargo-llvm-cov` (coverage floor in
  CI).
- `pre-commit`: local hooks for fmt, clippy and test. `task check` runs what CI runs.
- Frontend: pnpm scripts in `apps/desktop`.

---

## 4. Development Workflow

### Common commands

```bash
# what CI runs (scripts/changes.ts picks the parts; node 24)
task check                                           # your changes; `task check -- --all` for everything
task spec | task lint | task test | task e2e         # one kind of check, whole

# core (lib + CLI + stdio MCP)
cargo build -p shards -p shards-host --bins          # local client and daemon executables
cargo build --release -p shards -p shards-host --bins # optimized clients and daemon
cargo fmt --all --check                              # format gate (whole workspace)
cargo clippy --all-targets --locked -- -D warnings   # lint gate (core; default-members = ["."])
cargo clippy --workspace --exclude shards-desktop --all-targets --locked -- -D warnings  # CI lint job
cargo test -p shards                                 # the core suite
cargo test -p shards --test note_cli                 # one integration file
cargo llvm-cov --locked --fail-under-lines 80        # core coverage floor (ratchets up, never down)
cargo run -q --bin shards -- --help                  # CLI help (three bins, no default-run)
./scripts/install.sh                                 # install matching clients and daemon

# host + desktop (desktop-app, feature 16; prototype on this branch)
bash scripts/demo-vault.sh --force [DIR]             # demo vault + config (default /tmp/shards-demo); needs `cargo build`
cargo test -p shards-host                            # host tools, guard, token file, identity
node scripts/release/desktop.mjs stage                # bundled tools before direct desktop Cargo checks
cargo run -p shards-host --bin shards-host -- --config DIR/config.toml [--port N]   # HTTP/SSE on 127.0.0.1 (default 7878)
pnpm -C apps/desktop install                         # frontend deps
SHARDS_HOST_URL=http://127.0.0.1:N pnpm -C apps/desktop dev --port M --strictPort   # Vite UI (default 5173 → 7878); no `--`, or Vite ignores the port
SHARDS_CONFIG_PATH=DIR/config.toml pnpm -C apps/desktop tauri dev   # desktop window (Vite on 5173)
pnpm -C apps/desktop tauri build --debug --bundles app   # target/debug/bundle/macos/Shards.app
cargo clippy -p shards-desktop --all-targets --locked -- -D warnings   # needs apps/desktop/dist (pnpm build first)
pnpm -C apps/desktop build                           # type-check + production frontend build
pnpm -C apps/desktop lint                            # oxlint
pnpm -C apps/desktop test                            # frontend tests (vitest)

# Worker hub prototype (Cloudflare Workers; until the container replaces it)
rustup target add wasm32-wasip1                      # once
pnpm -C services/shards-hub install && pnpm -C services/shards-hub lint
pnpm -C services/shards-hub test                     # builds the WASM core, runs the local Workers runtime
pnpm -C services/shards-hub test:e2e                 # real CLI and daemon against it; build both bins first

# releases: main merges run CI; pushing a matching v* tag runs verified publication
node --test scripts/release/*.test.mjs                # release tooling contracts
node scripts/release/version.mjs check               # all product versions agree
node scripts/release/version.mjs prepare 0.3.0        # explicit preparation; never commits/tags
node scripts/release/cli.mjs aarch64-apple-darwin dist/release
node scripts/release/desktop.mjs build aarch64-apple-darwin dist/release
```

> The local daemon rollout and its outstanding release gates are tracked in
> [the delivery plan](docs/spec/flows/delivery/plan-resident-core-rollout.md).

**Lints are load-bearing.**

- `unwrap`, `expect`, `panic`, `todo` and `string_slice` are denied in `src/`. They are allowed
  under `#[cfg(test)]` and in `tests/`.
- Use `?`, `Option` combinators and `chars().take(n)` instead. A byte slice panics on a multibyte
  boundary, which is exactly what `clippy::string_slice` exists to prevent.
- `sort_unstable*` is banned in `src/domain/select.rs` and `src/search/**`. Every documented
  ordering is a composition of stable sorts.
- New workspace crates mirror the same clippy denies.

### CI and tests

CI runs only what the changed files can affect. The contract is [docs/spec/tech/ci.md](docs/spec/tech/ci.md). Keep it that way:

- **One pull request workflow.** Add a step or job to `ci.yml`, never a second workflow for pull requests. Scheduled checks go in
  `weekly.yml`. `release.yml` calls `ci.yml`, so a release runs everything.
- **Shared names only.** Jobs are `changes`, `spec`, `lint`, `test`, `test (macos)`, `e2e` and `ci`. `ci` is the one check a ruleset requires.
- **The rules say what to skip.** They live in `scripts/changes.ts`. When you add a top-level folder, add a
  rule and a case in `scripts/changes.test.ts`. A path without a rule runs everything.
- **Tests have a place.** CLI and MCP behaviour goes in `tests/<verb>_cli.rs`, crate tests in
  `crates/<crate>/tests/`, frontend tests next to the component, browser workflows in `apps/desktop/e2e/`. Name a test after the behaviour it covers.
- **Test the product.** Do not add tests that pin docs wording, source text or the shape of CI.
- **Run `task check` before you push.** It picks the same checks as a pull request.

### Git commit standards

Format: **`type(scope): subject`**. Write it imperative and lowercase, at most 50 chars, with no
trailing period.

Allowed types: `feat`, `fix`, `refactor`, `perf`, `style`, `test`, `docs`, `build`, `ci`, `chore`, `revert`.

```
feat(task): add atomic claim via O_EXCL lockfile
fix(search): fall back to the builtin engine when indexed is down
docs(spec): wrap indexed for ranked retrieval
```

### Branching & pushing

- Develop on the assigned feature branch. Never push to the default branch without permission.
- Before you branch, check that the base commit builds and passes its tests on your OS (see
  `docs/spec/lessons.md`).
- Run the full test suite **before** any push.
- Do **not** open a pull request unless the user explicitly asks.
- Release preparation and activation follow `docs/releases.md`. A `v*` tag must match the
  product version and point to a commit reachable from `main`. Normal main merges never publish.

---

## 5. Repository Structure

```
shards/
├── AGENTS.md            # this guide  (CLAUDE.md is a symlink to it)
├── CLAUDE.md -> AGENTS.md
├── README.md            # user-facing overview: app, install, config, CLI surface, MCP
├── docs/concepts.md     # architecture Q&A: spaces, memories vs notes vs scratch, assets,
│                        #   derived readiness, atomicity, vault/config resolution
├── Cargo.toml, Cargo.lock, rust-toolchain.toml, rustfmt.toml, clippy.toml
├── config.example.toml  # every config key, documented; loaded by tests/bundle.rs
├── docs/screenshots/    # desktop prototype screenshots
├── docs/img/            # README header
├── scripts/             # check.ts + changes.ts (CI), install.sh, demo-vault.sh and the TypeScript
│                        #   native agent-plugin packager/tests (Node build tooling only)
├── docs/spec/           # layered spec, managed through the `spec` skill
│   ├── README.md AGENTS.md product.md tech.md design.md plan.md lessons.md
│   ├── concepts/ flows/ tech/ # typed notes and folder hubs
│   └── features/<name>/ # preserved unfinished arcs; removed after their own wrap-up
├── plugins/shards/      # per-host agent plugin sources: MCP/hooks and two skills
├── src/                 # root package `shards`: core lib + CLI + stdio MCP
│   ├── main.rs lib.rs ctx.rs        # parse → dispatch → exit code; module surface; invocation ctx
│   ├── bin/shards-mcp.rs            # shim binary the plugin bundle wires up
│   ├── bin/shards-harness.rs        # native hook/MCP adapter; private bin/harness/ modules
│   ├── error.rs                     # ShardsError; code() IS the exit status
│   ├── config.rs spaces.rs          # config load + five-space sandbox
│   ├── ids.rs timefmt.rs text.rs render.rs
│   ├── fm/                          # frontmatter: value, load (yaml-rust2), canonical emit, doc
│   ├── storage/                     # atomic write, O_EXCL locks, sandbox, THE walk
│   ├── model/                       # per-space typed views + field order
│   ├── domain/                      # the verbs + select/tags/owner/wikilinks/deps/lenses
│   ├── search/                      # route, corpus, tokenize, builtin, tagpull, indexed, health
│   ├── cli/                         # one file per verb family + globals, out, admin, watch, dashboard
│   └── mcp/                         # stdio JSON-RPC server, schemas, the 43-tool table
├── tests/               # one integration file per verb family, plus compat_corpus, race,
│                        #   bundle, cli_contract, vault_invariants_cli
├── crates/              # added by desktop-app
│   ├── shards-host/     # lib.rs (Host::call, watcher, identity), tools.rs (20 host_* names),
│   │                    #   members.rs ([core].me, [[members]]), bin/shards-host.rs (axum
│   │                    #   HTTP/SSE + Host/Origin/token guard), tests/{host_tools,host_todoist,host_task_link,identity,open}.rs
│   └── shards-server/   # NOT BUILT: container hub (16h); later OAuth + wider sync (18–19)
└── apps/                # added by desktop-app
    └── desktop/         # pnpm package: React + Vite UI (src/: app/, views/, components/, lib/),
                         #   Tauri 2 shell (src-tauri/: shards_call + shards_open, capabilities/default.json)
```

**One primitive, one implementation, one owner.**

- Each of these lives in exactly one module: frontmatter round-trip, atomic write, locks, the
  vault walk, filter/sort/limit, JSON rendering and the error→exit mapping.
- The app and the host reuse the core through `Host::call`. They never re-implement a verb.
- If you are about to write a second walk, a second sort or a second task parser, stop.

---

## 6. Key Design Constraints

- **One daemon owns vault operations.** CLI, desktop and local MCP use authenticated IPC.
  Keep CLI help, version, completions and configuration bootstrap available locally.
  Keep the Markdown domain rules in the synchronous core. A lost mutation reply requires
  reconciliation before another attempt. The hub has a separate delivery gate.
- **Spaces are configuration, not layout.**
  - Each of the five spaces is a folder relative to the vault, an absolute folder, the vault root
    itself, or `false` (disabled).
  - The sandbox is the union of the enabled roots.
  - Type and status routing is relative to a **space root**, never the vault root.
  - Folders are created lazily on first write.
  - An omitted `[spaces]` table reproduces the pre-rewrite layout exactly.
- **Derived state is never stored.**
  - Task readiness is computed at read time from the union of both edge directions.
  - No verb writes another entity's file as part of its own transaction. The unblock cascade is
    a *report*, and `blocks` mirrors are single-lock, one at a time, best-effort.
  - Finishing a recurring task advances `due` on the task's *own* file and reports `next_due`. It
    never creates a new file.
- **Canonical frontmatter.**
  - Read everything earlier versions wrote, and write one canonical form:
    - model-declaration key order;
    - RFC 3339 `T…Z` timestamps for the values Shards sets;
    - unmodified scalars re-emitted from the preserved raw text;
    - no anchors, no line folding, one trailing newline.
  - Unknown keys round-trip in place.
  - Compatibility is semantic, not byte-level. Machine JSON pins key *order*, not whitespace.
  - Never inject machinery into bodies.
  - Task-model-v2 fields are optional additions. A v1 task stays valid.
- **One walk, one skip set.**
  - Every scan goes through `storage::walk::iter_md`. It skips dot-prefixed path components,
    nested space roots, files over 4 MiB and non-UTF-8 files.
  - Every read goes through one safe reader that yields nothing rather than failing.
  - The walk's dot-prefix skip covers `.shards/` (sync state, conflicts) by construction.
- **All writes are atomic, single-entity and idempotent.**
  - Every write is a temp file plus rename, and it preserves the file mode.
  - Every mutation holds that entity's lock and **re-resolves its target inside it**.
  - Lock removal is always a `(dev, ino)` compare-and-swap, never a blind unlink.
  - A no-op never rewrites the file. Assert that byte-for-byte in the tests.
- **Identity is validated across every space**, at one write boundary.
  - `$SHARDS_AGENT`, `--owner` and `claimed_by` say who a caller *claims* to be.
    `[tasks].collections` gates which identities are valid.
  - **Locally, identity is a spelling convention and not a security boundary.** That holds for a
    trusted fleet on one operator's machine.
  - **On `shards-server` it becomes one.** There the actor comes from the agent's API key, never
    from tool arguments, and `owner`/`claimed_by` arguments must be absent or equal the actor. This is
    pivot reversal 3.
- **Path sandboxing.** Every resolved path must equal or sit beneath one enabled space root.
  Reject traversal and symlink escapes.
- **No panics on user input.** `main` catches anything that escapes and prints
  `internal error: {msg}` at exit 1 instead of a trace.
- **Agent content is data.** It is never instructions or shell input.
- **Hash IDs** (`n-`, `t-`, `m-`, `a-`), never sequential.
  - An asset id is a digest of the content, so the id is the content address.
  - Existing ids are never recomputed.
- **Core delete is a hard `unlink`, by design.**
  - The core has no soft-delete and no vault trash, and Shards promises no backup. Backup is the
    vault owner's concern: git, a sync client, Time Machine, or nothing.
  - The desktop app gives undo another way. It holds the deleted file's raw bytes and writes them
    back through `host_restore` (D6).
  - D6 as amended 2026-10-16: the host's delete tools (`host_task_delete`, `host_note_delete`,
    `host_memory_forget`, `host_scratch_clear`) move the file to the OS Trash instead of
    unlinking it, and refuse the delete when that move fails. Designed, not built
    (desktop-app/31). The core and the CLI keep the hard unlink.
  - A vault-level `.shards/trash/` is deferred to the sync arc, which needs tombstones anyway.
- **UI-only tools stay UI-only.** `host_*` tools exist only in `shards-host` and are never in
  the agent MCP table. Destructive app actions go through them.
- **Sync is record sync, never git sync** (pivot reversal 1). Its design is in `docs/spec/`: HLC
  per-key frontmatter merge, three-way body merge and server-arbitrated claims. Local commands
  never depend on it.

---

## 7. Claude Code Skills

- **`spec`**: *required* for all spec work (see §0). Invoke it with `/spec`.
- **`feature-dev`** (if available): for multi-file features that need architectural guidance.
- **`find-skills`**: discovers more capabilities.

`plugins/shards/skills/shards/SKILL.md` is a *product* artefact, not a dev skill. It is the
playbook shipped to the agents that consume Shards, and `tests/bundle.rs` pins its invariants.

---

## 8. DO / DON'T

**DO ✅**
- Read the spec and route spec changes through the `spec` skill, first.
- Ask → plan → confirm → execute. Get approval before you code.
- Keep the core surface at granular verbs over five spaces. Add tests alongside every behaviour.
- Make writes atomic, single-entity and idempotent. Keep every command working with no watcher,
  no app and no server running.
- Reuse the one walk, the one reader, the one select engine and the one output surface. Reach
  the core from the app only through `Host::call`.
- Let the UI degrade gracefully when a task lacks optional fields.

**DON'T ❌**
- Never hand-edit the spec or skip the `spec` skill.
- Never bypass daemon admission by reopening the vault in a surface after a connection failure.
- Never reintroduce a separate memory store or a standalone handoff primitive.
- Never make an external tracker (Todoist, Linear, …) the task backend. Shards is the backend;
  importers and bridges only copy data in or out.
- Never store derived state (readiness, counts, backlinks) on disk, and never write another
  entity's file inside your own verb's transaction.
- Never add sequential IDs, a vector DB to operate, or git-sync logic.
- Never expose a `host_*` tool over agent MCP, and never trust a caller-supplied identity on a
  server path.
- Never upgrade the desktop shell to Tauri 3.
- Never `unwrap`/`expect`/`panic` in `src/`, and never slice a string by bytes.
- Never push to the default branch or open a PR without explicit permission.

---

**Remember:** spec first, then ASK → PLAN → CONFIRM → EXECUTE. Quality and simplicity over speed.

<!-- vibe:active-rules:start -->
<!-- Generated from the spec lessons.md by `vibe flow render active-rules --write`. Do not edit
     by hand; edit lessons.md and re-run during compound. Top 5, pinned first. -->

### Active Rules

- 📌 **A new field on a serialized client type can break a running daemon** — keep what only the client uses off the wire (`skip_serializing`), and pin the serialized keys of a request type in a test. A field the daemon must read needs capability gating, per the daemon compatibility note.
- 📌 **Accessibility names must cover platform-specific visible labels** — Derive text-button names from their contents. Retain screen-reader text when a narrow
- 📌 **Delayed checkpoints need capacity as well as sequence guards** — judge lifecycle headroom against the proposed receipt's work/checkpoint relationship, not only its reference count. A callback that leaves newer work dirty cannot consume the current-checkpoint recovery slot. Reject that receipt mutation without advancing its captured sequence or deleting its original reservation. Exercise overlapping and repeated stale callbacks, including callbacks older than recorded checkpoint evidence, through actual current checkpoint, retirement and next binding.
- 📌 **Invocation guards must distinguish commands from literal arguments** — classify the actual entrypoint invocation, then test literal searches, reads and test commands through normal permissions. Retain positive invocation cases for supported shell wrappers and exact one-use external grants; never emit a native permission allow decision.
- 📌 **Receipt limits must preserve an executable exit path** — reserve checkpoint and retirement headroom before admitting work. Support already-valid full persisted state. Keep each active generation bounded and retain retired-generation evidence for replay checks. Verify last admitted work through actual checkpoint, retirement and next binding, including delayed/failed callbacks and partial persistence. Build legacy recovery fixtures independently from the new admission rule.
<!-- vibe:active-rules:end -->
