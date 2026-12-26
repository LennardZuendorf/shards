---
type: tech
applies: "**"
updated: 2026-12-26
---

# design: Colors

## Colors

| Layer | Token | Holds |
|---|---|---|
| Window | `--sh-frame` | Toolbar, sidebar, the 8px gutters |
| Panel | `--sh-card` | Lists, detail, reader, board, table |
| On a panel | `--sh-raise` | Board cards, code, hover |
| Above everything | `--sh-sheet` | Palette, menus, toast and the floating detail below 1100px, with a `--sh-line-strong` ring |

The default tone is Graphite, neutral with no colour of its own (approved by the owner
2026-12-26; no theme picker). The frame is a graphite ground in both modes; panels are the quietest surface. In dark, panels
are darker than the frame. Selection is a graphite tint and marks where you are: current nav item,
selected row, active layout. Line is decorative; controls use input or the focus ring as their
boundary, never line alone. Completion uses muted graphite with a check.

Priorities are never colour-coded. Project markers are neutral shard icons; the UI has no project
colour swatches and a stored `color` is ignored by the marker. Colour never works alone: a word or
an icon always says the same thing.

Text, accents and the completion colour reach 4.5:1 on every surface they occupy in both modes.
Focus rings and essential control boundaries reach 3:1. The contrast test covers every text and
boundary pair in both modes. The app source holds no hex or oklch literal outside `flint.css` and
`fonts.css`.

Parent: [Section index](README.md).
