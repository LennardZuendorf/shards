---
type: tech
applies: "**"
updated: 2026-12-28
---

# design: Layout

## Layout

One window, one frame, panels inside. Panels have radius 20 and 8px between them and the window
edge; a panel holds no boxes, only space and 13px section labels.

**Frame.** A 48px toolbar on the frame: window buttons and the sidebar toggle left, global Search
(⌘K) and Add task right, each once; empty toolbar space drags the window. The sidebar sits straight
on the frame with no panel and no divider. It starts at 224px; its docked width and the detail
width are adjustable with pointer and keyboard and saved locally.

**Sidebar order.** Search; Inbox, Today, Upcoming, Waiting on me, Completed; Projects; Views;
Labels; Agents, Notes, Memories, Scratch. Groups are separated by 24px. Only Projects, Views and
Labels have a heading: it collapses the group, and the choice is kept. A group's own actions sit on
its heading: Add project (+) on Projects, a More menu (New view, Manage views) on Views. No group
mixes in another's items, and the current item stays on screen. The footer holds the person,
appearance, Settings and the sync state in words when it is not live.

**Layouts.**

| Layout | Use | Measures |
|---|---|---|
| List | default for every view | rows fill the panel up to 1040; row 48, compact 36 |
| List with detail | an open task next to its list | detail 372, gutter 8 |
| Table | compare and sort; every field | row 36 at both densities |
| Board | move work between states | column 312, gap 16, scrolls sideways |
| Focus | the same list, everything else hidden | column 620, centred |
| Waiting on me | questions from agents | column 760 |
| Agents | who holds what | name column 180, the one that needs you first |
| Notes, memories | list beside a reading column | list 300, text 620, line height 1.65 |

The page title sits top left at the same place in List, Table, Board and Agents, with the actions top
right. The List, Table and Board switch appears on Inbox, Today, projects, labels and saved views;
Upcoming, Waiting on me, Search and Completed stay lists. Beside it, Filter opens the query bar and
View holds group, sort, density and columns, with a neutral dot when a choice is not the default.
Focus is a toggle on List that keeps filters, sorting and grouping and shows the title, a Leave
focus button, the list and one line of keys. The query bar is 44px under the title while a filter
is active or being written. The bulk bar replaces the header's right side while rows are selected.
An empty area stays empty. A route's breadcrumb and actions sit in the toolbar row; on macOS they
are the panel's first row. Notes and memories draw their columns as separate panels, so their row
stays on the frame on every platform.

**Narrow windows.** At 1100px and wider the detail is its own panel. Below 1100px it is a sheet
over the list with a scrim and focus trap. Below 768px the sidebar is a drawer, panels go edge to
edge with rounded top corners, who moves to a second line in the row, and detail is a full screen
with a back button. At 200% zoom layout reflows. Boards and tables scroll inside their panel; the
document never scrolls sideways. A scrolling pane shows "More below ↓" while content sits below.

Parent: [Section index](README.md).
