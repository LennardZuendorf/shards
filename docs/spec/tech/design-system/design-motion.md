---
type: tech
applies: "**"
updated: 2027-01-01
---

# design: Motion

## Motion

Hover and selection change in 120ms ease-out; panels and sheets move in 200ms. Reduced motion
removes all of it, including sliding highlights and animated layout. Completion has no overshoot,
no check pop and no celebratory motion. Nothing else moves unless a file changed; only working
agents may pulse. Motion never provides the only state signal. Shared shadcn wrappers use Animate UI’s
Base UI adapters where they satisfy these rules. Native Base UI transition states provide
popup motion where they preserve focus and presence. Keep the Animate UI notice with shipped code.

Parent: [Section index](README.md).
