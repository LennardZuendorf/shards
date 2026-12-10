---
type: tech
applies: "**"
updated: 2026-12-09
---

# design: Layout

## Layout

The sidebar starts at 224px. Its docked width is adjustable and saved locally. Tasks, Agent
team and Library use spacing between sections in a continuous docked sidebar. The sidebar
sits flush against the left and bottom window edges, with square corners and a 1px divider
on the right. In the mobile drawer, each section has its own tray surface. A 1px separator above the footer
separates navigation from operator identity, appearance, Settings and sync status. Tasks
includes the existing project and label lists. Navigation to the Search page stays available
in the sidebar. Both docked panes support pointer and keyboard resizing. Drawer and sheet
widths follow the viewport.

The center content sits flat on the frame. The docked detail card has 16px corners, a
subtle neutral fill, a hairline edge and 8px outer and bottom insets. Keep the sidebar
header controls aligned vertically with the center and detail header controls.

The native macOS toolbar spans all three columns. The window buttons sit at y=20 and the
sidebar toggle follows them. Global Search Shards (⌘K) and Add task sit together on the right.
Each global control appears once. Empty toolbar space drags the window. The docked sidebar
starts at the toolbar edge at y=40. The center and docked detail still start at y=48. The
route breadcrumb and contextual actions sit in the center column. The narrow drawer and detail
sheet start at y=40 and retain their modal focus behavior. In the browser, docked navigation
starts at the window top and the other columns keep their ordinary top inset.

Task lists use 48px comfortable rows and 36px
compact rows. Existing saved density choices keep their meaning. Metadata may increase row
height to prevent clipping. Focus rows are the larger of 46px and the
comfortable row (48px), in a centered 620px content column. Actions reserve their own row space in
hover and keyboard states. Wrapped metadata must not cover other metadata or vertically displace
the title below its completion control.

Task surfaces share one rhythm. The page gutter is 16px, and 32px from the sm breakpoint. The
query bar is 44px. Table rows and headers sit 24px inside the card edge, cells pad 12px (10px in
the compact table), and the header row is 40px. A level-1 group header is 48px around a 36px
pill; a level-2 header is 38px. Popovers pad 16px, the bulk bar 8px by 12px and the sidebar
sections 8px. Board columns are 312px wide with a 16px gap; cards pad 14px by 16px. The smallest
text on these surfaces is 12px.

The detail surface starts at 372px and remembers its adjusted docked width. At 1100px and
wider it occupies a reserved right column. Its body scrolls independently and the last
content and controls remain reachable inside the bottom edge in short windows. The scroll edge
uses a plain surface. Task detail shows a subtle down chevron without a glow while more content
sits below, and activating it scrolls the detail body down. Below 1100px detail overlays the list
with dialog focus handling. Below 768px it occupies the available width
and the sidebar is a drawer. At 200% zoom, layout reflows; the app never scales a screenshot.
Boards and wide tables may scroll horizontally within their own region, while the document does not overflow.

Parent: [Section index](README.md).
