---
type: flow
updated: 2026-12-10
---

# product-cli: Terminal styling

## Terminal styling

Styling is a presentation layer for a human at a terminal. It never changes what a machine reads.

**When it applies.** Only when stdout is a terminal (`std::io::IsTerminal`) and none of
`NO_COLOR`, `TERM=dumb`, `--json` or `--quiet` is in effect. One seam derives this from stdout and
the environment; every renderer asks it. Piped output is byte-identical to unstyled output.

**Unchanged.** Tab-separated rows, column order, `-` placeholders, `--json`/`--quiet` precedence,
the stderr JSON error shape and exit codes 0–5. The CLI frontend startup target is under 10 ms.
A first vault call that starts the daemon has a separate [budget](../../tech/architecture/tech-performance-budgets.md).
Dates stay ISO in rows and JSON. Relative words appear only in styled output.

**Rows.** Same columns and order, padded instead of tab-separated. Ids and `-` are dim (SGR 2),
actor names bold, and a dim footer such as `3 tasks · 1 claimed`. `·` is the only footer
separator. Status words are never coloured and rows carry no glyphs.

**Errors.** Two lines at most. The `kind` is carnelian (truecolor `#E8622C`, 256-colour 202,
16-colour yellow) and the message is in the default foreground. A second dim line, `next  …`,
carries `next_action`.

**Help.** The header reads `shards 0.3.0  tasks for humans and agents, in Markdown you own`, with
commands grouped by space and no ASCII logo.

**Never** set a background colour.

Parent: [Section index](README.md).
