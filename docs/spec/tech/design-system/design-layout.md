---
type: tech
applies: "**"
updated: 2026-12-04
---

# design: Layout

## Layout

The sidebar is 224px with three separated trays: Tasks, Agent team and Library. Search and Add
task sit above the trays; operator identity, appearance and Settings sit below them. Tasks
includes the existing project and label lists. Collapse state and keyboard routes remain.

The main content is a rounded (22px) panel on frame. Task lists use 48px comfortable rows and 36px
compact rows. Existing saved density choices keep their meaning. Metadata may increase row
height to prevent clipping. Focus rows are the larger of 46px and the
comfortable row (48px), in a centered 620px content column. Actions reserve their own row space in
hover and keyboard states. Wrapped metadata must not cover other metadata or vertically displace
the title below its completion control.

Task surfaces share one rhythm. The page gutter is 16px, and 32px from the sm breakpoint. The
query bar is 44px. Table rows and headers sit 24px inside the card edge, cells pad 12px (10px in
the compact table), and the header row is 40px. A level-1 group header is 48px around a 36px
pill; a level-2 header is 38px. Popovers pad 16px, the bulk bar 8px by 12px and the sidebar
trays 8px. Board columns are 312px wide with a 16px gap; cards pad 14px by 16px. The smallest
text on these surfaces is 12px.

The detail surface is 372px preferred width and remains scrollable independently. At 1100px
and wider it floats inside a reserved right column rather than hiding list rows. Below 1100px
it overlays the list with dialog focus handling. Below 768px it occupies the available width
and the sidebar is a drawer. At 200% zoom, layout reflows; the app never scales a screenshot.
Boards and wide tables may scroll horizontally within their own region, while the document does not overflow.

Parent: [Section index](README.md).
