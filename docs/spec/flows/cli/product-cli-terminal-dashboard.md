---
type: flow
updated: 2026-12-27
---

# product-cli: Terminal dashboard

## Terminal dashboard

`shards dashboard` is a read-only terminal view for operators who stay in the shell.

- Header: the small [mark](product-cli-tty-styling.md), `shards`, the vault path, and counts in
  words (`2 working, 1 ready`); at the right the mine filter, the frame clock and the tick.
- Four fixed panes, never reordered, no boxes: **Tasks** and **Agents** on top, **Recent** and
  **Vault** below. A bold title and space separate them; the focused title is underlined,
  with colour or without.
- Tasks list claimed, ready, then blocked. Each row ends in one word: the claimer (`you` in
  bold), `ready` or `blocked`. A claimed task with an open blocker appears once, as `blocked`.
- Waiting means tagged `needs-input` or `awaiting-input`. An agent that holds such a task reads
  `needs you`; a released one, which nobody holds, reads `needs you` on its own task row. Waiting
  rows are listed first in their pane. One carnelian word per view: with several, one title says
  `N need you` (Agents when every one is an agent's, else Tasks) and the rows stay dim.
  Otherwise an agent shows its non-zero counts in words, else
  `idle`; counts that do not fit beside the name are left out from the end.
- A narrow pane cuts the title first and the right-hand word only past half the line. `needs you`
  and `N need you` are never cut: the name or title gives way instead.
- Calm empty states, never a spinner: "no agents yet", "no tasks — all clear",
  "no recent activity", "healthy".
- One key line. `q` / Ctrl-C quit, `r` refresh, `m` toggle mine, `Tab` next pane, `↑`/`↓` scroll.
  No key claims, edits or deletes anything.
- The same colour and mark conditions as the rest of the CLI apply.

---

Parent: [Section index](README.md).
