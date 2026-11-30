---
type: tech
applies: "**"
updated: 2026-11-29
---

# design: Components

## Components

| Pattern | Rules |
|---|---|
| Task row | Completion control, readable title, project mark where relevant, worker/owner identity and due metadata; preserve priority, recurrence, labels, deadlines and subtask access |
| Needs-you panel | Ember panel, named actor, affected task and one real next action; no fabricated question or elapsed time |
| Handoff strip | Show accountable owner and current worker separately; actions use existing assignment and release semantics |
| Agent row | Artwork, name/handle, derived state, current work and links to memories/scratch; no invented runtime or chat connection |
| Note reader | Folders/Tags selector tabs with one visible tree; file list and filter beside a readable article; paths and active filters stay visible |
| Palette | Contextual task actions precede general navigation only when an active task supplies that context |
| Toast | Preserve existing error and undo behavior; errors say what failed and the next action |
| Task layouts | A header toggle named Layout (List, Table, Board) on Inbox, Today, Project, Label and saved views; Upcoming, Waiting on me, Search and Completed stay List only. Projects add a Columns: Section / Status control for the Board. Focus is available in List only |
| Task table | Native table with sticky header and group rows, sort-index badges and a column menu; rows reuse the task row controls; keyboard-only reorder |
| Task board | 312px columns on a 16px radius filled with raise at 42%, cards on a line ring; filters and sort apply; label columns are refused with a caption |
| Row states | Hover is raise at 55% over the card; selection is the full raise |
| Query bar and saved views | One 44px bar with an input-colour boundary and inline errors; saved views are a sidebar group with a modified dot and a Move up / Move down menu |
| Empty/error state | Preserve distinct disabled, empty, filtered and error states, with one relevant action |

Parent: [Section index](README.md).
