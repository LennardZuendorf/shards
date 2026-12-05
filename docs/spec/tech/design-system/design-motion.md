---
type: tech
applies: "**"
updated: 2026-12-05
---

# design: Motion

## Motion

Hover and selection change in 120ms ease-out; sheets move in 200ms. Reduced motion removes all
of it, including sliding highlights and animated layout. Completion has no overshoot, no check
pop and no celebratory motion. Only working agents may pulse. Motion never provides the only
state signal. The animate-ui primitives and their licence stay vendored. Third party: `@lucasmarkes/hairline` is
MIT; its licence text ships beside animate-ui's in the app bundle.

Empty-state hairline figures ([empty states](design-empty-states.md)) may answer the pointer at
intensity 0.35. They never autoplay or loop, and with reduced motion they are drawn at rest and
ignore the pointer.

Loading figures ([loading states](design-loading-states.md)) are the one allowed loop: they play
only while a load is pending, after a 400 ms delay, and rest under reduced motion.

Parent: [Section index](README.md).
