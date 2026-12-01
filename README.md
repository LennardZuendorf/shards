# Shards

<img src="apps/desktop/public/favicon.svg" width="72" height="72" alt="Shards">

**The multiplayer task manager for humans and agents, backed by Markdown you own.**

> **Status:** v0.2.0 is the current public preview: CLI, stdio MCP and a macOS desktop app.
> Task model v2 includes due dates, deadlines, recurrence, subtasks, sections and `urgent`.
> Sync, hosted MCP and teams are planned. See [Roadmap](#roadmap).

Shards gives you Todoist-grade task management in a folder of plain Markdown files. Your AI
agents use the same folder as first-class teammates. You plan in the app. Your agents claim,
work and finish tasks through the CLI or MCP. Their memories and scratchpads live in the same
vault, next to your notes. No database is the source of truth, and no account is required. You
can open, grep, version or sync every file with any tool you already use.

## What Shards is

One Rust core with three surfaces:

| Surface | For | Status |
|---|---|---|
| **Desktop app** (`apps/desktop`, Tauri 2 + React) | People. A monochrome UI (colour only for priority, due dates, agent state and errors). Sidebar: Search, Tasks (Inbox, Today, Upcoming, Projects, Labels), Agent team (Agents, Memories, Scratchpads) and Library (Notes), with collapsible sections. Task lists offer List, Table and Board layouts with multi-level grouping, multi-key sorting, density, a filter query bar and saved views (a sidebar group). Notes have Folders and nested Tags trees. Also ⌘K, quick add, a detail pane, and live refresh when an agent edits a file. Agents are visible as teammates: what each one is working on, plus its memories and scratchpads. A **Waiting on me** queue collects every task blocked on you, longest wait first; an agent-owned task nobody has taken yet reads **Queued** rather than idle. Settings → Locale sets week start, clock (12/24h) and date order, defaulting to the system locale. | **Preview**: macOS DMGs include CLI + MCP; ad-hoc signed, not notarized |
| **`shards` CLI** | Scripts, terminals and agents. Granular verbs over five spaces, `--json` everywhere, cold start under 10 ms, no daemon. | v0.2.0 preview |
| **`shards-mcp`** (stdio MCP server) | Agents in Claude Code, Cowork and any MCP client. 43 `shards_*` tools over the same verbs, mountable as a `memory`-only profile. | v0.2.0 preview |

The folder is divided into five **spaces**: `notes`, `tasks`, `memories`, `scratch` and `assets`.

- **Tasks = coordination + handoff.**
  - A task has an accountable `owner` (human or agent) and an optional `claimed_by` delegate.
  - It carries a live dependency graph: `claim` / `release` / `finish` / `cancel`,
    `block` / `unblock`, derived readiness and `task next`.
  - Task model v2: `urgent` priority, `due` (date or date-time),
    `deadline`, `recur` (an RRULE subset), subtasks (`parent`), `section` and manual `order`.
- **Notes + memories + search = recall.**
  - Notes are durable knowledge.
  - Memories are an agent's beliefs about the operator and the fleet. They are ranked by match,
    importance and recency.
- **Scratch and assets are the working surface.** Scratch holds per-agent session state. Assets
  are content-addressed files beside the vault.
- **Markdown is the source of truth.** Shards owns the interface and the writes, not the data.

Ranked search goes to the first-party [`indexed`](https://github.com/LennardZuendorf/indexed)
engine when one is configured. Without it, Shards falls back to a built-in BM25-lite engine that
needs nothing installed. Shards coexists with anything else that writes the folder: a Markdown
editor, git, another MCP server.

## Quick start

**CLI and MCP** (Rust 1.94+):

```bash
cargo install --path .           # installs `shards`, `shards-mcp` and `shards-harness`
shards init                      # writes ~/.shards/config.toml and creates the vault
shards task new "Ship the rename" --priority high
shards task list --json
```

Wire standalone MCP clients to `shards-mcp` over stdio (see [MCP](#mcp)). The
[local agent harness](#local-agent-harness-source-verified) for Claude Code
and Codex has verified source and packaging; activation remains pending. CLI setup is in
[Install](#install) and [First run](#first-run) below.

**Desktop app** (prototype; needs Rust 1.94+, Node 24 and pnpm). Build a demo vault first, then
pick a mode. Each mode is a long-running process: stop it with Ctrl-C when you are done.

```bash
cargo build                                    # the demo script drives target/debug/shards
bash scripts/demo-vault.sh --force             # /tmp/shards-demo/{config.toml,vault}; --empty for first run
pnpm -C apps/desktop install

# 1. Browser mode: shards-host (HTTP + SSE on 127.0.0.1) and Vite (http://localhost:5173)
cargo run -p shards-host -- --config /tmp/shards-demo/config.toml            # port 7878
pnpm -C apps/desktop dev                                                    # second terminal
#    other ports: shards-host --port 7901, then (no `--` before --port, or Vite stays on 5173)
#    SHARDS_HOST_URL=http://127.0.0.1:7901 pnpm -C apps/desktop dev --port 5201 --strictPort

# 2. Desktop window in dev mode (Vite on 5173 + the Tauri shell)
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml pnpm -C apps/desktop tauri dev

# 3. A built app bundle (unsigned, debug)
pnpm -C apps/desktop tauri build --debug --bundles app
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml \
  ./target/debug/bundle/macos/Shards.app/Contents/MacOS/shards-desktop
```

`shards-host` writes a per-launch token to `~/.shards/run/host-<port>.token` (mode 0600). The
Vite dev proxy reads it and adds the `x-shards-token` header, so the browser never holds it.
The host refuses non-loopback `Host` headers and foreign origins. The app acts as `[core].me`
from the config (the demo sets `me = "lennard"`). Point either mode at your own vault with
`--config` / `SHARDS_CONFIG_PATH`.

**Upgrading from mesh?** Your vault needs no changes. Six steps:

```
Upgrading from mesh → Shards
  1. Binaries:   mesh → shards, mesh-mcp → shards-mcp (reinstall: ./scripts/install.sh)
  2. MCP config: "command": "mesh-mcp"  →  "command": "shards-mcp", server key "shards"
  3. Allowlists: mcp__mesh__*  →  mcp__shards__*   (tool names: mesh_* → shards_*)
  4. Plugin:     reinstall "shards" from the marketplace
  5. Env:        MESH_* → SHARDS_*   (legacy names remain compatibility fallbacks)
  6. Home:       mv ~/.mesh ~/.shards (~/.mesh remains a compatibility fallback)
  Your vault needs no changes.
```

`MESH_*` and `~/.mesh` remain compatibility fallbacks in this release. A one-line deprecation
notice on the error stream is planned (not built yet). MCP tool names have no `mesh_*` alias.

## Screenshots

The Flint desktop UI on the throwaway demo vault (`scripts/demo-vault.sh`).
Four stones support light, dark and system appearance. [Verification and limits](docs/design/flint-verification.md).
The [visual correction pass](docs/design/flint-verification.md#visual-correction-pass-requested-by-the-owner) includes built-in-browser screenshots of the corrected hover states and Notes tabs.

| | |
|---|---|
| ![Today, light theme](docs/screenshots/flint/today-light.png) | ![Project and detail, dark theme](docs/screenshots/flint/project-detail-dark.png) |
| **Today**: tasks and agent handoffs | **Project and detail**: sections, properties and activity |
| ![Agents, light theme](docs/screenshots/flint/agents-light.png) | ![Notes, light theme](docs/screenshots/flint/notes-light.png) |
| **Agents**: needs-you items, crew and memory | **Notes**: folder/tag navigation and a Markdown reader |
| ![Focus, dark theme](docs/screenshots/flint/focus-dark.png) | ![Quick add, dark theme](docs/screenshots/flint/quick-add-dark.png) |
| **Focus**: a quiet task column with preserved state | **Quick add** (`q`): `#project /section @label p1 +assignee fri 10am every week {deadline}` |

## Roadmap

The plan lives in [`docs/spec/plan.md`](docs/spec/plan.md). In short:

| Horizon | Features |
|---|---|
| **Now** | Rebrand to Shards (14); task model v2 with due dates, deadlines, recurrence, subtasks, sections and `urgent` priority (15); desktop app with a completed log, project management, bulk actions, List, Table and Board layouts with grouping, sorting, filter queries and saved views, and reminders while the app is open (16) |
| **Next** | App polish: tray reminders, global quick add, task links, calendar, importers, signed macOS build (17). Personal multi-device sync (18). Hosted remote MCP with OAuth (19). Phone capture and a review web app (19b) |
| **Later** | Multiplayer workspaces (20); full web and native mobile apps (21, target Q4 2027); integrations (22); end-to-end encryption (23) |

Pricing intent: **Local** stays free forever (MIT, no account). **Personal Sync** is planned at
$5/mo and includes a hosted MCP endpoint. **Team** is planned at $8 per human seat, and agents
are free members.

## What Shards does not do (yet)

Six things to know before you point it at a folder you care about.

- **It does not verify who is calling, locally.**
  - `owner` and `claimed_by` are strings that a caller supplies. So are the
    `created_by`/`updated_by` stamps: they name the identity the process resolved, not a
    verified caller.
  - `[tasks].collections` checks the *spelling* of `--owner` against a roster. Nothing checks
    that the process passing `--owner alice` is alice, and nothing checks `claimed_by` at all.
  - Treat a claim as a cooperation signal between agents you already trust on one machine. It is
    not proof of authorship and not a security boundary.
  - Verified identity arrives with the server (features 18–19): there the actor comes from an
    OAuth token.
- **Two search engines can answer one query differently.**
  - The built-in engine applies `--space`. The `indexed` path ignores it.
  - By default, `shards reindex` hands `indexed` the whole vault root.
  - So with a collection configured, a search can return rows from spaces you filtered out,
    including scratch. `shards search --health` tells you which engine would answer.
- **Lenses read Shards-authored entities only.**
  - Point `notes` at an existing vault, and `shards search` (plus `note get/list --foreign`) sees
    every file in it.
  - But `graph`, `build-context`, `project` and `session-start` resolve by Shards id. Adopted
    Markdown stays outside the coordination layer until Shards itself writes entities there.
  - `shards status` makes the split visible: `notes: N (shards-native)` plus a
    `foreign markdown` count.
  - A lens seed that names a foreign file answers `seed is not shards-native (no shards id)`
    instead of `seed not found`.
- **A Markdown file over 4 MiB is invisible.**
  - The walk skips it, so it is absent from every list, search and lens, and `note get` on its id
    reports "not found". There is no diagnostic and no count.
  - Shards refuses to *write* past that limit. A file that an external editor grows past the
    limit simply disappears from Shards's view.
- **A delete is a move, not an `unlink`.** `task delete`, `note delete`, `memory forget` and
  `scratch clear` move the file to the platform Trash: the XDG trash on Linux
  (`~/.local/share/Trash/files/`) with its `.trashinfo` record, or `~/.Trash` on macOS.
  - Restore is one move: `mv ~/.local/share/Trash/files/<file> <vault>/tasks/open/<id>.md` on
    Linux, or the Finder's Trash on macOS.
  - When no Trash is reachable the file moves to `<vault>/.shards/trash/<the path it had>` and
    the command names that path. `SHARDS_TRASH=off` refuses the delete instead of unlinking.
  - `asset remove` still unlinks (one content-addressed blob can back several sidecars). Backup
    stays the vault owner's job, and the desktop app also keeps in-session undo.
- **Windows is not supported.** The Now horizon targets macOS first. Linux is best-effort: it
  stays green in CI, but the desktop app does not target it yet.

---

The spec is the source of truth: see [`docs/spec/`](docs/spec). Working in here? Read
[`AGENTS.md`](AGENTS.md) first. For architecture Q&A, see [`docs/concepts.md`](docs/concepts.md).
It covers spaces, memories vs. notes vs. scratch, assets, derived readiness, atomicity, and
vault/config resolution.

---

## Install

Versioned releases provide two Homebrew packages:
`brew install LennardZuendorf/tap/shards-cli` for CLI + MCP, or
`brew install --cask LennardZuendorf/tap/shards` for the desktop app plus both tools.
The app also bundles private copies of both executables. Initial Mac releases are unsigned
by Developer ID and are not notarized; macOS may require per-app approval on first launch.
See [release and installation instructions](docs/releases.md) for activation status, upgrades,
the expected security prompt and the tag-based release flow.

Requires **Rust 1.94+** (the toolchain is pinned in [`rust-toolchain.toml`](rust-toolchain.toml)).

```bash
cargo install --path .        # installs `shards`, `shards-mcp` and `shards-harness` into ~/.cargo/bin
# or, without installing:
cargo build --release         # ./target/release/{shards,shards-mcp,shards-harness}
```

`scripts/install.sh` is a one-line wrapper around the first form.

**Name clash.** Crystal's package manager also installs a `shards` binary. If `shards --version`
does not print Shards, put `~/.cargo/bin` before the Crystal bin directory in `PATH`.

Three binaries are produced from one crate: **`shards`** (CLI, including `shards mcp`),
**`shards-mcp`** (the standalone stdio MCP shim), and **`shards-harness`** (native hooks
and packaged MCP through `--mcp`). Shell completions come from
`shards completions {bash,zsh,fish,powershell,elvish}`.

## First run

```bash
shards init
```

`init` writes `~/.shards/config.toml` (or `$SHARDS_CONFIG_PATH` when set), creates the vault
directory — and nothing else; the space folders are created lazily on first write, so pointing
shards at an existing folder scatters no empty directories. Re-running is always safe: with an
existing config and no `--force`, it refuses (exit 2) and never opens the file for writing.

```
shards init [--path PATH] [--agent ID] [--collections CSV] [--search-collection NAME]
          [--hybrid | --no-hybrid] [--threshold FLOAT] [--engine ENGINE]
          [--spaces | --no-spaces] [--obsidian] [--force]
```

The rendered config:

```toml
[core]
vault_path = "/home/you/.shards/vault"
agent = "my-agent"

[spaces]
notes = "notes"
tasks = "tasks"
memories = "memories"
scratch = "scratch"
assets = "assets"

[search]
hybrid = true

[tasks]
collections = []
```

`[search].threshold`, `collection` and `engine` are written only when you ask for them
(`--threshold`, `--search-collection`, `--engine` other than `auto`). `--no-spaces` leaves the
`[spaces]` block out entirely — the defaults are identical either way. `--obsidian` is shorthand
for `notes = "."`: the notes space *becomes* the vault root, so an existing Markdown vault is
exposed as-is and the other four spaces sit inside it as strict subfolders (the notes walk skips
them, so `shards note list` never lists your tasks).

### Attaching Shards to a vault you already have

Point `init` at the folder; `--obsidian` makes its Markdown the notes space instead of nesting a
new `notes/` directory inside it:

```bash
shards init --path ~/my-vault --obsidian
shards task new "Day 1" --quiet
```

This **creates `tasks/` inside the existing folder and moves nothing**. Shards does not touch
existing Markdown on its own, so it keeps its path and bytes — but that also means every lens
hides it: without a shards id there is nothing to match. `shards note list --foreign` is how you
see those files (id `null`, title from the first `# H1`, else the filename), and
`shards note adopt <file>` mints an id in place — that write adds frontmatter, and the file is a
shards note from then on. The other spaces (`tasks/`, `memories/`, `scratch/`, `assets/`) are
created lazily on first write.

If you would rather not run `init` first, `shards config set core.vault_path ~/my-vault` seeds the
config on its own: either order works in 0.2.0. Do not run `init` afterwards, though — it refuses
an existing config (exit 2). This path keeps the default layout, where a `notes/` directory inside
the vault is the notes space, which is not what an Obsidian-style vault wants; use
`init --path ~/my-vault --obsidian` for that. On 0.1.0 the reverse order applies: `config set`
needs an existing config, so run `init --path …` first.

Then:

```bash
shards note new "hello" --body "first note" --type note
shards task new "do something" --body "details" --priority high
shards memory new "operator prefers terse output" --kind preference --importance 4 --body "Terse. No prose."
shards task list
shards search "something"
```

---

## Config

Config lives at `~/.shards/config.toml`. A missing config exits 2 with a three-line message naming
the resolved path and the required key. The one exception is `shards config set`: with no file it
seeds the default config `init` starts from and then applies the key, so one setting never needs
an `init` first (`init` stays the verb that creates and attaches a vault). A committed reference
copy — every key `src/config.rs` reads, documented — is
[`config.example.toml`](config.example.toml); `config.toml` itself is gitignored, since it names a
real vault path and identity.

```toml
[core]
vault_path = "~/shards-vault"   # required; ~-expanded then canonicalised at load
agent      = "my-agent"       # optional; the default owner/claimer identity

[spaces]                      # entirely optional; every key optional
notes    = "notes"            # relative path | absolute path | "." | false
tasks    = "tasks"
memories = "memories"
scratch  = "scratch"
assets   = "assets"

[search]
collection = "my-vault"       # optional; unset ⇒ `indexed` is never invoked
hybrid     = true             # dense-vector recall via indexed; default true
# threshold = 0.65            # deliberately unset; applies only when written
engine     = "auto"           # auto | indexed | builtin | substring
spaces     = ["notes", "tasks", "memories", "assets"]   # the default search corpus

[tasks]
collections = ["my-agent", "peer"]   # roster of valid --owner values; [] = open roster
strict      = false                  # default for `task claim --strict`
```

**`[spaces]` semantics**, per key, in order:

| Value | Meaning |
|---|---|
| absent | the built-in default (`notes`, `tasks`, `memories`, `scratch`, `assets` under the vault) |
| `"subdir"` | a path relative to `vault_path` |
| `"/abs/path"` | an absolute folder, `~`-expanded; added to the sandbox explicitly and listed by `shards status` |
| `"."` or `""` | the vault root itself |
| `false` | the space is **disabled** — every verb for it exits 2 with `space 'scratch' is disabled in [spaces]`, and it contributes no sandbox root and no search corpus |

Three checks run at load, all exit 2 before any I/O: two enabled spaces may not resolve to the
same directory (except that the notes space may be the vault root while the others are strict
subfolders of it); when notes *is* the vault root, every other enabled root must be a strict
descendant and is excluded from the notes walk; and a relative root may not resolve outside
`vault_path`. Type and status routing is always relative to the **space root**, never the vault
root — with `notes = "."`, `note new --type log` lands in `<vault>/logs/`.

An omitted `[spaces]` table, or any omitted key, resolves to the layout the Python-era version used —
**a pre-rewrite config behaves identically with zero edits.**

**Environment and global flags**

| Var / flag | Effect | Precedence |
|---|---|---|
| `--config PATH` | config file location | above everything |
| `SHARDS_CONFIG_PATH` | config file location, `~`-expanded, only when non-empty | above `~/.shards/config.toml` |
| `--vault PATH` | `[core].vault_path` | above `SHARDS_VAULT` |
| `SHARDS_VAULT` | `[core].vault_path` | above the file |
| `SHARDS_AGENT` | `[core].agent`, only when non-empty | above the file |
| `SHARDS_INDEXED_BIN` | the `indexed` binary to invoke | above the `PATH` lookup |
| `EDITOR` / `VISUAL` | interactive body for `note new` / `memory new` / `scratch set` | `VISUAL`, then `EDITOR` |
| `XDG_RUNTIME_DIR` | `shards watch` lock directory, else `~/.shards/run/` | — |

`[core].path` and `[core].tolaria_path` are permanent input aliases for `vault_path`
(precedence `vault_path` > `path` > `tolaria_path`, no warning). Unknown tables and keys are
ignored, never rejected, so a fleet mid-upgrade keeps working; a leftover `[daemon]` table is
inert. A `vault_path` that exists and is not a directory is a config error (exit 2).

`shards config show` prints the *effective* config after the environment overlay, plus every
resolved space path and the sandbox roots — the fastest way to answer "where will my write
land". `shards config set core.agent value` edits the file in place, preserving comments and key
order; when the file does not exist it writes the default `init` config first, then applies the
key.

---

## CLI surface

`shards --help` is always the source of truth for the live command list; this is the shape.

```
shards [--version] [--json] [--quiet] [--owner ID] [--mine] [--config PATH] [--vault PATH] <command>
```

`--json`, `--quiet` and `--mine` are accepted **on either side of the command name** on every
command, admin commands included, with identical effect. One spelling on each side is accepted;
spelling the same flag twice on one side is exit 2 (`the argument '--json' cannot be used multiple
times`).

`--owner` is accepted **before the command name** on every command, where it is the acting
identity. A trailing `--owner` is accepted only by the verbs that declare one of their own, and
there it is that verb's owner argument:

- `task new`, `note new`, `memory new`, `asset add` — the owner written, and the acting identity.
- `task list`, `note list`, `memory list`, `memory recall`, `asset list`, `search`,
  `recent-activity` — the exact `owner` filter, and the acting identity.
- `session-start` — the warm-start identity, not a filter: it builds *that agent's* `mine`/`me`
  view, so it matches `owner` or `claimed_by`, the same rule as `--mine`.
- `task update`, `note update`, `memory update`, `note adopt` — that entity's `owner` only; the
  acting identity is unchanged, so put `--owner` before the command name to act as someone else.

Every other verb takes `--owner` on the global side only: `shards task claim X --owner comet` is
exit 2, while `shards --owner comet task claim X` claims as `comet`. `shards <verb> --help` lists
the flags a verb itself declares.

For the filter verbs in that list, `--owner` is an exact match on the `owner` field and never
matches `claimed_by`; `--mine` is the owner-or-`claimed_by` lens against the acting identity. So
after `shards --owner comet task claim X`, `shards task list --owner comet` does not list X (its
owner is whoever created it), while `SHARDS_AGENT=comet shards task list --mine` does.

**Output classes.** Every command declares one, so precedence is never a guess:

| Class | Commands | Rule |
|---|---|---|
| **M** — mutation | create, append, update, claim, release, finish, cancel, delete, block, unblock, `scratch set`, `asset add`/`attach`/`detach`, `config set` | `--quiet` beats `--json`. Quiet prints the id (or name) alone; JSON is `{"id", …fields, "updated"}` in that order |
| **L** — listing / lens / object / admin | `get`, `list`, the five lenses, `task next`, `asset path`, `asset gc`, `init`, `status`, `reindex`, `watch`, `config` | `--json` beats `--quiet` |
| **S** — search | `search`, `memory recall` | output is *always* one JSON array line; `--json` is accepted and inert; `--quiet` suppresses only the stderr degradation notice |

Timestamps render identically everywhere: `YYYY-MM-DDTHH:MM:SS[.ffffff]Z`, microseconds only when
non-zero. Human previews are a plain 200-code-point slice of the body.

### `shards note`

`new` · `adopt` · `append` · `update` · `get` · `list` · `delete`

```
note new    TITLE  [--type note|log|decision|reference|project] [--tags CSV] [--owner ID]
                   [--body TEXT] [--file PATH]
note adopt  PATH... [--owner ID]
note append TARGET TEXT [--section S] [--timestamp]
note update TARGET [--tags SPEC] [--type T] [--title TEXT]
note get    TARGET [--full] [--meta-only] [--related] [--foreign]
note list   [--tags CSV] [--any-tag] [--owner ID] [--type T] [--since DUR|ISO]
            [--sort updated|created|title] [--limit 20] [--foreign]
note delete TARGET [--force]
```

`TARGET` is an `n-` id or a title slug. Types route into folders under the notes root: `note` →
`<notes>/`, and `log`/`decision`/`reference`/`project` → `logs/`, `decisions/`, `references/`,
`projects/`. Rows are `{id}··{type}··{title}` (two spaces).

`--tags` on `update` is a grammar, not a list: bare `x,y` **merges** (additive, idempotent),
`=x,y` replaces the whole list, `+x,-y` is a per-token delta. A mixed spec is exit 2 rather than
a guess.

`--foreign` surfaces non-shards Markdown living in the notes space (`id: null`, title from the
first `# H1`, else the filename stem). Foreign files stay invisible to every mutating verb.
`note update --title` prints one stderr advisory when the rename dangles `[[Old Title]]`
backlinks — an advisory, never a refusal: shards does not rewrite bodies it did not write.

### `shards task`

`new` · `update` · `append` · `set-body` · `claim` · `release` · `finish` · `cancel` · `get` ·
`list` · `delete` · `block` · `unblock` · `next`

```
task new     TITLE [--priority urgent|high|normal|low] [--tags CSV] [--owner ID] [--body TEXT]
                   [--project ID] [--blocks CSV] [--blocked-by CSV]
                   [--due DATE] [--deadline DATE] [--recur RRULE] [--recur-from due|completion]
                   [--parent ID] [--section NAME] [--order NUM]
task update  TASK_ID [--priority P] [--tags SPEC] [--title T] [--project ID] [--owner ID]
                     [--blocks CSV] [--blocked-by CSV] [--status open]
                     [--due DATE] [--deadline DATE] [--recur RRULE] [--recur-from due|completion]
                     [--parent ID] [--section NAME] [--order NUM]      ("" clears each)
task append  TASK_ID TEXT [--section S] [--timestamp]
task set-body TASK_ID TEXT [--expect-sha256 HEX]
task claim   TASK_ID [--strict | --no-strict] [--takeover]
task release TASK_ID [--force] [--takeover] [--note TEXT]
task finish  TASK_ID [--outcome TEXT] [--expected-due DUE] [--final]
task cancel  TASK_ID [--reason TEXT]
task get     TASK_ID [--full] [--meta-only]
task list    [--status CSV] [--owner ID] [--mine] [--tags CSV] [--any-tag] [--project ID]
             [--since DUR|ISO] [--stale DUR|ISO] [--available] [--ready] [--blocked]
             [--due-before DATE] [--due-after DATE] [--overdue] [--has-due]
             [--parent ID|none] [--section NAME|none]
             [--sort updated|created|title|priority|due|order] [--limit 20 | --all]
task delete  TASK_ID [--force]
task block   TASK_ID --on CSV
task unblock TASK_ID [--on CSV] [--all]
task next    [--claim] [--strict] [--mine] [--project ID] [--tags CSV]
```

`TASK_ID` is id-only — a title slug never resolves a task. Status routes the file:
`open`/`claimed` live in `<tasks>/open/`, `done`/`cancelled` in `<tasks>/done/`, each walked
non-recursively. Rows are `{id}\t{status}\t{claimed_by|-}\t{due|-}\t{priority|-}\t{title}`, with
`-` for an absent value and the free-text title last — the `due` and `priority` columns are what
`task next` ranks by.

`task list` stops at 20 rows unless you say otherwise. **`--all`** lists every matching task,
whatever the cap; it cannot be combined with an explicit `--limit`. A negative `--limit` keeps
its historical unbounded meaning, and `--limit 0` is now exit 2 with
`invalid limit: 0 (use --all to list every task)` — a zero cap cannot also mean "everything",
and a silent empty list reads as an empty vault. When a listing is capped, exactly one line
goes to stderr (`showing 20 of 41 tasks — use --all`, suppressed by `--quiet`), and `--json`
always answers `{"tasks": [...], "total": N}` where `total` is the true match count before the
cap. `--all` and an uncapped result keep that same shape with `total` equal to `len(tasks)`.

`claim` is an atomic test-and-set under an `O_EXCL` lock: reclaiming your own task from the same
session is a no-op that does not rewrite the file (a session-less claim by the same actor is
adopted: the session keys are written once), and another agent's claim — or a second live
session of the same actor (`--harness` and `--session` together) — is exit 4 unless `--takeover`
applies to a claim untouched for two days. `release`, `cancel` and a non-recurring `finish` are
idempotent the same way — a second `finish` adds no second `## Outcome` section and does not
bump `updated`; a recurring `finish` advances `due` each time, so it is not idempotent.
`--since` is a recency floor, `--stale` its exact inverse.

`task set-body` replaces a task's description instead of extending it. `task get --json` reports
`body_sha256` for the description it handed you; pass that back as `--expect-sha256` and the write
is refused (exit 4, kind `conflict`) if the description on disk is no longer that one — nothing
is written, the task file keeps its managed line and `line_digest`, and the refused draft is kept
as a task file under `<tasks>/.conflicts/`, whose path the refusal names. Without
`--expect-sha256` it overwrites, which is what a caller with no draft of its own wants and what a
racing writer must not do.

**Priorities** (highest first): `urgent`, `high`, `normal`, `low`. They map Todoist's P1–P4, and
`--sort priority` puts unset last.

**Task model v2 fields** are written when set, plus two actor stamps written whenever an identity
resolves:

- `due`: `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`, floating local time (no zone). `deadline`:
  `YYYY-MM-DD`, a hard limit separate from `due`; it may fall before the due date.
- `recur`: an RRULE subset: `FREQ=DAILY|WEEKLY|MONTHLY|YEARLY`, `INTERVAL=n`, `BYDAY=MO,WE`
  (weekly), `BYMONTHDAY=1,-1` (monthly), `BYMONTH=2;BYMONTHDAY=29` (yearly). Anything else is
  exit 2. `recur_from`: `due` (default, Todoist "every") or `completion` ("every!").
  A rule written without a `due` starts on the first occurrence on or after today (pinning the
  intended day when that occurrence itself clamps); clearing
  `due` while the rule stays is `recur requires due`, and `recur_from` without a rule is
  `recur_from requires recur` (both exit 2, writing nothing). Clearing `recur` also clears
  `recur_from`.
- `parent` (an existing task id, no self or cycle), `section` (free text) and `order` (a number;
  lower sorts first).
- `completed`: set on finish, cleared on reopen (`task update ID --status open`).
- `created_by` (once, on create) and `updated_by` (on every write that changes the file): the
  acting identity from `[core].agent` / `SHARDS_AGENT`, never `--owner`; a write with no identity
  removes `updated_by`.

**Finishing a recurring task** does not close it. `due` moves to the next occurrence (and
`deadline` by the same number of days), any claim is released, `completed` is set, the body is
not touched, and the result reports `next_due`. A day that does not exist in a month clamps to
the last day, and the rule is then stored with that day pinned, so the series does not drift.
Each finish advances once more, so a caller that may retry passes `--expected-due` (the `due` it
saw): when the stored `due` differs, the finish writes nothing and warns. A stored `recur` that
does not parse never blocks a finish: the task closes and a warning says why. **`--final`** ends
a series instead of advancing it: the ordinary finish applies (status `done`, `completed`, an
`## Outcome` section, the file in `<tasks>/done/`) and no `next_due` is reported; the rule stays
in the file as history.

On `task list`, `--parent none` and `--section none` keep only tasks where that relation is
absent — a predicate on the frontmatter, not a match on the word "none".

### The task dependency graph

`blocked_by` is authoritative; `blocks` is a best-effort mirror maintained one file at a time,
under that file's own lock. **Readiness is derived, never stored** — it is computed at read time
from the union of both edge directions, so no verb ever writes another entity's file as part of
its own transaction and there is no stored flag to go stale.

- `task block T --on B1,B2` adds edges (additive, order-preserving); `task unblock T --on B1` or
  `--all` removes them. Both are idempotent, and a self-edge or a cycle is exit 2
  (`dependency cycle: t-a -> t-b -> t-a`).
- `task list --ready` = `--available`, unblocked **and** not resting (a recurring task due after
  today); `task list --blocked` = open or claimed
  with at least one unsatisfied blocker. `--available` stays deliberately dependency-blind.
- `task get` prints a `ready: true|false` line and appends `"ready"` after `body`, with
  `body_sha256` last, in `--json`.
- `task claim --strict` refuses a blocked task with **exit 5**, writing nothing. Without
  `--strict` the claim succeeds and prints `task t-x is blocked by t-a, t-b` on stderr. The
  default comes from `[tasks].strict`.
- `task finish` / `task cancel` report the tasks their completion unblocked as
  `"unblocked": [...]` — a report, not a cascade of writes.
- `task next` is the "give me work" primitive: it selects the ready, unclaimed task that is due
  soonest — a task due today outranks an undated one of any priority, `priority` breaking ties
  among tasks with the same due — and, with `--claim`, takes it in the same invocation, retrying
  across candidates when it loses a race. Nothing ready is exit 3 (`no ready task`).

#### Running a bounded agent loop

`task next --claim` (MCP `shards_task_next` with `claim: true`) is the entry call: it only ever
returns a ready, unclaimed task. Wrap it in a loop you bound yourself — the CLI holds no budget.

- **exit, success** — `task finish ID --outcome TEXT`. The outcome is what the next reader sees;
  finishing with no outcome is the one thing rule 6 of the agent playbook rules out.
- **exit, not finishable** — `task release ID` hands the task back untouched; `task block ID --on
  ...` records a real dependency you discovered (rule 7). `cancel` is neither: it is for tasks
  that should not exist.
- **stop** — `task next` exits **3** with `no ready task`. That means the queue is drained: stop.
  The MCP envelope says the same in `message`. Its generic `next_action` ("check the id and
  retry") does not apply, because `next` never took an id — do not retry it.
- **handoff** — `owner` is the assignment, `claimed_by` the current holder, and a claim never
  looks at `owner`. Hand off with `task update ID --owner NEXT`, then `task release ID`: between
  the two writes the task is still held by you while already assigned to them, and the moment you
  release it, anyone may claim it whoever `owner` names.
- **recovery** — your own abandoned claim is cleared by re-running `task release ID`; a peer's
  needs `task release ID --takeover` once it is two days stale (`shards_task_release` has
  `takeover`, not `force`), or `--force` to override a live one. Forcing is
  the override — you stay yourself and do not act as the stale holder. Find one with
  `task list --status claimed --stale <dur>`.

### `shards memory`

`new` · `append` · `update` · `get` · `list` · `recall` · `forget`

```
memory new    TITLE [--kind fact|preference|procedure|insight|episode] [--scope shared|private]
                    [--importance 1..5] [--source TEXT] [--expires DUR|ISO] [--supersedes m-ID]
                    [--tags CSV] [--owner ID] [--body TEXT] [--file PATH]
memory append TARGET TEXT [--section S] [--timestamp]
memory update TARGET [--tags SPEC] [--title T] [--kind K] [--scope S] [--importance N]
                     [--source TEXT] [--expires DUR|ISO|none] [--owner ID]
memory get    TARGET [--full] [--meta-only] [--related]
memory list   [--kind K] [--scope S] [--tags CSV] [--any-tag] [--owner ID] [--mine]
              [--min-importance N] [--since DUR|ISO] [--include-expired] [--include-superseded]
              [--sort updated|created|title|importance] [--limit 20]
memory recall QUERY [--kind K] [--tags CSV] [--owner ID] [--mine] [--min-importance N]
                    [--limit 10] [--threshold F] [--no-decay] [--include-expired]
                    [--meta-only] [--full]
memory forget TARGET [--force] [--expired]
```

A memory is a note-shaped Markdown file with the id prefix `m-`, laid out **flat** in the
memories space — no identity-derived folders, so a typo'd `$SHARDS_AGENT` cannot fork a namespace,
and no memory verb ever moves a file. Reads are recursive, so filing memories into subfolders by
hand keeps working. `TARGET` is an `m-` id or a title slug.

| field | default | meaning |
|---|---|---|
| `kind` | `fact` | `fact` \| `preference` \| `procedure` \| `insight` \| `episode`; closed on write, free-form on read |
| `scope` | `shared` | `private` is hidden from listings whose effective owner differs — a courtesy filter, never a security boundary |
| `importance` | `3` | 1..5; a sort and ranking key, never a cutoff |
| `source` | `null` | free text: an id, a URL, a session label. Never interpreted |
| `expires` | `null` | soft TTL; expired memories drop out of `list` and `recall`, and **nothing is ever deleted automatically** |
| `superseded_by` | `null` | set by `memory new --supersedes m-OLD`; excluded from recall and default listings, kept for the audit trail |

There is no `use_count`, no `last_used` and no touch-on-read: a read verb that writes would break
idempotence, contend locks and dirty git on every hit. `recall` ranks

```
importance_weight = 0.6 + 0.1 * importance          # 0.7 .. 1.1
recency           = 0.5 ^ (age_days / 90)           # age from `updated`, not `created`
final             = match_score * importance_weight * (0.35 + 0.65 * recency)
```

so a re-confirmed memory stays hot; `--no-decay` drops the recency term for audits. Decay is
ranking, never deletion — expiry, supersession and `memory forget` are the only ways a memory
leaves recall. `memory forget --expired` is the bulk sweep, under the same delete guard.

### `shards scratch`

`set` · `append` · `get` · `list` · `clear`

```
scratch set    NAME [--body TEXT] [--file PATH] [-] [--agent ID]
scratch append NAME TEXT [--section S] [--timestamp] [--agent ID]
scratch get    NAME [--agent ID]
scratch list   [--agent ID] [--all-agents] [--since DUR|ISO]
scratch clear  NAME [--force] [--agent ID]
```

Scratch is name-addressed, not id-addressed: the file lives at
`<scratch>/<slugify(agent)>/<slugify(name)>.md` and carries a six-key frontmatter block
(`type`, `name`, `agent`, `tags`, `created`, `updated`) so one reader, one row parser and one
filter path serve the whole system. Both path components are validated the same way: a name —
or an `--agent` identity — that slugifies to empty is exit 2, never a silent collapse to a
shared file.

`set` is a whole-body overwrite and is idempotent — an identical body leaves the file's bytes
untouched. `-` reads the body from stdin (the one place shards reads stdin outside `shards mcp`).
`get` prints the body **verbatim**, with no preview truncation. `--agent ID` addresses a peer's
namespace for both reads and writes; identity here is a convention, not a boundary.

Scratch is excluded from the default search corpus, from `recent-activity`, `graph`,
`build-context` and `session-start`. It is a workbench, not memory — `search --space scratch`
opts in explicitly.

### `shards asset`

`add` · `get` · `path` · `list` · `attach` · `detach` · `remove` · `gc`

```
asset add    PATH [--title T] [--tags CSV] [--owner ID] [--caption TEXT] [--attach ID]
asset get    ASSET_ID [--meta-only] [--full]
asset path   ASSET_ID
asset list   [--tags CSV] [--any-tag] [--owner ID] [--mine] [--media-type MT]
             [--since DUR|ISO] [--sort updated|created|title|bytes] [--limit 20]
asset attach ASSET_ID TARGET [--section S]
asset detach ASSET_ID TARGET
asset remove ASSET_ID [--force]
asset gc     [--apply]
```

An asset is a blob plus a sidecar sharing one stem:

```
assets/a-7Q3KDX9M.png     the bytes, verbatim
assets/a-7Q3KDX9M.md      an ordinary shards entity: filename, media_type, bytes, sha256, blob
```

**The id is the content address** — `a-` plus Crockford base32 of `sha256(bytes)` — so
`asset add` is idempotent by content: identical bytes return the same id, write nothing, do not
bump `updated`, exit 0, and say so on stderr. Ingest is **copy only**; `move` and `link` were
rejected as a data-loss footgun. The blob is written **before** the sidecar, and a failed sidecar
write unlinks the blob: a crash can leave an orphan blob that `asset gc` finds, never a sidecar
pointing at nothing. The source extension is kept only when it is lowercase `[a-z0-9]{1,12}`;
the original filename is preserved in frontmatter as data, never as a path component, so a
hostile filename can never traverse.

`asset attach a-X TARGET` appends `![[a-7Q3KDX9M.png]]` to the target's body through the ordinary
append path and links both `related` lists. Assets sit outside those lenses' default space set,
so pass `--space notes,tasks,memories,assets` to see the pair in `graph`/`build-context`. `asset path` prints the absolute blob path and nothing else — that is what gets piped into
an image tool. `asset remove` on a still-referenced asset is exit 2 unless you pass `--force`.

### `shards search`

```
shards search [QUERY] [--type T] [--tags CSV]... [--owner O] [--status CSV] [--kind K]
            [--project ID] [--space CSV] [--engine auto|indexed|builtin|substring] [--limit 10]
            [--threshold F] [--meta-only] [--full] [--health]
```

Output is **always** one JSON array line on stdout. `--tags` is comma-split *and* repeatable and
every tag is ANDed; `--status` is a CSV union whose unknown value is exit 2, exactly as on
`task list`. With no query it becomes an exact tag pull (`score = 1.0`, metadata only). Hit keys,
in order: `id`, `type`, `title`, `score`, `path` always; then `tags`, `owner`, `updated`,
`snippet` and `space` when they apply. There is no `body` key — `--full` overloads `snippet`.
`--project ID` scopes hits to one project's envelope — its notes, tasks and memories, by the
same rules `shards project` reports. The seed resolves before any engine work: an id that does not
resolve exits 3 with `candidates`, and a foreign file answers
`seed is not shards-native (no shards id)`.

Engines:

| `--engine` | Behaviour |
|---|---|
| `auto` (default) | `indexed` when `[search].hybrid` is on, a collection is configured and the binary is on `PATH`; otherwise the built-in engine |
| `indexed` | the `indexed` branch even with `hybrid = false`; degrades with the standard notice when unavailable |
| `builtin` | BM25-lite over the corpus, with the four legacy tiers (title-exact 1.0, title-substring 0.8, tag 0.6, body 0.4) kept as score floors |
| `substring` | the legacy scoring and head-of-body snippets, byte-for-byte |

`indexed` invocations get a 30-second wall clock; a timeout, a missing binary or a non-zero exit
degrades to the built-in engine with one stderr notice and is never an error. `--space` defaults
to `[search].spaces` (notes, tasks, memories, assets — scratch is opt-in). `--health`
short-circuits before everything else, never shells `indexed`, and reports which branch would run
and why:

```json
{"mode":"fallback","hybrid_configured":true,"collection":null,
 "daemon_up":false,"indexed_binary_available":false,
 "reason":"no collection configured ([search].collection unset)"}
```

`--threshold` resolves as the flag, then `[search].threshold` **only when it is physically
present in the TOML**, then the engine's own `0.4` floor. That is why `shards init` omits the key:
writing the nominal `0.65` makes the tag and body tiers unreachable.

Two commands keep an external index fresh, and both are optional:

```bash
shards reindex               # `indexed index create <root> --collection C`; always exit 0
shards watch                 # foreground watcher: reconcile misfiled files + incremental index
shards watch --once          # one sweep and exit
```

`shards watch` is an accelerator, never a gatekeeper: every command behaves identically whether or
not a watcher is running. A second watcher on the same vault exits 4.

### `shards todoist`

Mirrors Todoist into the tasks space and, for projects you allow, pushes local changes back.

```toml
[todoist]
token_env = "TODOIST_API_TOKEN"   # env var holding the API token; a .env beside the config or in the vault root also works
projects = ["Work", "Home"]       # push allow-list; empty pushes nothing
base_url = "https://api.todoist.com"
```

```
shards todoist pull [--dry-run]      # mirror every project into tasks; read-only toward Todoist
shards todoist projects              # list projects and whether each is pushed
shards todoist sync [--dry-run]      # pull, merge per field, push allow-listed local changes
```

- `pull` creates and updates task files for every Todoist project. A pulled task whose file you
  edited is reported `diverged` and left alone.
- `sync` compares each linked task with the last agreed snapshot in `.shards/todoist/<id>.json`.
  A change on one side wins for that field; a local change reaches Todoist only for a listed
  project. If both sides changed one field, Todoist wins and your version is copied to
  `tasks/.conflicts/<id>.<stamp>.md`.
- Todoist owns the next occurrence of a recurring task: a tick or `task finish` sends one close.
- A task deleted in Todoist moves to the platform Trash; a file you delete here closes the task
  in Todoist (listed projects only) and leaves a marker in `.shards/todoist/deleted/` so the next
  pull does not bring it back. To restore: move the file back out of the Trash, or reopen the
  task in Todoist.
- `--dry-run` writes and sends nothing. `--json` prints the report. The token never appears in
  output.

### Lenses and admin

Read-only lenses, all accepting `--space CSV`: `recent-activity` (`--since`, `--owner`, `--mine`,
`--limit`), `build-context SEED_ID` (`--depth`), `graph SEED_ID` (`--depth`,
`--direction out|in|both`), `project PROJECT_ID`, and `session-start` (`--owner`, `--team`,
`--meta-only`, `--no-memories`, `--budget`). `session-start` composes tasks → mentions →
memories → recent activity, deduped by id with the earlier section winning and a `reason` on
every entry; `--budget N` trims bodies first, then whole entries, and records the drop as one
final `{"reason": "truncated", "dropped": N}` entry.

Admin: `shards init`, `shards status`, `shards reindex`, `shards watch`,
`shards dashboard` (a live read-only terminal screen over the vault; `q` quits),
`shards config {path,show,get,set}`, `shards completions SHELL`, `shards mcp`. `shards status` is
strictly read-only and reports counts per space, freshness, dangling links (capped at 50, with
the real total alongside), stale locks, the per-agent claim breakdown, the dependency summary
(`blocked`, `ready`, `cycles`, `dangling_blockers`), every resolved space path and watcher
liveness. There is no `shards doctor`: `status` plus `config show` cover it.

### Exit codes and errors

| code | meaning |
|---|---|
| 0 | ok |
| 1 | io / infrastructure (`io error: {e}`); a declined delete prompt; an internal error |
| 2 | validation: a bad enum value, sort, tag spec or direction; an ambiguous slug; an unknown owner; a sandbox escape; a disabled space; a missing config; no body on a headless path; the delete guard; a referenced `asset remove`; a self-edge or a cycle; a non-finite `--threshold`; an unknown or wrong-typed `config set` key; a document over the 4 MiB readable limit; a parse failure; the no-args help case |
| 3 | not found — including any corrupt-frontmatter entity on a read or amend verb (kind `not_found`; it stays deletable, which is the repair path), a truncated or unparsable task file on a write (kind `malformed`, which names the file and deletes nothing), and `task next` with nothing ready |
| 4 | claim conflict, contended lock, a description write refused against a stale `--expect-sha256`, a second `shards watch` |
| 5 | blocked: `task claim --strict` / `task next --strict --claim` on a task with an unsatisfied blocker |

There is never a backtrace: a panic that escapes prints `internal error: {msg}` and exits 1.

Human mode writes one plain-text line to stderr. Under `--json`, a failure writes **one JSON
object** to stderr instead, with identical exit codes:

```json
{"kind":"not_found","message":"note not found: nope",
 "next_action":"check the id and retry, or list to find the right one",
 "id_or_slug":"nope","candidates":["n-1WVR"]}
```

`candidates` appears on a not-found (near misses by edit distance), `retry_after_ms` on a lock
conflict. Degradation notices — the substring fallback, a blocked claim, a duplicate title, a
dangling rename — are one stderr line, suppressed by `--quiet`, and **never** enter a payload.

**Delete guard**, on `note delete`, `task delete`, `memory forget`, `scratch clear` and
`asset remove`: `--force` deletes immediately; without it, a machine path (`--json`/`--quiet`) or
a non-tty is exit 2 with nothing removed, and a tty prompts `Delete {id}? [y/N]: ` (anything but
`y` is exit 1). A delete moves the file to the platform Trash and the payload names where
(`"trash": {"path", "system"}`); with no Trash reachable it moves to `<vault>/.shards/trash/` and
says so, and `SHARDS_TRASH=off` refuses instead of unlinking. Versioning is the vault owner's job.

---

## Compatibility with a Python-era vault

A vault written by shards 0.1.0 is read as-is. The reader accepts everything PyYAML wrote —
alphabetically sorted keys, space-separated timestamps (`2026-09-05 07:27:02.307028+00:00`),
bare dates, naive datetimes, non-UTC offsets, quoted scalars, anchors and aliases, `null`, `[]`,
and any unknown key including one literally named `extra`. Unknown keys round-trip in place and
are never dropped; a file shards only reads is never rewritten.

On the **first write** to a file, shards re-emits it in its own canonical form. Four things
change, and nothing else does:

1. **Key order** is the model's declaration order (`id, type, title, tags, owner, created,
   updated, related, …space-specific…`) followed by unknown keys in their original order —
   readable for a human and for a Markdown editor, rather than alphabetical.
2. **Timestamps shards sets** are RFC 3339 UTC `YYYY-MM-DDTHH:MM:SSZ` (with `.ffffff` only when
   non-zero) instead of PyYAML's space-separated `+00:00` form. Scalars shards did not modify are
   re-emitted verbatim from their preserved raw text.
3. **One trailing newline** at end of file, where the Python era stripped it.
4. **The actor stamp appears** — `updated_by` (and, on a create, `created_by`) is added when an
   identity resolves, plus `line_digest` for the managed body line a legacy file gains.

Compatibility is *semantic*, not byte-level: a checked-in Python-written vault
(`tests/fixtures/python-vault/`) gates the test suite on every typed field, every unknown key and
every listing order surviving a load → dump → load round trip. Machine JSON pins key **order**,
not whitespace. Existing ids are never recomputed, so no id ever changes.

---

## MCP

```bash
shards mcp        # the stdio MCP server
shards-mcp        # the same server, as its own binary (what the plugin bundle wires up)
```

JSON-RPC 2.0 over stdio, newline-delimited, protocol `2025-06-18`. On connect the server sends an
`instructions` block built from your live config — your resolved identity, the valid-owner
roster, the vault path, the current search mode and which-space-wins guidance — so a client is
oriented before making any tool call, with no separate skill required. A config that fails to
load is never fatal: tools then fail per call with a structured `config_missing` error.

**43 tools**, each carrying explicit `readOnlyHint` / `idempotentHint` / `destructiveHint`
annotations (RO = read-only, IDEM = idempotent):

| Family | Tools |
|---|---|
| notes | `shards_note_get` (RO), `shards_note_list` (RO), `shards_note_new`, `shards_note_append`, `shards_note_update` (IDEM), `shards_note_adopt` (IDEM), `shards_note_claim`, `shards_note_release` (IDEM) |
| tasks | `shards_task_get` (RO), `shards_task_list` (RO), `shards_task_new`, `shards_task_append`, `shards_task_claim` (IDEM), `shards_task_release` (IDEM), `shards_task_finish`, `shards_task_update` (IDEM), **`shards_task_cancel` (DESTRUCTIVE)**, `shards_task_block` (IDEM), `shards_task_unblock` (IDEM), `shards_task_next` |
| memories | `shards_memory_new`, `shards_memory_append`, `shards_memory_update` (IDEM), `shards_memory_supersede` (IDEM), **`shards_memory_forget` (DESTRUCTIVE)**, `shards_memory_get` (RO), `shards_memory_list` (RO), `shards_memory_recall` (RO) |
| scratch | `shards_scratch_set` (IDEM), `shards_scratch_append`, `shards_scratch_get` (RO), `shards_scratch_list` (RO) |
| assets | `shards_asset_get` (RO), `shards_asset_list` (RO), `shards_asset_attach` (IDEM) |
| search + lenses | `shards_search` (RO), `shards_health` (RO), `shards_recent_activity` (RO), `shards_build_context` (RO), `shards_graph` (RO), `shards_project` (RO), `shards_session_start` (RO) |
| guide | `shards_guide` (RO): the claim protocol and playbook, served from the shipped skills; local only, not exposed remotely |

`shards_task_finish` carries no `idempotentHint`: a recurring finish advances the series, so a
repeat is not a no-op.

Memory is the one space an agent curates rather than only appends to: `shards_memory_supersede`
retires a belief in favour of the memory that replaces it, and `shards_memory_forget` deletes one
outright. Both are the `destructiveHint` set together with `shards_task_cancel` — cancelling a task
and forgetting a memory are the only two writes nothing can undo. **Not exposed over MCP:**
`note delete`, `task delete`, `scratch clear`, `asset remove`, `asset add` (it reads an arbitrary
filesystem path — a human act), `asset gc`, and all admin (`init`, `status`, `reindex`, `watch`,
`dashboard`, `config`, `completions`, `daemon`). No registered tool name contains `delete`,
`daemon`, `reindex` or `status`. Failures
cross as the same structured envelope the CLI emits under `--json`, never a stack trace.

A client may mount a subset instead of the whole table: `shards mcp --tools memory` (or
`SHARDS_MCP_TOOLS=memory` for the `shards-mcp` shim) lists and accepts only the eight memory tools,
so a cloud session can be given a memory without being given the vault.

Register the server by hand with any MCP-capable client:

```json
{
  "mcpServers": {
    "shards": {
      "command": "shards-mcp"
    }
  }
}
```

### Local agent harness (source verified)

The candidate harness packages Shards MCP with two shared skills: `using-shards`
requires task intake, verified claims, progress and checkpoints in operator-enrolled
projects; `shards` supplies the vault-coherence playbook. Command hooks add startup
context and tested lifecycle guards. They add no core verb, task field or daemon.
Standalone MCP use in an unenrolled project retains its existing behavior.

**Activation is pending.** Candidate hooks have not been installed, trusted or run
inside the real hosts. Disposable probes observed hook primitives and packaged
read-only MCP calls with a deterministic localhost model on Claude Code `2.1.314`
and app-bundled Codex `0.165.0-alpha.1.2` on macOS. These are exact tested pins,
not minimum versions. Other versions, native desktop conversation wiring and
uncovered tool paths need separate verification. See the
[capability report](docs/research/local-agent-harness/2026-10-30-local-agent-harness-capabilities.md)
and [package-loading evidence](docs/research/local-agent-harness/2026-10-30-package-loading.md).

Installed hooks run the packaged Rust `shards-harness` executable. They require
an initialized Shards configuration with a valid acting identity, but require
neither Python nor Node. The executable calls the existing core readers and MCP
dispatcher directly. Each native package targets a specific operating system and
CPU architecture; use a package built for the destination machine.

Package development uses the existing Rust toolchain and Node `24.15.0` for the
TypeScript builder and tests. It adds no third-party dependency.

Build separate host artifacts from the repository root. Each output directory must
be absent, with an existing parent. The output directory itself is the plugin:

```bash
cargo build --release --bin shards-harness
node scripts/package-agent-plugin.ts --host claude --binary target/release/shards-harness --output /absolute/absent-claude-directory
node scripts/package-agent-plugin.ts --host codex --binary target/release/shards-harness --output /absolute/absent-codex-directory
```

`--source /absolute/plugin-source` optionally selects another `plugins/shards`
source tree. Packaging creates files only; it neither installs nor trusts hooks.
Claude uses `.claude-plugin/plugin.json`, `.mcp.json` and `hooks/hooks.json`.
The tested Codex parser requires the legacy `.codex-plugin/plugin.json`, with
`hooks: "./hooks/codex.json"`, `mcpServers: "./mcp.json"` and
`skills: "./skills/"`. Its artifact deliberately has no root `plugin.json`:
the portable root manifest's hook preview was silent on the tested build.
Both artifacts use the release-managed Shards package version and share the native
executable and skills. `native-target.json` records the verified executable target
and SHA256 digest; the packaged binary has executable mode `0755`.

After the owner approves activation, load the relevant artifact through that host's
normal local-plugin flow, review the six hook commands and grant normal host hook
trust. Confirm both skills and the Shards MCP connection before enrolling a
project. Installation, trust, enrollment and an observed lifecycle run are separate
checks. Do not edit installed plugin caches. The
[activation checklist](docs/spec/flows/delivery/plan-feature-sequence-2.md#local-harness-activation-follow-up)
keeps these checks open until each host has run the candidate.

Enrollment is an explicit `.shards-harness.json` at the requested project root:

```json
{
  "version": 1,
  "enabled": true,
  "config_path": "/absolute/path/to/shards-config.toml"
}
```

Use an absolute config path. A missing profile leaves the project unenrolled;
`enabled: false` disables participation. Malformed profiles block work with a
repair message. The nearest profile applies within the repository boundary.
Launch the host with the existing `SHARDS_CONFIG_PATH` set to that same config,
then reconnect MCP. The guard compares the inherited effective core, spaces and
sandbox with the enrolled config and refuses a mismatch, so MCP and hooks cannot
silently use different vaults.

Before supported work tools run, the agent must verify its claim and append a start
record. Shards orientation, skill loading, clarification and bounded connection
repair remain possible before binding. A shell command does not bypass the guard
merely because it contains `shards`. The skills allow the observed safe MCP
namespace aliases; their `allowed-tools` list the 41 non-destructive tools, with
`shards_task_cancel` and `shards_memory_forget` withheld so they always ask first.
A passing guard returns `{}` and leaves the host's native approval policy in force.

After work, the agent records evidence and the next actor before yielding. Hooks
permit at most one stop continuation and never automatically finish, cancel or
release a task. Runtime receipts live under
`${XDG_RUNTIME_DIR:-$HOME/.local/state}/shards/harness`, outside the vault.
Verified retirement permits a next task, resume or handoff and rejects late
callbacks from an earlier binding generation. If another surface finishes or cancels
the task, further work and generic progress appends stay blocked. Only a complete
`State: handoff` checkpoint with `Changed`, `Checked`, `Remaining` and `Next` fields
can reconcile that terminal observation. The guard verifies the actual new append
through the canonical reader and retires local binding ownership, so the session
can bind its next task. This records an observation; it neither invents a successful
finish/cancel call nor changes the task lifecycle.

Ordinary work stops before receipt capacity is exhausted. Append a current
checkpoint, then release/finish or record the terminal handoff to retire the binding
before taking the next task. Existing full receipts retain two lifecycle recovery
slots. Each new generation starts a bounded active reference set; retired snapshots
and original call reservations remain on disk to reject older replays. Runtime
storage therefore grows with retired generations; do not delete markers to reclaim
ownership. Unknown foreign sessions still require explicit host-state evidence.

If recording fails, keep the task unfinished, diagnose the CLI/config/MCP connection
and reconnect. Do not blindly retry an uncertain mutation or remove another
session's binding. A denial can emit a request ID for a one-use operator exception.
The operator runs this command outside participating agent tools:

```bash
/absolute/plugin-directory/bin/shards-harness --operator-exception REQUEST_ID --reason 'specific approved reason'
```

Keep the denied native question/turn active while the operator grants the request.
The grant applies once to the exact project/config, host, session, delegate, turn,
tool name and input digest. A different turn does not inherit it. The grant keeps
native host approvals and remains a local cooperation convention, not authenticated
operator identity. Agents must not self-grant. Literal searches such as
`rg -- '--operator-exception' README.md` follow the ordinary binding and native
permission checks; they do not invoke the grant command.

Coverage remains bounded by host hook delivery. Hosted or specialized tools may
skip hooks, and `write_stdin` does not repeat PreToolUse for a running process.
PostToolUse cannot undo effects. Tested guard logic and a loaded package do not
establish live enforcement. The
[persistent technical contract](docs/spec/tech/surfaces/tech-surfaces-local-agent-harness-1.md#local-agent-harness)
records the lifecycle and local-trust boundary. The
[verification report](docs/research/local-agent-harness/2026-10-31-native-agent-harness-verification.md)
records observed checks and their limits.

---

## Migrating from the Python-era version

The vault needs no migration (see
[Compatibility with a Python-era vault](#compatibility-with-a-python-era-vault)), and neither
does the config. Five things changed on the surface:

- **The daemon is gone.** `shards daemon start|stop|status` still parses — it is a hidden,
  non-spawning shim that keeps every key, string and exit code so no existing script crashes —
  but nothing runs in the background any more. A full-vault scan in Rust is milliseconds, so
  every command reads disk directly and a write is visible to the very next read by
  construction. What the daemon did for search freshness and folder reconciliation is now
  **`shards watch`**, an explicit foreground process you start when you want it.
  `recent-activity` no longer emits `daemon down, scanning the folder directly`, because the
  direct scan is the only path; `search --health` keeps its `daemon_up` key at the same position
  and now reports watcher liveness.
- **Errors under `--json` are a JSON object on stderr**, not plain text. Human mode, stdout and
  every exit code are unchanged.
- **`--blocks` / `--blocked-by` are live**, not inert: they are cycle-checked and mirrored, and
  **exit code 5** is now reachable from `task claim --strict`. `--limit -1` keeps its meaning
  (negative is unbounded) and now parses in both the space-separated and the `--limit=-1`
  form. `task list` no longer reads `--limit 0` as "no rows": it is exit 2 naming `--all`, the
  one spelling for complete enumeration (shards#72).
- **`--help` is clap's rendering**, not rich's — no box drawing, and a bracketed string prints
  literally (`Owner identity (must be in [tasks].collections).`). Every usage line, ordering,
  help string, default and required marker is preserved; only the frame changed.
- **New keys are appended, never moved.** `shards status` keeps every key at its old position and
  adds the per-space, dependency, spaces and watcher groups after `agents` (with
  `dangling_links` now capped at 50 and `dangling_links_total` carrying the real count);
  `task get` appends `"ready"` after `body`, with `body_sha256` last; `session-start` gains
  `reason: "memory"` entries,
  `--no-memories` and `--budget`. Unknown config tables and keys are now ignored rather than
  rejected, so a fleet mid-upgrade keeps working.

Everything else — every flag, default, output line, key order, stderr notice and exit code — is
preserved. `shards --version` prints the product version (`0.2.0` in this release).
