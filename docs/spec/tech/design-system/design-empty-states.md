---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-05
---

# design: Empty states

## Empty states

Every empty state is one line illustration, one factual sentence and one real action. Error
states are not empty states: they keep a plain line icon, no art, explicit wording and the next
action ([components](design-components.md)).

**Illustration rules.**
- Chalk objects at 1.25px; muted guides at 1px; depth comes from contour lines or hatching, never
  fills, gradients or shadows.
- Each shows a product state (open, claimed, done, ready, blocked) with mono labels that use real
  field names, for example `status: open` and `claimed_by: -`.
- Carnelian appears on at most one element, and on none where the host screen already shows a
  needs-you accent ([colors](design-colors.md)).
- Art sits at the 24 icon grid's scale-up in a card of radius 28; it is decorative
  (`aria-hidden`).

**Art set.**

| Screen | Shows |
|---|---|
| Tasks | an open task circle, `status: open` |
| Inbox | an empty tray of shards |
| Today | a calendar day with a ready task, `status: ready` |
| Waiting | a task held by a blocker, `status: blocked` |
| Completed | a done task, `status: done` |
| Agents | an agent shard tile, `claimed_by: -` |
| Notes | a note page with contour lines |
| Memories | a bookmark shard, `importance: -` |
| Scratch | a pencil stroke over hatching |
| Search | a lens over a hatched field |
| Filters | a shard behind a facet frame |
| Project | a project shard icon, `project: -` |

**Copy.** Titles are sentence case without a trailing full stop. No "zero" language, no
exclamation marks, no emoji. The sentence states a fact about the view; the action is real and
named for what it does ([tone](design-agent-tone-copy.md)).

Parent: [Section index](README.md).
