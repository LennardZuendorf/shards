---
type: concept
updated: 2026-11-30
---

# Saved view

A saved view is a named sidebar destination: `{id, name, state: ViewStateV2}` in the device
document `shards.views` (`{v:1, order, views}`). It is never written to the vault. An unknown
document version reads as empty.

- **Working copy.** Edits live at `shards.view.view:<id>`; the view is **modified** when the
  working copy differs from the saved state, shown as a dot in the sidebar and a header strip.
- **Actions.** Create, rename, duplicate, move up and down, delete (with confirm), edit query,
  update from current, save as new, reset to saved, and JSON export and import.
- **Save as view** from any list bakes that list's scope into the query. A project list adds
  `#<project id>`, a label list `@label`, Inbox `#Inbox`, Today `today | overdue`, Upcoming
  every dated task that is not overdue. Saved views and Waiting on me add none. Chips and the Manage Views preview show the project title.
- **Regular lists** (Inbox, Today, projects, labels) keep only a working state; they are not saved
  views.
- **Storage.** Reads and writes go through one adapter that holds a refused write in memory for
  the session, so a blocked storage never makes two readers disagree.
- **Limits.** 100 views, 80-character names, 1,000,000-character imports.

Related: [view state](view-state-v2.md), [filter query](filter-query.md),
[saved views UI](../areas/saved-views-ui.md).

Parent: [Tech hub](../tech.md).
