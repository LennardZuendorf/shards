---
type: concept
updated: 2026-12-27
---

# Task layout

A layout is how one view state renders the same rows: **List**, **Table** or **Board**. A
header toggle named Layout switches it on Inbox, Today, Project, Label and saved views. Upcoming,
Waiting on me, Search and Completed stay List only.

- **List.** Task rows, nested group headers per grouping level, subtask trees.
- **Table.** Native `<table>`: sticky header and group rows, sort headers (click sorts, Shift-click
  adds a key, 16px index badges), a Columns menu for visibility, order and width, `data-task-row`
  on `<tr>`. Reorder is keyboard-only. Columns are Id, Title, State, Who, Due, Priority and Labels;
  Owner, Held by, Deadline, Project, Section, Created and Updated are optional. Who is the holder,
  else the owner. State reads `open`, `claimed`, `blocked`, `needs you`, `error`, `queued`,
  `scheduled`, `done` or `cancelled`. All default columns fit a 1280px window with no detail open. Its scroller carries the zoom-runner allowlist attribute.
- **Board.** Columns are grouping level 0; a project header adds "Columns: Section | Status". A
  caption names the dimension the columns use when a label level is refused, and says that levels
  beyond 0 apply to List and Table only. Only section boards reorder cards, and only where manual
  order is delivered (Project and Inbox).
- **Focus mode** is available only in the List layout on Inbox, Today, Upcoming, project and label
  routes.

Each view remembers its layout, grouping, sort, columns and density ([view state](view-state-v2.md)).

Related: [dimension and drop plan](dimension-and-drop-plan.md), [scope decisions](../decisions/task-views-scope.md).

Parent: [Tech hub](../tech.md).
