# JSON output

What `--json` prints, for scripts and agents that use the shell. The examples are real output from a demo
vault, shortened. Read fields by name: new ones are added at the end. Back to the
[CLI reference](../cli-reference.md).

One JSON value goes to stdout. Notices go to stderr.

## Tasks

`task list --json`:

```json
{
  "tasks": [
    {
      "id": "t-1Z72", "type": "task", "title": "Update README screenshots",
      "tags": ["docs"], "owner": "claude-code",
      "created": "2026-12-27T14:43:51.630282Z", "updated": "2026-12-27T14:43:51.630282Z",
      "related": [], "status": "open", "priority": null, "claimed_by": null,
      "project": null, "blocks": [], "blocked_by": ["t-9PP2"],
      "created_by": "lennard", "updated_by": "lennard", "line_digest": "694ffef6d4deadaa"
    }
  ],
  "total": 32
}
```

`total` counts every match, also those beyond `--limit`. Optional fields such as `due`, `deadline`, `recur`,
`section` and `order` appear only when set.

List entries have no `ready` field. Filter with `--ready`, or read one task.

`task get ID --json` is one task object with `body`, `ready` and `body_sha256` added. `body_sha256` is what
`task set-body --expect-sha256` takes.

`task next --claim --json` is the claimed task with its `path`.

`task finish ID --json`:

```json
{"id": "t-NE8C", "status": "done", "updated": "2026-12-27T14:49:17.002350Z"}
```

## Search and recall

`search` and `memory recall` always print an array:

```json
[
  {
    "id": "m-1QES", "type": "memory", "title": "I review agent PRs first thing in the morning",
    "score": 0.72, "path": "/…/memories/m-1QES.md", "tags": ["workflow"], "owner": "lennard",
    "updated": "2026-12-27T14:43:52.606234Z",
    "snippet": "Queue PRs for review before 10:00; after that they wait a day.",
    "space": "memories"
  }
]
```

A file that Shards did not create has no `id`.

## Errors

On failure, one object on stderr, and the [exit code](../cli-reference.md#errors) says what kind:

```json
{"kind": "not_found", "message": "task not found: t-nope",
 "next_action": "check the id and retry, or list to find the right one",
 "task_id": "t-nope", "candidates": ["t-10QE", "t-1YP8"]}
```

`task next` with nothing ready is `kind: "not_found"`, exit 3.
