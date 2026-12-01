---
type: concept
updated: 2026-11-30
---

# Filter query

A Todoist-style text filter over the open and claimed task pool, evaluated on the device. Contract:
R44 in [desktop-app product](../features/desktop-app/product.md). Code: `lib/task-query.ts`.

**Grammar.** `or := and ("|" and)*`, `and := not ("&" not)*`, `not := "!" not | primary`,
`primary := "(" or ")" | term`. `|` binds weaker than `&`. A term runs to the next operator, so
names may hold spaces (`#Shards launch`). A name, label, member or search text may be quoted
(`#"Shards & co"`; a backslash escapes `"` and `\`), and a quoted member is always a literal name.

**Terms.**

| Term | Matches |
|---|---|
| `p1` to `p4` | priority rank |
| `today`, `overdue`, `tomorrow`, `no date` | due bucket |
| `has deadline` | a deadline is set |
| `due before: <date>`, `due after: <date>` | due date |
| `#Project` | project id, then title |
| `@label` | tags |
| `assigned to: me\|<member>\|none` | owner |
| `held by: <member>\|any\|none` | claimed by |
| `status: open\|claimed\|blocked\|ready` | status plus open blockers |
| `search: <text>` | title, case-insensitive |

Names match case-insensitively and `me` is the configured acting human. Waiting on me has no term.

**Errors.** An invalid query never throws: it returns a message and a position, the view keeps its
last valid result and the bar shows the message inline.

**Chips.** A conjunction of single-field OR groups shows as removable chips; any other query shows
one "Custom query" chip. Chip edits rewrite the query text.

**Identifiers.** The printer writes an id when a member name is ambiguous and quotes reserved
words; the suggester, chips, filter menu and evaluator share one member resolver. A project list's
scope is `#<project id>`. The editor shows the canonical id with a hint line, and chips and the
Manage Views preview show titles.

Related: [saved view](saved-view.md).

Parent: [Tech hub](../tech.md).
