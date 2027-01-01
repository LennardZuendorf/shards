---
type: feature-plan
feature: shards-rebrand
sibling: tech.md
parent: ../../flows/delivery/README.md
updated: 2027-01-01
---

# Feature: Shards Rebrand — Implementation Plan

The [delivery decision](../../flows/delivery/plan-feature-sequence-3.md) closed feature 14
before all the original checks passed. The rename shipped. Issue #274 records removal
of the temporary environment and home directory fallbacks in PR #296.

[CLI-R5](../../flows/cli/product-cli-requirements-6.md) and
[R12](../../concepts/product/product-requirements-3.md) govern current behavior.
Use only `SHARDS_*` and `~/.shards`. The original compatibility window, migration notices
and version targets below are historical. Do not reinstate them.

**Parent:** [../../plan.md](../../flows/delivery/README.md)
**Requirements:** [product.md](product.md)
**Architecture:** [tech.md](tech.md)

**Original gate:** Units /1–/8 had to pass before marking the feature DONE.
The closure decision leaves outstanding checks visible. Unit /9 records the later removal.

---

## Requirements Trace

| ID | Requirement | Units |
|---|---|---|
| R1 | [One product name everywhere](product.md#requirement-one-product-name-everywhere-r1) | shards-rebrand/1, shards-rebrand/8 |
| R2 | [Canonical environment variables](product.md#requirement-canonical-environment-variables-r2) | shards-rebrand/1, shards-rebrand/3 |
| R3 | [Legacy environment fallback for one release](product.md#requirement-legacy-environment-fallback-for-one-release-r3) | shards-rebrand/2, shards-rebrand/3 |
| R4 | [Legacy home directory fallback for one release](product.md#requirement-legacy-home-directory-fallback-for-one-release-r4) | shards-rebrand/2, shards-rebrand/3, shards-rebrand/5 |
| R5 | [No aliases for old tool or binary names](product.md#requirement-no-aliases-for-old-tool-or-binary-names-r5) | shards-rebrand/1, shards-rebrand/3 |
| R6 | [Deprecation is visible](product.md#requirement-deprecation-is-visible-r6) | shards-rebrand/5 |
| R7 | [Vault data is untouched](product.md#requirement-vault-data-is-untouched-r7) | shards-rebrand/1, shards-rebrand/3 |
| R8 | [Fallbacks are removed in the next minor release](product.md#requirement-fallbacks-are-removed-in-the-next-minor-release-r8) | shards-rebrand/9 |
| R9 | [Residue gate](product.md#requirement-residue-gate-r9) | shards-rebrand/4, shards-rebrand/8 |

---

## Original technical decisions

1. **The compat window is 0.3.x. Removal ships in 0.4.0.** The version numbers make R8 testable.
   The rename release bumps 0.2.0 → 0.3.0. *(Measured 2026-11-25: the tree is at `0.2.0`
   (`Cargo.toml:19`) and v0.2.0 is the latest tag, so this step did not happen. Which release the
   rebrand lands in is the open finding in /6.)*
2. **Fallback is read-side and per item.** No tool aliases, no binary aliases, no lock fallback.
   Rationale: research codebase §4.3 and decision D1.
3. **Notices go to stderr, once per legacy source per process.** The stdout contracts (`--json`,
   MCP JSON-RPC) are byte-stable.
4. **`init` never writes under `~/.mesh/`.** A legacy config blocks `init` without `--force`, the
   same as a canonical one. With `--force`, `init` writes the canonical file.
5. **The residue gate uses `git grep -i` substring matching**, never `rg -w`. The word-boundary
   form misses `mesh_*` and `MESH_*`. This supersedes the `rg -w mesh` check in the root plan's
   14-DONE gate.

---

## Global Constraints

- Gates for every unit: `cargo fmt --all --check`, `cargo clippy --all-targets --locked -- -D
  warnings`, `cargo test -p shards`.
- Units /3 and /4 change tests and harness only. They change no product behaviour.
- No new dependency. `serial_test` and `tempfile` are already dev-dependencies.
- Do not edit `docs/spec/lessons.md` history lines that mention `shards`/`mesh` (pre-September
  history). Add a new lesson in /8.

---

## Unit IDs

Units are `shards-rebrand/n`. The IDs are never renumbered. Cite them in commits:
`refactor(config): shards-rebrand/5 …`.

---

### shards-rebrand/1 — Mechanical rename

**Status:** DONE (2026-10-15; committed on `main` in 29fc017)

**Goal:** Every name in code, tests, plugin, scripts, CI and docs is the Shards name.

**Requirements:** R1, R2, R5, R7

**Dependencies:** —

**Files:**

```
Cargo.toml Cargo.lock src/** tests/** plugins/shards/** .claude-plugin/marketplace.json
scripts/** .github/workflows/ci.yml hooks/session_start.json README.md AGENTS.md docs/concepts.md
config.example.toml .gitignore clippy.toml
```

**Test scenarios:**

- The binaries are `shards` and `shards-mcp`. The MCP server reports `shards`, and `tools/list` has
  42 `shards_*` names (`tests/mcp_cli.rs`).
- The plugin bundle points at `shards-mcp` (`tests/bundle.rs`).
- The compatibility corpus reads unchanged (`tests/compat_corpus.rs`).

**Verification (evidence, 2026-10-15).** These results come from the whole working tree. A
parallel task-model-v2 pass may already have put hunks into that tree. Unit /8 proves the rename
again on the staged rename content alone.

- `cargo build --all-targets` → `Finished`.
- `cargo clippy --all-targets --locked -- -D warnings` → `Finished`, no warnings.
- `cargo test` → passed.
- `SHARDS_BIN=./target/debug/shards ./scripts/smoke.sh` → passed.
- `git grep -n -i mesh -- . ':!docs/spec' ':!Cargo.lock'` → 6 hits, all in `src/config.rs` compat code.

---

### shards-rebrand/2 — Compat helpers wired in

**Status:** DONE (code). The proof is in /3.

**Goal:** `config::env_var` and `config::home_path` back every `SHARDS_*` read and every
`~/.shards` default.

**Requirements:** R3, R4

**Dependencies:** shards-rebrand/1

**Files:**

```
src/config.rs           # env_var(), home_path(); resolve_config_path, from_table use them
src/search/indexed.rs   # indexed bin + timeout via env_var
src/cli/admin.rs        # default_vault_path, init agent default via env_var/home_path
```

**Test scenarios:** covered by /3.

**Verification:** `grep -rn 'env::var(' src` → only `config::env_var` itself plus non-product
variables (`EDITOR`, `VISUAL`, `XDG_RUNTIME_DIR`). No `SHARDS_*` value is read directly, so every
read goes through `env_var` (checked 2026-10-15).

---

### shards-rebrand/3 — Compat contract tests

**Status:** PARTIAL. The fallback-positive tests for R3 and R4 are superseded by /9.
The canonical environment, tool names and vault fidelity checks still apply.

**Requirements:** R2, R3, R4, R5, R7

**Dependencies:** shards-rebrand/2

**Checks:**

- Verify canonical variable handling in `src/config.rs` and the missing-config case in
  `tests/cli_contract.rs` (`the_mesh_names_are_gone`).
- Verify `status`, `task list` and `note list` leave the old vault fixture byte-identical.
  `tests/compat_corpus.rs` also covers read-only v2 verbs.
- Verify MCP exposes only `shards_*` names and rejects `mesh_task_list`. The general
  unknown-tool case in `tests/mcp_cli.rs` does not exercise that exact name.

---

### shards-rebrand/4 — Hermetic harness

**Status:** PARTIAL. The release smoke harness filters both prefixes
(`scripts/release/brew-smoke.mjs`). Legacy environment names no longer affect the core.
The shared fixtures in `tests/common/mod.rs` still inherit `SHARDS_INDEXED_TIMEOUT_MS`,
which `src/search/indexed.rs` reads.

**Goal:** Keep operator environment values out of tests and smoke runs.

**Requirements:** R9

**Dependencies:** shards-rebrand/2

**Open check:** Verify that both `std_cmd` and `bare_cmd` isolate the operator's indexed
timeout while allowing the explicit overrides used in `tests/search_cli.rs`.

---

### shards-rebrand/5 — Deprecation notice, status report, init target

**Status:** SUPERSEDED. With the fallback removed in /9, there is no legacy source to
report on stderr or in `status.legacy`, and `init` has no legacy location to migrate.
The original deprecation scenarios were never verified.

**Requirements:** R4, R6

**Dependencies:** shards-rebrand/3

---

### shards-rebrand/6 — Format gate and version bump

**Status:** PARTIAL (re-measured at `efcdd94`, 2026-11-25). The format gate is green: `cargo fmt
--all --check` exits 0. The 0.3.0 target here is moot: the tree that carries the rename is at
`0.2.0` (`Cargo.toml:19`, `plugins/shards/.claude-plugin/plugin.json:4`) and v0.2.0 is the latest
tag — a pre-release from 2026-11-20 that carries no release assets. The 0.3.0 lines below — the
Goal, the `Files` version entries, the `shards --version` test scenario and the `→ 0.3.0`
verification — are superseded and must not be executed: the release they assume already went out
without the compat window (v0.1.0 on 2026-11-02, v0.2.0 on 2026-11-20), so a workspace bump now
would claim a 0.3.0 identity with no compat work behind it.
The removal in /9 resolves the compatibility question. No version bump is pending here.

**Goal:** The format gate is green. ~~The release identifies itself as 0.3.0.~~ (version target
superseded — see Status.)

**Requirements:** R1

**Dependencies:** shards-rebrand/5

**Files:**

```
src/**                                     # cargo fmt --all (mechanical)
Cargo.toml, Cargo.lock                     # version = "0.3.0" — superseded, do not execute
plugins/shards/.claude-plugin/plugin.json  # "version": "0.3.0" — superseded, do not execute
```

**Test scenarios:**

- ~~`shards --version` prints `0.3.0`.~~ Superseded: the version target is an owner finding.
- `tests/bundle.rs` ("the plugin version tracks the crate version") still passes.

**Verification:** `cargo fmt --all --check` exits 0, `cargo clippy --all-targets --locked -- -D
warnings` is clean, and `cargo test -p shards` has 0 failed. ~~`./target/debug/shards --version`
→ `0.3.0`.~~ Superseded: the crate version is `0.2.0` (`Cargo.toml:19`).

---

### shards-rebrand/7 — Migration note and docs

**Status:** DONE (2026-10-16): README "Upgrading from mesh?" names `shards-mcp`, `mcp__shards__*`, `SHARDS_*`, `~/.shards` and the Crystal `shards` clash. `cargo test -p shards --test bundle` green.

**Goal:** A mesh user can upgrade by following one section.

**Requirements:** R1, R4, R6

**Dependencies:** shards-rebrand/5

**Files:**

```
README.md          # "Upgrading from mesh" section: the six steps in product.md § User Experience,
                   #   the Crystal `shards` PATH note, and stopping `mesh watch` first
plugins/shards/skills/shards/SKILL.md   # check it names mcp__shards__* only
```

**Test scenarios:**

- `tests/bundle.rs` still pins the skill invariants.
- The README section exists and lists `shards-mcp`, `mcp__shards__`, `SHARDS_` and `~/.shards`.

**Verification:** `cargo test -p shards --test bundle` passes, and `grep -n "Upgrading from mesh"
README.md` → 1 hit.

---

### shards-rebrand/8 — Residue gate, lesson, commit

**Status:** PARTIAL (re-measured at `479b6c0`, 2026-11-17). The rename is committed on `main`:
`Cargo.toml:18` says `name = "shards"` (29fc017), and `crates/shards-host` and `apps/desktop` are
tracked. Residue gate step 1 no longer prints nothing — it prints six lines in five files added
after 2026-10-16 that apply the same both-prefixes harness rule as `scripts/demo-vault.sh`
(`scripts/release/brew-smoke.mjs:11`, `scripts/release/brew-smoke.test.mjs:10,13`,
`scripts/release/verify.mjs:27`, `tests/harness_native_edges.rs:50`,
`tests/harness_runtime.rs:227`), and `tech.md` § Residue gate names only `scripts/demo-vault.sh`
for that rule. Step 3 matches only `docs/research/` history and the gate's own text in this
folder. Open: the rename lesson ("A compat fallback widens the leak surface of a hermetic test
harness") is not in `lessons.md`.

**Goal:** The tree passes the residue gate, the rename lesson is banked, and the rename is committed.

**Requirements:** R1, R9

**Dependencies:** shards-rebrand/3, shards-rebrand/4, shards-rebrand/6, shards-rebrand/7. The root
`docs/spec/` rewrite by the root writers must also be done.

**Files:**

```
docs/spec/lessons.md   # lesson: "A compat fallback widens the leak surface of a hermetic test harness"
```

**Test scenarios:** the three commands in [tech.md](tech.md) § Residue gate.

**Isolation from task-model-v2.** The rename and the in-progress v2 code edit the same files:
`src/model/task.rs`, `src/domain/tasks.rs`, `src/cli/*` and `src/mcp/*`. The rename commit MUST
contain no v2 hunks. Stage the rename hunks only, with `git add -p` or by hunk review. Then run the
gates against the staged content alone. The stash stack is shared, so follow the environment's
stash rules:

```bash
git stash push --keep-index -u -m "shards-rebrand-8-gate"
SHA=$(git stash list --format='%H %gs' | grep shards-rebrand-8-gate | cut -d' ' -f1)
cargo fmt --all --check && cargo clippy --all-targets --locked -- -D warnings && cargo test -p shards
cargo build --release && ./scripts/smoke.sh
git stash apply "$SHA"   # then drop that entry by its tag, never with a bare pop
```

**Verification:**

1. Step 1 of the residue gate in [tech.md](tech.md) § Residue gate, quoted verbatim with its
   `docs/research/` exclusion — without that exclusion the command prints 274 lines, 268 of them
   historical `docs/research/` snapshots:
   (`git grep -n -i --untracked mesh -- . ':!Cargo.lock' ':!docs/spec/' ':!src/config.rs' ':!tests/compat_env_cli.rs' ':!scripts/demo-vault.sh' ':!README.md' ':!AGENTS.md' ':!docs/research/' ':!**/node_modules/**'`)
   → only the six lines in five files recorded in the status above, each a both-prefixes harness
   clear that `tech.md`'s allowlist does not yet name. Nothing in `src/`, `crates/` or `apps/`.
2. A hand review of step 2 of that gate (allowlist: `src/config.rs`, `tests/compat_env_cli.rs`,
   `README.md`, `AGENTS.md`, `docs/spec/`) finds only sanctioned spots.
3. `git grep -n -i --untracked -E 'shards shards|a shards for|the shards for'` → five lines, all
   text about the check itself: three in `docs/research/codebase.md` (historical, by design), the
   gate's command in `tech.md`, and this step in this file. Nothing in `src/`, `crates/` or `apps/`.
4. Run against the staged-only tree: fmt, clippy and test are green, and smoke is 44/44 on a
   release build.
5. `git diff --cached` contains no v2 identifiers. Concretely,
   `git diff --cached | grep -E '^\+.*(recur|deadline|DueFilter|CALENDAR_FIELDS|"urgent")'` →
   no output.
6. The rename is on `main`: `Cargo.toml` declares package `shards` (#14).

---

### shards-rebrand/9 — Remove compat fallbacks

**Status:** IMPLEMENTED in PR #296.
`src/config.rs` resolves the canonical variable and home path directly.

**Goal:** Legacy names stop having any effect.

**Requirements:** R8

**Evidence:** `tests/cli_contract.rs` (`the_mesh_names_are_gone`) supplies a legacy path,
vault variable and home directory. With no canonical config, the command exits 2 and
names `.shards/config.toml`.

**Test scenarios:**

- `MESH_AGENT` alone → no notice. The owner is not taken from it.
- Only `~/.mesh/config.toml` → the missing-config error, exit 2.

**Verification:** `cargo test -p shards --test cli_contract the_mesh_names_are_gone`
covers missing config. The isolated `MESH_AGENT` case and /8 residue gate remain unverified.

---

## Progress

| Unit | Status | Evidence |
|---|---|---|
| shards-rebrand/1 | DONE | residue gate step 1 clean outside the allowlist (2026-10-16) |
| shards-rebrand/2 | DONE | `src/config.rs` `env_var`, `home_path` |
| shards-rebrand/3 | PARTIAL | /9 supersedes fallback tests. Keep the R2, R5 and R7 checks above. |
| shards-rebrand/4 | PARTIAL | Release smoke filters both prefixes. Indexed timeout isolation in shared test fixtures remains open. |
| shards-rebrand/5 | SUPERSEDED | /9 removed the legacy sources that would trigger a notice. |
| shards-rebrand/6 | PARTIAL | The format gate passed on 2026-11-25. The 0.3.0 target was superseded. |
| shards-rebrand/7 | DONE | README upgrade section; `cargo test -p shards --test bundle` |
| shards-rebrand/8 | PARTIAL | rename committed on `main` (29fc017); residue gate step 1 prints 6 lines in files added after 2026-10-16 that `tech.md` does not allowlist; lesson not in `lessons.md` |
| shards-rebrand/9 | IMPLEMENTED | `src/config.rs` and `tests/cli_contract.rs` cover removal. See /9 for remaining checks. |
