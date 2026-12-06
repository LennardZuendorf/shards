---
type: tech
applies: "**"
updated: 2026-12-05
---

# design: Shapes

## Shapes

**Mark.** The Shards mark is R7.1, a worn shard drawn as a local vector from two fixed paths (body
and flake) in the viewBox `0 -4 108 108`. The line variant, for 24px and larger, strokes the body
at 1.5 in icon units and fills the flake carnelian. The solid variant serves 16 to 20px and the
favicon. The mark is never rotated, recoloured or given effects.

**Radii.** Avatars and square chips 6, nav 10, rows 14, panels 22, art and cards 28; controls
and chips are pills.

**Identity.** People are circles with initials, or a PNG in a circle. An agent is a line-shard
glyph (one of three, chosen by a stable hash of its id) in a square tile with radius 6. A member
with `[[members]] avatar` set shows that PNG instead, square, cover-fit, in a line-strong ring.
Names stay visible or available through an accessible label and tooltip.

Projects use one of the eight shard icons, by default a stable hash of their id, decorative beside
the name and always neutral. The UI offers no project colour swatches; a stored `color` stays in
the file and the marker ignores it. The `[[members]] color` outline on an avatar is unchanged.
Icons follow [icons](design-icons.md).

Parent: [Section index](README.md).
