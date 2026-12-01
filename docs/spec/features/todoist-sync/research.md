---
type: feature-research
feature: todoist-sync
parent: product.md
updated: 2026-11-29
---

# Todoist API v1 coverage

Verified 2026-11-29 against developer.todoist.com/api/v1 (context7 + Exa). Base `https://api.todoist.com`.
Legend: **mapped** = pull writes it to the vault; **write** = push may send it; **reported** = named in
the per-task field report, never written; **unavailable** = no endpoint or not planned.

## Objects

| Object | Read | Write | Status in shards |
| --- | --- | --- | --- |
| task | `GET /api/v1/tasks` | create, update, close, reopen | mapped + write (allow-listed projects) |
| project | `GET /api/v1/projects` | not used | mapped as `todoist_project`; read-only |
| section | `GET /api/v1/sections` | not used | mapped as `section`; read-only |
| label | task `labels` (names) | via task `labels` | mapped as `tags` + write |
| comment | `GET /api/v1/comments` | not used | reported-only |
| reminder | `GET /api/v1/reminders` (optional `task_id`), `GET /api/v1/reminders/{id}` | `POST /api/v1/reminders`, `DELETE /api/v1/reminders/{id}`; not used | reported-only |
| filter | `/api/v1/sync` only | create and update via `/sync`; REST has only `DELETE /api/v1/filters/{id}`; not used | unavailable |
| attachment | on comments | not used | reported-only |
| collaborator | `GET /api/v1/projects/{id}/collaborators` | not used | reported-only (`assignee_id`) |
| completed history | `GET /api/v1/tasks/completed/by_completion_date` (API allows up to 3 months; `since` inclusive, `until` exclusive; shards asks for 90 days, `COMPLETED_WINDOW_DAYS`, its own choice) | none | mapped (`status: done`) |
| archive | project `is_archived` | not used | reported-only |

## Verified write endpoints (all `POST`, JSON body, `Authorization: Bearer`)

| Action | Path | Body fields |
| --- | --- | --- |
| create | `/api/v1/tasks` | `content` (required), `description`, `project_id`, `section_id`, `parent_id`, `labels`, `priority`, `due_string`/`due_date`/`due_datetime`, `due_lang`, `duration`+`duration_unit`, `deadline_date` |
| update | `/api/v1/tasks/{id}` | same optional fields; omitted fields stay unchanged; `null` clears `deadline_date`, `duration`, `assignee_id` |
| close | `/api/v1/tasks/{id}/close` | none; a recurring task moves to its next occurrence |
| reopen | `/api/v1/tasks/{id}/reopen` | none; ancestors are reopened too |
| move | `/api/v1/tasks/{id}/move` | at least one of nullable `project_id`, `section_id`, `parent_id`; the docs do not say how several combine, so shards sends one per call |

Update cannot move a task between projects or sections or change its parent; `move` does (verified against developer.todoist.com/api/v1 via context7, 2026-11-29). A cleared section or parent is sent as a move to the project root (`project_id`).
Unverified: that update accepts only one `due_*` field at a time; shards sends exactly one. Responses to close and reopen are `null`.

## Priority encoding (verified)

The API is inverted relative to the apps: **4 = very urgent (shown as p1), 1 = natural (shown as p4)**.
Source: Sync object docs ("`4` for very urgent and `1` for natural ... `p1` will return `4` in the API")
and the REST v1/v2 references ("from 1 (normal) to 4 (urgent)"). The generated per-endpoint text
"1 is highest" is wrong and must not be trusted.

| API | App | Vault |
| --- | --- | --- |
| 4 | p1 | urgent |
| 3 | p2 | high |
| 2 | p3 | normal |
| 1 | p4 | low |

The slice-1 mapping had this inverted (1 -> urgent); fixed in `src/todoist/model.rs` with a regression test.
Push must send the inverse: urgent -> 4, high -> 3, normal -> 2, low -> 1.

## Completed and deleted tasks by id (verified 2026-11-29)

- `GET /api/v1/tasks/{id}` is documented as "Returns a single active (non-completed) task by ID". The docs
  state no status code or body for a completed task or for a deleted one. A completed task most likely
  answers 404, the same as a deleted one, but that is an inference, not a documented fact.
- The task object has `checked` ("Whether the task is completed"), `is_deleted` and `completed_at`.
- `GET /api/v1/tasks/completed/by_completion_date` takes `since` (inclusive) and `until` (exclusive); the API allows a range of up to 3 months. The 90-day window is shards' own choice.
- Rule in shards: trash a file only when the answer positively says deleted (`is_deleted`, or 404 while the id
  is also absent from the 90-day completed window). A completed answer closes the file. Residual risk: a task
  completed more than 90 days before a sync that never ran in between is indistinguishable from a deleted one;
  the file then goes to the Trash (recoverable), not unlinked.

Filter note: the REST filters page says filters are "managed via `/sync`"; the OpenAPI index lists only `DELETE /api/v1/filters/{filter_id}` for REST. Not confirmed by a second source.
