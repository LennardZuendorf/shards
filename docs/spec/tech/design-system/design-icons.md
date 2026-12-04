---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-04
---

# design: Icons

## Icons

Icons use a 24 grid, stroke 1.5, round caps and joins, no fill, `currentColor`. Sizes: 16px in rows
and nav, 20 in toolbars, 24 in empty states.

Domain concepts use 28 custom Shards icons: task, done, claim, release, ready, blocked, waiting,
graph, agent, human, memory, note, scratch, asset, vault, cli, mcp, app, search, today, upcoming,
recur, due, project, label, focus, sync and add. Only `claim` has a carnelian part. Generic UI
(chevrons, close, copy, trash, ellipsis) stays lucide with a global stroke of 1.5.

Icon-only buttons carry an `aria-label`; decorative icons are `aria-hidden`.

Parent: [Section index](README.md).
