---
type: decision
updated: 2026-11-30
---

# Task views scope

Decisions that bound the List, Table and Board views. Contract: R6, R43 and R44 in
[desktop-app product](../features/desktop-app/product.md).

- **Board shares per-list view state.** Filters, grouping and sort are the same state as List and
  Table; the Board's columns are grouping level 0 (section in projects, status elsewhere).
  Filters and sort apply to the cards, and levels beyond 0 apply to List and Table only.
  The Board refuses a label level as columns, because a task may carry several labels.
- **Table reorder is keyboard-only** (`⌥↑`, `⌥↓`, the indent keys). Rows are not draggable.
- **Manual order is unchanged.** Manual means no sort keys; any sort key disables reorder.
- **Virtualisation is out of scope.** Task lists stay unvirtualised; desktop-app/21 owns it.
- **Saved views are local per-device query destinations.** They live in the browser's storage,
  never in the vault, and export and import as JSON ([saved view](../concepts/saved-view.md)).
- **Names are never the stored identity.** Member and project references persist as ids when a
  name is ambiguous; saved scopes bake the project id.
- **No host, Rust or vault change.** No `host_*` tool, config key or task field was added; every
  write uses the existing update paths with undo.
- **Upcoming and Waiting on me stay List only**; they keep their own scroll-spy and row markup.

Related: [task views engine](task-views-engine.md), [layouts](../concepts/task-layout.md).

Parent: [Tech hub](../tech.md).
