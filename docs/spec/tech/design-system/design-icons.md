---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-26
---

# design: Icons

## Icons

Icons use a 24 grid, round caps and joins, no fill, one colour, `currentColor`. The line is 1.25px
on screen, so `stroke-width` is 1.875 at 16px. Sizes: 16px in rows and nav, 20 in toolbars, 24 in
empty states. Each space (tasks, notes, memories, scratch, assets) has one shape cut from the mark;
graphs use it for nodes.

Domain concepts use 31 custom Shards icons: task, done, claim, release, ready, blocked, waiting,
graph, agent, human, memory, note, scratch, asset, vault, cli, mcp, app, search, today, upcoming,
recur, due, project, label, focus, sync, add, inbox, settings and view. No icon has a carnelian part. Generic UI
(chevrons, close, copy, trash, ellipsis) stays lucide with the same on-screen line.

**Views.** Today, Inbox and Settings use the `today`, `inbox` and `settings` glyphs. A saved view
uses `view`, a faceted shard, and may optionally use one of the eight shard icons below, stored
device-locally as an optional `icon` in its saved-view record.

**Shard icons.** Eight line shards on the 24 grid, same stroke rules
but visibly distinct from the three agent shapes: `whole`, `scar`, `split`, `flake`, `facet`, `cluster`, `edge`
and `chip`. They are neutral (`currentColor`) and mark projects, and saved
views when chosen. A project marker defaults to a stable hash of the project id. The user picks
another in the project menu or the add-project dialog; the choice is the optional project note
`icon` key ([data contracts](../architecture/tech-data-contracts.md)), written through
`host_project_update`. An unknown or invalid value falls back to the hash default.

The label page uses a text-only title. Project and saved-view page titles keep their destination icon.

Icon-only buttons carry an `aria-label`; decorative icons are `aria-hidden`.

Parent: [Section index](README.md).
