---
type: tech
applies: "**"
updated: 2026-12-26
---

# design: Interaction conventions

## Interaction conventions

Retain current selection, keyboard task actions, quick add, filters, sorting, drag/drop, undo,
URL detail state and vault refresh. Focus adds Command-backslash while keeping the existing
sidebar shortcut. Text fields retain native editing shortcuts. Escape closes the top overlay
before closing detail; Focus is left by its Leave focus button or its toggle rather than by
intercepting Escape. Every action that leaves a list row stays reachable by keyboard in the
detail, the context menu and the palette.

Presentation does not add a task status, lifecycle event, permission or independent handoff
primitive. The desktop feature defines exact action availability and scope boundaries.

Parent: [Section index](README.md).
