---
type: tech
applies: "**"
updated: 2026-12-26
---

# design: Accents

## Accents

Two colours, and they never swap jobs.

**Graphite** (`--sh-tone`, `--sh-selection`): selection fill, the 2px focus ring at 2px offset, links,
progress, the current step in a graph, and the one filled primary button of a view.

**Carnelian** (`--sh-carnelian`) is text or a 6px dot: never a fill, tint, border or button, also
not for delete.

| Signal | Shown as |
|---|---|
| An agent waits for an answer | dot and "needs you" |
| Overdue | the word "overdue" replaces the date; the detail shows the date and "overdue" |
| Conflict or error | the error word turns carnelian |

**One signal per view.** When several things qualify, keep the strongest and leave the rest
neutral: needs you, then error or conflict, then overdue. When several rows share the strongest
signal, the section label says it once with the dot ("3 need you", "5 overdue") and the rows say it
in muted text. With one row, the row carries it. The dot on Waiting on me in the sidebar is hidden
while the open view shows its own signal. The carnelian piece of the mark does not count.

| State | Looks like |
|---|---|
| Ready | a plain row |
| Selected | selection fill, radius 14 |
| Claimed by an agent | tile and name |
| Blocked | muted title and the word |
| Needs you | carnelian dot and words |
| Overdue | carnelian word in place of the date |
| Done | muted title, filled completion check |

Parent: [Section index](README.md).
