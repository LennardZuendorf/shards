---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-05
---

# design: Loading states

## Loading states

A full-view wait shows a hairline figure ([empty states](design-empty-states.md), `@lucasmarkes/hairline`)
in the empty-state card, with one mono caption naming the real operation. Short waits show no figure.

**Rules.**
- **Delay.** The figure appears only after 400 ms of pending load, so a fast load never flashes.
  Until then the view shows its fallback: skeleton rows for list content, nothing otherwise.
- **Loop.** The figure loops through `play` only while its load is pending. Loading is real file
  or host work, so this is the one allowed loop ([motion](design-motion.md)). Unmounting stops it.
  Under `prefers-reduced-motion` it is drawn at rest, static.
- **Colour.** Plate, strokes and intensity (0.35) follow the empty-state figure; never carnelian.
- **One figure per kind of wait.** Screens that wait on different work use different figures.
- **Caption.** One factual line in mono: the operation, as in `reading tasks/` or
  `host: connecting`. No percentages unless the progress is known; no spinners.
- **Semantics.** The card is `role="status"` with an accessible name (`Loading tasks`); the
  figure is `aria-hidden`; the caption is visible text. The figure chunk loads lazily.
- **Inline waits.** A control that is working shows a static glyph, its text and `aria-busy`.
  Nothing rotates; a toast for undo shows a static glyph and its words.
- **Host.** While the host connection is still being made the figure is the dish, whichever view
  waits. A host that is unreachable shows the plug: looping while the channel reconnects, at rest
  while offline.

**Mapping.**

| Wait | Figure | Caption |
|---|---|---|
| Host connecting (any view) | `dish` | `host: connecting` |
| Host offline / reconnecting | `plug` | `host: offline` / `host: reconnecting` |
| View chunk loading | `phosphor` | `app: loading view` |
| Today | `slow` | `reading tasks/` |
| Inbox | `drawer` | `reading tasks/` |
| Upcoming | `elevator` | `reading tasks/` |
| Completed | `plot` | `reading tasks/` |
| Project | `rebuild` | `reading tasks/` |
| Search | `query` | `searching vault` |
| Notes list | `cabinet` | `reading notes/` |
| Memories list | `stack` | `reading memories/` |
| Memory recall | `loupe` | `recall: ranking memories/` |
| Scratch | `terminal` | `reading scratch/` |
| Agents board | `hub` | `reading members + tasks/` |

Detail panes, the sidebar project list and settings cards keep skeletons: they are small and fast.
Dependency resolution, Todoist sync and reindex have no full-view wait; they take a figure
(`settle` or `rebuild`, `patch`, `sieve`) only if one appears.

Parent: [Section index](README.md).
