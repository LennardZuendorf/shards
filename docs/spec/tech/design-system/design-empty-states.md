---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-05
---

# design: Empty states

## Empty states

Every empty state is one line illustration, one factual sentence and one real action. Error
states are not empty states: they keep a plain line icon, no art, explicit wording and the next
action ([components](design-components.md)). The one exception is a host that is unreachable:
it is a wait, so it shows the `plug` figure ([loading](design-loading-states.md)).

**Illustration rules.**
- Chalk objects at 1.25px; muted guides at 1px; depth comes from contour lines or hatching, never
  fills, gradients or shadows.
- Each shows a product state (open, claimed, done, ready, blocked) with mono labels that use real
  field names, for example `status: open` and `claimed_by: -`.
- Carnelian appears on at most one element, and on none where the host screen already shows a
  needs-you accent ([colors](design-colors.md)).
- Static art sits at the 24 icon grid's scale-up in a card of radius 28; it is decorative
  (`aria-hidden`).

**Hairline figures.** Where a figure fits, the art is a [hairline](https://github.com/lucasmarkes/hairline)
figure (`@lucasmarkes/hairline`, MIT, no network, imported per figure and lazy-loaded) in the
same card. The static art below renders at once as the fallback while the figure loads and
stays the art for any state without a fitting figure.
- Colours come from the Shards tokens (plate = card, lit = foreground, strokes = 85% and 70% mixes of muted) at
  1.25px; never carnelian. Strokes and silhouettes keep 3:1 against the plate in both modes.
- The figure answers the pointer at low intensity (0.35). It never plays on its own or loops, and
  with reduced motion it is drawn at rest and ignores the pointer ([motion](design-motion.md)).
- Each figure has an accessible name; the mono field caption stays as text under it.

**Art set.**

| Screen | Figure | Static fallback shows |
|---|---|---|
| Tasks | riffle (tray of cards) | an open task circle, `status: open` |
| Inbox | drawer (empty drawer) | an empty tray of shards |
| Today | none (static) | a calendar day with a ready task, `status: ready` |
| Waiting | relay (hub and branches) | a task held by a blocker, `status: blocked` |
| Completed | plot (flat tabs at zero) | a done task, `status: done` |
| Agents | hub (hub with tiles) | an agent shard tile, `claimed_by: -` |
| Notes | loupe (blank ruled sheet) | a note page with contour lines |
| Memories | stack (frames) | a bookmark shard, `importance: -` |
| Scratch | terminal (history) | a pencil stroke over hatching |
| Search | query (question mark) | a lens over a hatched field |
| Filters | sieve (stacked sieves) | a shard behind a facet frame |
| Project | rebuild (dependency tree) | a project shard icon, `project: -` |

**Copy.** Titles are sentence case without a trailing full stop. No "zero" language, no
exclamation marks, no emoji. The sentence states a fact about the view; the action is real and
named for what it does ([tone](design-agent-tone-copy.md)).

Parent: [Section index](README.md).
