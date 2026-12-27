---
type: tech
applies: "**"
updated: 2026-12-27
---

# tech: Data Contracts

## Data Contracts

**Task model v2** (frontmatter, all optional, unknown keys still round-trip; feature 15):

| Field | Format |
|---|---|
| `status` | `open` \| `claimed` \| `done` \| `cancelled` (unchanged) |
| `priority` | `urgent` \| `high` \| `normal` \| `low`; default `normal`; Todoist P1–P4 map in that order |
| `due` | `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM` (floating local time) |
| `deadline` | `YYYY-MM-DD` |
| `recur` / `recur_from` | RRULE subset: `FREQ` DAILY/WEEKLY/MONTHLY/YEARLY, `INTERVAL` (1..1000), `BYDAY` (weekly), `BYMONTHDAY` incl. negative (monthly, or yearly with `BYMONTH`), `BYMONTH` (yearly); stored in canonical spelling / `due` (default) \| `completion` |
| `parent`, `section`, `order` | task id; free string; float rank (UI writes midpoints) |
| `completed` | RFC 3339 `…Z`, set on finish, cleared on reopen |
| `tags`, `project`, `owner`, `claimed_by`, `blocks`, `blocked_by` | unchanged |

Recurring finish: advance `due` (and `deadline` by the same delta), keep `status: open`, release
any claim, set `completed`, append nothing, report `next_due`. A day the rule does not name that
clamps (31 → 30 April, Feb 29 → 28) rewrites `recur` with the day pinned, so the series never
drifts. `expected_due` (optional) makes a retried recurring finish a no-op with a warning.
`warnings` appear only when there is something to say: an unparsable stored `recur` (the task is
closed instead), a failed `expected_due` precondition, or outcome text on a recurring finish (not
recorded). Reopen = update `status: open`. Memory, scratch, note and asset
models are unchanged (→ [tech-core.md](../core/README.md) § Entity fields).

**Project note `icon`.** A project note may carry an optional `icon` key, one of `whole`, `scar`, `split`, `flake`, `facet`, `cluster`, `edge`, `chip`. It is written only through `host_project_update`; the core ignores it. A missing, unknown or invalid value means the marker defaults to a stable hash of the project id. A stored `color` stays in the file untouched and the project marker ignores it ([icons](../design-system/design-icons.md)).

**Identity config.** `[[members]]` = `id` (required, unique), `kind` (`human`\|`agent`), `name`,
optional `color` (`#RRGGBB`) and a host-only `avatar` (PNG path, sandboxed and size-capped, returned
by `host_members` as a `data:` URL). A bad row never stops a command: an entry with a missing or
repeated `id` is skipped, and an unknown `kind` or a `color` that is not `#RRGGBB` is left out of its
entry. The CLI and `shards mcp` say which on stderr (never stdout, never with `--json`). A `kind`
left out is allowed and the host guesses it for display. `[tasks].collections` stays the
validation switch: member ids widen a non-empty list, and an empty list accepts any owner, so the
one `[[members]]` row `shards init` writes never locks agents out. `[core].me` names the human
operator; the CLI/MCP actor is `--owner` > `$SHARDS_AGENT` > `[core].me` > `[core].agent`
([precedence](../../flows/cli/product-cli-configuration-and-identity-precedence.md)). The daemon
never changes its process environment to adopt an identity.

**Vault-internal state.** `.shards/` at the vault root, skipped by the walk: `sync/` (SQLite:
bases, HLCs, cursor), `conflicts/`, and `trash/` — the delete fallback, which keeps a file's old
path so one `mv` restores it.

Parent: [Section index](README.md).
