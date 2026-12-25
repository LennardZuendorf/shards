---
type: tech
applies: "**"
updated: 2026-12-24
---

# design: Components

## Components

| Pattern | Rules |
|---|---|
| Task row | Completion control, readable title, project mark where relevant, worker/owner identity and due metadata; preserve priority, recurrence, labels, deadlines and subtask access |
| Needs-you chip | Carnelian outline chip with a dot, the only carnelian element in a list; named actor, affected task and one real next action; no fabricated question or elapsed time |
| Handoff strip | Show accountable owner and current worker separately; actions use existing assignment and release semantics |
| Agent row | Glyph tile or member PNG, name/handle, derived state, current work and links to memories/scratch; no invented runtime or chat connection |
| Note reader | Folders/Tags selector tabs with one visible tree; file list and filter beside a readable article; paths and active filters stay visible |
| Palette | Contextual task actions precede general navigation only when an active task supplies that context |
| Toast | Other actors one at a time, 4s; the operator's own changes offer Undo for 7s (10s with a second action); errors say what failed and the next action |
| Buttons | One primary per view (fg fill, pill), ghost secondary; destructive is ghost, ellipsis and confirm; the confirming button may use carnelian, never a separate red |
| Task layouts | The View menu offers Layout (List, Table, Board) on Inbox, Today, Project, Label and saved views; Upcoming, Waiting on me, Search and Completed stay List only. The first grouping level controls project board columns. Focus is available in List only |
| Task table | Native table with sticky header and group rows, sort-index badges and a column menu; rows reuse the task row controls; keyboard-only reorder |
| Task board | 312px columns on a 16px radius filled with raise at 42%, cards on a line ring; filters and sort apply; label columns are refused with a caption |
| Row states | Hover is raise at 55% over the card; selection is a warm neutral raise with a line-strong ring; done is a muted-green filled circle with a check and muted struck title; selection surfaces are a warm neutral; at most two chips |
| Query bar and saved views | One 44px bar with an input-colour boundary and inline errors; saved views are a sidebar group with a modified dot and a Move up / Move down menu |
| Empty state | Compact factual text with a relevant next action, per [empty states](design-empty-states.md) |
| Error state | Distinct from empty: a plain line icon, no art, explicit wording and the next action |
| Waiting kind badges | `Needs input` and `Blocked` are neutral outline chips; only the needs-you chip has the carnelian outline |
| Project marker | A neutral shard icon (hash default or the user's `icon`); the project menu and add-project dialog offer the eight icons and no colour swatches |

Parent: [Section index](README.md).
