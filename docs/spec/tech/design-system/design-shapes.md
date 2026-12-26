---
type: tech
applies: "**"
updated: 2026-12-26
---

# design: Shapes

## Shapes

**Mark.** Four fitted shards in one rounded square on a 100 grid: notes top left, tasks top right,
memories bottom right, scratch bottom left. Only the tasks piece is carnelian; the one-colour
version paints every piece in the text colour. At 24px and below the paths with wider gaps are
used. The app icon and busy backgrounds use the tight frame. Clear space is a quarter of the mark
on every side. The mark is never rotated, recoloured, outlined or given effects.

**Radii.** Agent tiles and square chips 6px, nav items 10px, rows and cards 14px, panels and
sheets 20px. Controls are pills.

**Identity.** People are circles with initials, or a PNG in a circle. An agent is a square tile,
radius 6, 28px or 20px in rows, with one of three shapes cut from the mark (notes, scratch,
memories), chosen by a stable hash of its id. A member with `[[members]] avatar` set shows that PNG
instead, square, cover-fit, in a line-strong ring. Names stay visible or available through an
accessible label and tooltip.

Projects use one of the eight shard icons, by default a stable hash of their id, decorative beside
the name and always neutral. The UI offers no project colour swatches; a stored `color` stays in
the file and the marker ignores it. The `[[members]] color` outline on an avatar is unchanged.
Icons follow [icons](design-icons.md).

Parent: [Section index](README.md).
