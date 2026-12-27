---
type: tech
applies: "**"
updated: 2026-12-27
---

# design: Components

## Components

| Pattern | Rules |
|---|---|
| Task row | Title, who, when, and nothing else; who is one of agent tile with name, person, "blocked" or "needs you". While the detail is open who leaves the row, except a needs-you or error signal. Completed rows also name their project. The date may be the nearer deadline, with a repeat mark when it recurs; a parent keeps its expander. Labels, priority and the rest stay in the detail, table, context menu and palette, all by keyboard too |
| Task detail | Id, title, one sentence for who works on it, notes, set fields only, what it blocks, actions at the bottom (Finish, then Release) |
| Task card | Title up to three lines, who left, date right; the column says the state |
| Task table | Native table, sticky header and group rows, sort badges, column menu. One plain-text line per task with a hairline below: no pills, tiles or flags; muted except the title, ids and dates in mono; labels read `ci, bug`; an empty cell and a normal priority are blank. The selection box, completion circle and row menu show on the row in use, while rows are picked, on a finished row (circle) and always without hover |
| Task board | 312px columns, 8px between cards on raise; filters and sort apply; label columns are refused with a caption |
| Layout switch | List, Table, Board as a single-choice group of labelled buttons beside the title, selection fill on the current one |
| Sidebar | Current item selection fill with a line-strong ring and `aria-current`; counts on Inbox, Today, Waiting on me, the current project, saved views and labels; one dot, on Waiting on me |
| Agent tile and row | Shape tile or member PNG, name, derived state, current work and links to memories and scratch; no invented runtime or chat connection |
| Waiting item | Agent tile, task, the question when the task carries one, and the existing actions; no fabricated question or elapsed time |
| Buttons | One filled graphite primary per view, ghost secondary, plain cancel; labels are CLI verbs; destructive is ghost, ellipsis and a confirm that names what is deleted |
| Palette | 620 wide; contextual task actions precede general navigation only when an active task supplies that context |
| Toast | Other actors one at a time, 4s; the operator's own changes offer Undo for 7s (10s for deletions or with a second action); errors say what failed and the next action |
| Query bar and saved views | One 44px bar with an input-colour boundary and inline errors; saved views have a modified dot and a Move up / Move down menu |
| Field | Radius 14, input edge, 2px tone edge when focused, visible label; an error is one carnelian line below that says what to change |
| Loading and error | Skeleton lines in the shape of the rows; a failed read says what failed, that the files are untouched, and Try again |
| Empty state | One fact and one next step, per [empty states](design-empty-states.md) |
| Project marker | A neutral shard icon (hash default or the user's `icon`); no colour swatches |

Parent: [Section index](README.md).
