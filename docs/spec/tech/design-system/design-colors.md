---
type: tech
applies: "**"
updated: 2026-12-11
---

# design: Colors

## Colors

Warm neutral surfaces distinguish the frame, sidebar, cards and detail in both light and dark
modes. Muted cool slate-blue marks active navigation and active tabs. Active and selected task
surfaces use a background-aligned warm neutral, distinguishable from hover. Line is decorative; controls use input or a full-opacity focus
ring as their boundary, never line alone.

Carnelian marks overdue and needs-input states, errors and destructive confirmation. There is no
separate danger red. Muted green marks completion. Status icons and text remain visible so colour
is not the only signal. Keep broad neutral UI surfaces restrained rather than saturated.
Priorities are chips and labels, never colour-coded. Project markers are neutral shard icons; the UI
has no project colour swatches and a stored `color` is ignored by the marker.

Text and metadata reach 4.5:1 on every surface they occupy in both modes. Focus rings and essential
control boundaries reach 3:1. The contrast test covers every text and boundary pair in both modes.
The app source holds no hex or oklch literal outside `flint.css` and `fonts.css`.

Parent: [Section index](README.md).
