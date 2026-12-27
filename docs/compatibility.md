# Compatibility and migration

For vaults and scripts from before Shards 0.2, or from when the project was called mesh. If you started
with a recent version, you can skip this page. Back to the [README](../README.md).

## Upgrading from mesh

Your vault needs no changes. Update what points to it:

| What | From | To |
|---|---|---|
| Programs | `mesh`, `mesh-mcp` | `shards`, `shards-mcp` |
| MCP server entry | `"command": "mesh-mcp"` | `"command": "shards-mcp"`, with the key `shards` |
| MCP tool permissions | `mcp__mesh__*` | `mcp__shards__*` |
| Environment variables | `MESH_*` | `SHARDS_*` |
| Config folder | `~/.mesh` | `~/.shards` |

Nothing from the old names is read: not the variables, not `~/.mesh`, not the MCP tool names. Move the folder
once with `mv ~/.mesh ~/.shards`, after checking that `~/.shards` does not exist.

## Vaults from the Python version

Shards reads them without a migration, and IDs never change. Reading a file does not rewrite it.

The first time Shards writes to an old file, it tidies the frontmatter:

- Known fields move into a standard order, and unknown fields follow in their original order.
- Timestamps that Shards sets use the form `2026-09-05T07:27:02Z`. Values it did not change stay as written.
- `updated_by` is added, and a task gets a line in its body that Markdown editors can show as a checkbox.
- The file ends with one newline.

The only field in the config file that Shards needs is `vault_path`. The old names `path` and
`tolaria_path` still work.

## Scripts written for the Python version

Most commands and exit codes are the same. Check these:

- **The daemon starts by itself.** Every command that uses the vault goes through it. `SHARDS_CORE=off` does
  not bypass it: vault commands then fail.
- **Errors with `--json` are JSON**, written to stderr.
- **`task list --json`** returns `{"tasks": [...], "total": N}` instead of a bare list.
- **`task list --limit 0`** is an error. Use `--all` for every task.
- **`--blocks` and `--blocked-by` take effect.** Cycles are refused, and `task claim --strict` exits with 5 when
  the task is blocked.
- **New JSON fields come after the existing ones**, so scripts that read fields by name keep working.
- **`--help` looks different.** Do not parse it.
