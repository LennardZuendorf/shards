---
type: flow
updated: 2026-12-27
---

# product-cli: Terminal styling

## Terminal styling

Styling is a presentation layer for a human at a terminal. It never changes what a machine reads:
piped output, `--json`, `--quiet`, `--version`, exit codes 0–5, the stderr JSON error shape and
MCP output are the same with or without it. One seam decides it; every renderer asks it.

**Colour and weight** apply when the stream is a terminal and none of `NO_COLOR`, `TERM=dumb`,
`--json` or `--quiet` is in effect. A background colour is never set. The CLI is quiet by default:

| Role | Use | 24-bit | 256 | 16 |
|---|---|---|---|---|
| default | titles, messages, states | unset | unset | unset |
| bold | who did it | SGR 1 | SGR 1 | SGR 1 |
| dim | ids, empty cells, hints, footers | SGR 2 | SGR 2 | SGR 2 |
| carnelian | conflict, error, needs you | `#D95F2D` | 166 | 33 |

Carnelian is the only hue a row may carry: one word per output, and it spells out the state. The
CLI is Graphite, so everything else keeps the terminal's own colour. Status words are never
coloured.

**Rows.** Same columns and order, padded instead of tab-separated, a dim footer such as
`3 tasks · 1 claimed` (`·` is the only separator), no glyphs. In a task row your own identity
reads `you` in bold, with no hue: `[core].me`, else the acting identity. Dates stay ISO.

**Errors.** Two lines at most: the `kind` in carnelian, the message in the default foreground,
then a dim `next  …` line with `next_action`.

**The mark** appears where a person arrives, never where work is listed: large (12×6) on the
first `shards init`, medium (8×4) on `shards` with no command, small (6×3) in the dashboard
header. Quarter-block characters, foreground only; notes take the terminal's own colour, tasks
carnelian, memories `#A39C90`/248/37, scratch `#6E675D`/242/90. `NO_COLOR` draws it in the
foreground colour. No mark when not a terminal, `TERM=dumb`, `--json`, `--quiet`, or a locale
without UTF-8 (first of `LC_ALL`, `LC_CTYPE`, `LANG` that is set).

**Home and help.** `shards` with no command shows the mark, `shards <version>`, the tagline
`Productivity for humans and agents, in Markdown you own.`, one next step
(`shards task next --claim`) and the commands grouped by what they do: **work** (task, project,
session-start, dashboard, watch, agent), **recall** (note, memory, search, graph, build-context,
recent-activity), **hold** (scratch, asset), **connect** (mcp, sync, todoist), **set up** (init,
config, status, reindex, daemon, completions, install). `--help` lists each command with its
description under the same groups, then the global flags, without the mark. Terminal only; `NO_COLOR` keeps the
layout on bare `shards` with no escape bytes. Piped runs keep the parser's own help text.

Parent: [Section index](README.md).
