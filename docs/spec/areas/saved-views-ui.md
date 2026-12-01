---
type: area
updated: 2026-11-30
code:
  - apps/desktop/src/components/views
  - apps/desktop/src/views/tasks
---

# Saved views UI and task routes

- `components/views/`: `NewViewDialog`, `ManageViewsDialog` (list, query preview, JSON export and
  import), `QueryField` (canonical query with a validation and match-count hint line), `ViewMenu`
  (rename, duplicate, edit query, Move up and Move down, delete), `SavedViewsHost` (mounts the
  dialogs), `dialog-store.ts`, and the query context hooks `use-view-query.ts` and
  `use-list-query.ts`.
- `views/tasks/`: one route component per list: `InboxView`, `TodayView`, `UpcomingView`,
  `WaitingView`, `ProjectView`, `LabelView`, `SavedViewPage` (route `view:<id>`), `SearchView` and
  `CompletedView`; `layout.ts` wires the sectioned view model behind the Table and Board layouts.
- The sidebar Tasks tray lists saved views with a count and a modified dot; the `g v` chord opens
  the first view, or the manager when none exist; the palette adds "Go to view" and "Save current
  view".
- The a11y runner (`apps/desktop/a11y/run.mjs`) scans `tasks-table` (a seeded table layout on a
  project) and `tasks-view-table` (a seeded saved view in the table layout).

Related: [saved view](../concepts/saved-view.md), [engine area](task-view-engine.md).

Parent: [Tech hub](../tech.md).
