---
type: concept
updated: 2026-12-27
---

# View state v2

`ViewStateV2` is one list's working state: layout, grouping levels, sorting keys, query, density
and columns. It lives in device storage under `shards.view.<ViewId>`; `ViewId` is `inbox`,
`today`, `upcoming`, `waiting`, `project:<id>`, `label:<name>` or `view:<savedId>`.

```ts
interface ViewStateV2 {
  v: 2;
  layout: "list" | "table" | "board";
  grouping: GroupBy[];            // ["default"] is the view's delivered grouping; at most 3 levels
  sorting: { by: SortKey; dir: SortDir }[];   // [] is manual order; at most 3 keys
  query: string;                  // canonical filter text, "" means no filter
  density: "comfortable" | "compact";
  columns: { visibility; order; sizing; pinned? };   // Table layout
}
```

- **v1 migration.** A v1 `{group, sort, dir, density, filters}` value upgrades field by field on
  read. An invalid field resets alone, `section` is valid only in project views, and v1 `filters`
  fold into `query`.
- **Columns from before Id and Who.** A stored column set without them keeps only what differs
  from the old defaults, so an untouched table takes the new columns.
- **Legacy dual-write.** `group`, `sort` and `dir` are written beside the v2 fields for one
  release, so a downgrade keeps its views.
- **Project layout seed.** A legacy `shards.project.<id>.layout` of `board-section` or
  `board-status` always seeds layout board with grouping level 0 `section` or `status`. A stored
  v1 grouping that is not default or none is kept as the following levels (once each, at most
  three, for example `[status, label]`). A legacy `list` value changes nothing. The key is
  dual-written for one release and left untouched when level 0 is another dimension.
- **Keyed by destination.** State is read by `ViewId` on each render, so navigating between two
  projects never shows the other's state.

Reads and writes go through the shared storage adapter ([rules](../tech/task-view-rules.md)).

Related: [saved view](saved-view.md), [layouts](task-layout.md).

Parent: [Tech hub](../tech.md).
