---
type: tech
applies: "**"
updated: 2026-12-05
---

# design: Colors

## Colors

One palette of four neutrals (basalt, slate, chalk, ash) in light and dark, plus one accent,
carnelian. Frame sits behind trays and cards; sheet is the elevated detail or palette surface;
raise marks hover and selection. Line is decorative; controls use input or a full-opacity focus
ring as their boundary, never line alone.

Carnelian is the accent and also the colour of errors and destructive confirmation. There is no
separate danger red. Errors are carnelian with explicit wording. Carnelian covers at most 2% of a
view. Budget: at most one carnelian element or text run per screen besides the logo flake and the
Waiting on me nav dot. It is reserved for the needs-you chip and Waiting dot, errors and
destructive wording, and the claim flake. Overdue due text and dates are neutral chalk beside the
due icon. Priorities are chips and labels, never colour-coded. Project markers are neutral shard
icons; the UI has no project colour swatches and a stored `color` is ignored by the marker.

Text and metadata reach 4.5:1 on every surface they occupy in both modes. Focus rings and essential
control boundaries reach 3:1. The contrast test covers every text and boundary pair in both modes.
The app source holds no hex or oklch literal outside `flint.css` and `fonts.css`.

Parent: [Section index](README.md).
