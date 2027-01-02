# Shards desktop

The Shards app for macOS: a Tauri 2 shell around a React 19, Vite and Tailwind 4 interface. All vault
work goes through the Rust host, so the UI never reads or writes Markdown itself.

This page is for working on the app.

## Run

You need the pinned Rust toolchain, Node 24 and pnpm. Run everything from the repository root.

```bash
cargo build -p shards -p shards-host --bins
bash scripts/demo-vault.sh --force        # demo vault in /tmp/shards-demo
pnpm -C apps/desktop install
```

**In a browser**, with the host in one terminal and Vite in another:

```bash
./target/debug/shards --config /tmp/shards-demo/config.toml daemon stop
cargo run -p shards-host --bin shards-host -- --config /tmp/shards-demo/config.toml   # port 7878
pnpm -C apps/desktop dev                                                             # port 5173
```

**As a desktop window:**

```bash
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml pnpm -C apps/desktop tauri dev
```

`demo-vault.sh --empty` shows the first-run screens instead. For several worktrees at once, give each
its own ports (no `--` before `--port`, or Vite ignores it):

```bash
cargo run -p shards-host --bin shards-host -- --config /path/config.toml --port 7981
SHARDS_HOST_URL=http://127.0.0.1:7981 pnpm -C apps/desktop dev --port 5181 --strictPort
```

App bundles are covered in [Development](../../docs/development.md).

### Keyboard

| Keys | Action |
|---|---|
| `q` | Quick add |
| `⌘K` · `/` | Command menu · search |
| `g` then `i` `t` `u` `w` | Inbox, Today, Upcoming, Waiting on me |
| `g` then `a` `m` `s` `n` | Agents, Memories, Scratchpads, Notes |
| `⌘\` · `[` | Focus mode · sidebar |
| `⌘Z` · `Esc` | Undo · close the detail pane |
| `?` | All shortcuts |

Quick add understands `#project /section @label p1 +assignee fri 10am every week {deadline}`.

## Develop

```bash
pnpm -C apps/desktop lint     # oxlint
pnpm -C apps/desktop test     # vitest
pnpm -C apps/desktop build    # type-check and production build
pnpm -C apps/desktop a11y     # accessibility and layout checks in Chromium
```

`a11y` needs Chromium once: `pnpm -C apps/desktop exec playwright install chromium`. It uses fixtures
instead of a host, scans the main views and overlays in light and dark against WCAG 2.0 and 2.1 A/AA,
and checks for clipping at 200% zoom. Only findings missing from `a11y-baseline.json` fail the run.
Fix a new finding, or update the baseline with `pnpm -C apps/desktop a11y --update-baseline` and explain
why in the pull request. It does not replace a VoiceOver pass.

### Component registry tooling

Install the desktop dependencies and open the repository root in your MCP client. The project
configuration for Codex (`.codex/config.toml`) and Claude Code (`.mcp.json`) starts the same server.
Trust the project configuration and reload the client to discover it.

```bash
pnpm -C apps/desktop exec shadcn mcp
```

The server reads `apps/desktop/components.json` and discovers both shadcn and `@animate-ui`. Use the
registry for individual source items. Desktop primitives use the pinned Animate UI Base UI adapters
in the shared shadcn wrappers. Review registry dependencies and the diff before adding components.
The repo-local [Tauri and React skill](../../.agents/skills/tauri-react/SKILL.md) covers this workflow.

## Layout

| Path | What |
|---|---|
| `src/app/` | Shell: sidebar, routes, command menu, quick add, detail pane, theme |
| `src/views/` | One folder per area: tasks, agents, memories, notes, scratch, settings |
| `src/components/` | Shared and per-area components, shadcn wrappers in `ui/`, vendored effects in `animate-ui/` |
| `src/lib/transport.ts` | The only way to the host: Tauri IPC in the app, HTTP in the browser |
| `src/lib/api/`, `src/lib/query.ts` | Typed host calls, caching, optimistic updates and undo |
| `src/lib/quickadd/` | The quick-add parser |
| `src/styles/flint.css` | Design tokens, light and dark |
| `src-tauri/` | The Rust shell and its permissions |

To install the app, see the [main README](../../README.md#install).
