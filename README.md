<div align="center">

<picture>
  <img src="docs/img/header.png" alt="shards: a line drawing of a task moving from open to claimed to done. Tasks for humans and agents, in Markdown you own." width="100%">
</picture>

### Tasks for humans and agents, in Markdown you own

[![release](https://img.shields.io/github/v/release/LennardZuendorf/shards?include_prereleases&sort=semver)](https://github.com/LennardZuendorf/shards/releases)
[![license: Sustainable Use](https://img.shields.io/badge/license-Sustainable%20Use-blue)](LICENSE)
[![rust 1.94](https://img.shields.io/badge/rust-1.94-000000?logo=rust&logoColor=white)](rust-toolchain.toml)
[![CI](https://github.com/LennardZuendorf/shards/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/LennardZuendorf/shards/actions/workflows/ci.yml)

[Install](#install) · [First run](#first-run) · [CLI reference](docs/cli-reference.md) · [MCP reference](docs/mcp-reference.md) · [Roadmap](#roadmap) · [Docs](#docs)

</div>

> [!NOTE]
> **Public preview, v0.4.1.** The `shards` CLI, the `shards-mcp` stdio server and a macOS 13.3+
> desktop app (ad-hoc signed, not notarized). Sync, hosted MCP and teams are planned, not shipped.
> Claims are a cooperation signal between agents you trust, not a security boundary.

---

**v0.4.1 is the current public preview:** the `shards` CLI, the `shards-mcp` stdio server and a
macOS desktop app. Task model v2 is in — due dates, deadlines, recurrence, subtasks, sections and
the `urgent` priority. Sync, hosted MCP and teams are not.

Shards gives you Todoist-grade task management in a folder of plain Markdown files, and gives
your agents the same folder as first-class teammates. You plan in the app; an agent claims a task
from the CLI or MCP, works it, finishes it. Its memories and scratchpads live beside your notes in
the same vault. No database, no account, and every file opens in whatever editor, grep or git you
already use.

**Key features:**

- **Tasks that agents can actually work.** `owner` is the accountable assignee and `claimed_by`
  the delegate executing now; claim, release, finish and cancel are atomic, and a live dependency
  graph gives derived readiness plus `task next` for the next unblocked item.
- **Task model v2.** `urgent` priority, `due` (date or date-time), `deadline`, recurrence as an
  RRULE subset, subtasks, sections and manual order — all optional fields on plain frontmatter, so
  a v1 task stays valid.
- **One core, three surfaces.** Cold-start-under-10 ms CLI with `--json` everywhere, a 42-tool
  stdio MCP server with capability annotations, and the Tauri app — all over the same folder, none
  depending on another running.
- **Recall without a second store.** Memories rank by match, importance and recency beside notes
  and search. Point `search` at [`indexed`](https://github.com/LennardZuendorf/indexed)
  (`>= v0.0.11`, the `indexed.search/1` payload) for semantic ranking, or run the built-in
  BM25-lite engine with nothing installed. An `indexed` installed in a virtualenv is not on
  `PATH`: set `SHARDS_INDEXED_BIN=/path/to/.venv/bin/indexed` (`~` is expanded).

## Install

macOS 13.3+ (Apple Silicon and Intel) or Linux for the CLI and MCP. There is no Linux or Windows
desktop app. The two Homebrew packages track the newest published release:

```bash
brew install LennardZuendorf/tap/shards-cli          # shards + shards-mcp
brew install --cask LennardZuendorf/tap/shards       # the desktop app, both tools bundled
```

The first DMGs are ad-hoc signed and not notarized, so macOS asks for per-app approval on first
launch. Release flow: [docs/releases.md](docs/releases.md).

From source (Rust 1.94+, pinned in [rust-toolchain.toml](rust-toolchain.toml)):

```bash
./scripts/install.sh          # CLI, local MCP, harness and shards-daemon into ~/.cargo/bin
```

**Name clash:** Crystal's package manager also installs a `shards`
binary. If `shards --version` does not print Shards, put `~/.cargo/bin` before the Crystal
directory in `PATH`.

## First run

```bash
shards init
```

`init` writes `~/.shards/config.toml` (or `$SHARDS_CONFIG_PATH` when set) and creates the vault
directory — nothing else. Space folders appear on first write, so pointing Shards at a folder you
already have scatters no empty directories. Re-running is safe: without `--force` it refuses
(exit 2) rather than open an existing config for writing.

Real output from an isolated `$HOME`, nothing configured:

```console
$ shards init
wrote config to /home/you/.shards/config.toml

$ shards task new "Ship the rename" --priority high
created t-H99K

$ shards task new "Write the changelog" --owner aurora --body "One paragraph per shipped feature"
created t-XV9Q

$ shards task list
t-XV9Q	open	-	-	-	Write the changelog
t-H99K	open	-	-	high	Ship the rename

$ shards note new "Vault conventions" --body "Tasks live in tasks/open." --type note
created n-1Q7C

$ shards memory new "operator prefers terse output" --kind preference --importance 4 \
    --body "Terse. No prose."
created m-1MHC

$ shards search terse
search: using substring fallback (indexed unavailable)
[{"id":"m-1MHC","type":"memory","title":"operator prefers terse output","score":0.8,"path":"/home/you/.shards/vault/memories/m-1MHC.md","owner":"agent","updated":"2026-12-02T21:27:36.405739Z","snippet":"Terse. No prose.","space":"memories"}]
```

IDs are content-derived hashes, so yours differ. `search` always prints one JSON array line on
stdout; the engine notice goes to stderr. With `[search].collection` set but no `indexed` found,
the notice also says `set SHARDS_INDEXED_BIN=/path/to/indexed (e.g. a virtualenv's bin/indexed)`.

**Wire an agent.** Configure your MCP client to launch the stdio adapter. In the source build it connects to the same vault daemon as the desktop and CLI.

```json
{ "mcpServers": { "shards": { "command": "shards-mcp" } } }
```

The tool table, the `readOnlyHint` / `destructiveHint` annotations, the memory-only profile and the
local agent harness are in the [MCP reference](docs/mcp-reference.md).

**Attaching a vault you already have.** `shards init --path ~/my-vault --obsidian` makes that
folder's Markdown the notes space instead of nesting a new `notes/` inside it. It moves nothing and
writes nothing until you ask it to. Read [docs/configuration.md](docs/configuration.md) before you
point Shards at content you care about, and see
[what Shards does not do yet](#what-shards-does-not-do-yet) for the sharp edges.

Building the desktop app from source — browser mode, the Tauri window, a debug bundle — is in
[docs/development.md](docs/development.md).

## What Shards is

One Rust core, three surfaces, one folder:

| Surface | For | State in 0.4.1 |
|---|---|---|
| **Desktop app** — Tauri 2 + React (`apps/desktop`) | People. Monochrome UI; colour only for priority, due dates, agent state and errors. List, Table and Board layouts with grouping, sorting, a filter query bar and saved views; ⌘K, quick add, a detail pane, and live refresh when an agent edits a file. Agents appear as teammates with their memories and scratchpads, and a **Waiting on me** queue collects everything blocked on you. | macOS preview, ad-hoc signed |
| **`shards` CLI** | Scripts, terminals and agents: granular verbs over the five spaces, `--json` everywhere, optional resident host in the published 0.4.1 release. | 0.4.1 |
| **`shards-mcp`** | Agents in Claude Code, Cowork and any MCP client: 43 `shards_*` tools over the same verbs, mountable as a memory-only profile. | 0.4.1 |

In the source build, the first vault operation starts `shards-daemon`. The desktop, CLI and local MCP share one process per vault. Use `shards daemon status` to see which process owns it, `shards daemon start` to keep it running, and `shards daemon stop` for a deliberate restart after upgrading the tools. A demand-started daemon exits after five idle minutes. The hosted `shards-server` is a later milestone.

The five **spaces** are configuration, not layout: each is a folder relative to the vault, an
absolute folder, the vault root itself, or `false`. Type and status routing is relative to a space
root, folders are created lazily on first write, and an omitted `[spaces]` table reproduces the
default layout exactly.

- **Shards owns the interface and the writes, not the data.** It coexists with an editor, git, a
  sync client or another MCP server on the same folder.
- **Derived state is never stored.** Readiness, counts and backlinks are computed at read time.
  Writes are atomic, single-entity and idempotent, and a no-op never rewrites the file.

## Screenshots

The Flint desktop UI on the throwaway demo vault (`scripts/demo-vault.sh`).
Light, dark and system appearance. [Verification and limits](docs/design/flint-verification.md).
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

Shards is pre-1.0. Milestones and every open item live in the
[issue tracker](https://github.com/LennardZuendorf/shards/issues); this is the shape as of
2026-12-02. Dates are milestone due dates, and they slip.

| Milestone | Target | Item |
|---|---|---|
| **M2 — Daily driver** | 2026-11-15 | [#101](https://github.com/LennardZuendorf/shards/issues/101) seven consecutive days of owner daily-driver use |
| **M3 — Dogfood 30** | 2027-01-11 | [#99](https://github.com/LennardZuendorf/shards/issues/99) the 30-day owner dogfood, recorded |
| **M4 — Now exit review** | 2027-01-12 | [#102](https://github.com/LennardZuendorf/shards/issues/102) the Now exit decision and the next sync scope |

**Open backlog, no milestone yet** — the other 11 open issues:

- **Agent surfaces** — [#113](https://github.com/LennardZuendorf/shards/issues/113) MCP, skills and hooks across six agent hosts · [#12](https://github.com/LennardZuendorf/shards/issues/12) native harness activation in real hosts · [#112](https://github.com/LennardZuendorf/shards/issues/112) private MCP straight from the vault machine over Tailscale · [#63](https://github.com/LennardZuendorf/shards/issues/63) the setup guide for it.
- **Vault interop** — [#111](https://github.com/LennardZuendorf/shards/issues/111) managed tasks editable in any Markdown editor and Obsidian Tasks · [#109](https://github.com/LennardZuendorf/shards/issues/109) full-vault indexed search and memory recall · [#94](https://github.com/LennardZuendorf/shards/issues/94) AGENTS.md for main and the 42-tool surface.
- **Product shape** — [#146](https://github.com/LennardZuendorf/shards/issues/146) a core server per vault, with the UI, CLI and MCP as consumers · [#114](https://github.com/LennardZuendorf/shards/issues/114) replace Todoist with two-way project sync · [#110](https://github.com/LennardZuendorf/shards/issues/110) prove the shared human + agent kanban workflow · [#100](https://github.com/LennardZuendorf/shards/issues/100) recover the v0.2.0 Apple Silicon Homebrew release.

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
  - `shards reindex` creates one `indexed` collection rooted at the vault, and `--space` is
    applied on both engines, so neither returns rows from spaces you filtered out.
  - The engines still rank differently: BM25-lite over words versus dense vectors over meaning.
    The built-in corpus is `[search].spaces`; `shards search --health` tells you which engine
    would answer.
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

## Docs

- [CLI reference](docs/cli-reference.md) — every verb, flag, output class and exit code.
- [MCP reference](docs/mcp-reference.md) — the 43 tools, annotations, the local agent harness.
- [Configuration](docs/configuration.md) — spaces, search, identity, attaching an existing vault.
- [Compatibility](docs/compatibility.md) — Python-era vaults and the mesh → Shards rename.
- [Development](docs/development.md) — building and running the desktop app from source.
- [Concepts](docs/concepts.md) — spaces, memories vs. notes, atomicity, readiness, vault resolution.
- [Releases](docs/releases.md) — signing, upgrades, and the tag-based release flow.
- [`docs/spec/`](docs/spec) — the product and technical contract; the source of truth.
- [`AGENTS.md`](AGENTS.md) — how to work in this repo.

Sustainable Use License — see [LICENSE](LICENSE). The desktop app vendors animate-ui under its own MIT + Commons Clause licence.
