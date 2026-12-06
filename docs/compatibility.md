# Vault compatibility and migration

What Shards reads from older vaults, and how to move a Python-era vault across. Back to
the [README](../README.md).

---

## Compatibility with a Python-era vault

A vault written by shards 0.1.0 is read as-is. The reader accepts everything PyYAML wrote —
alphabetically sorted keys, space-separated timestamps (`2026-09-05 07:27:02.307028+00:00`),
bare dates, naive datetimes, non-UTC offsets, quoted scalars, anchors and aliases, `null`, `[]`,
and any unknown key including one literally named `extra`. Unknown keys round-trip in place and
are never dropped; a file shards only reads is never rewritten.

On the **first write** to a file, shards re-emits it in its own canonical form. Four things
change, and nothing else does:

1. **Key order** is the model's declaration order (`id, type, title, tags, owner, created,
   updated, related, …space-specific…`) followed by unknown keys in their original order —
   readable for a human and for a Markdown editor, rather than alphabetical.
2. **Timestamps shards sets** are RFC 3339 UTC `YYYY-MM-DDTHH:MM:SSZ` (with `.ffffff` only when
   non-zero) instead of PyYAML's space-separated `+00:00` form. Scalars shards did not modify are
   re-emitted verbatim from their preserved raw text.
3. **One trailing newline** at end of file, where the Python era stripped it.
4. **The actor stamp appears** — `updated_by` (and, on a create, `created_by`) is added when an
   identity resolves, plus `line_digest` for the managed body line a legacy file gains.

Compatibility is *semantic*, not byte-level: a checked-in Python-written vault
(`tests/fixtures/python-vault/`) gates the test suite on every typed field, every unknown key and
every listing order surviving a load → dump → load round trip. Machine JSON pins key **order**,
not whitespace. Existing ids are never recomputed, so no id ever changes.

---


## Migrating from the Python-era version

The vault needs no migration (see
[Compatibility with a Python-era vault](#compatibility-with-a-python-era-vault)), and neither
does the config. Five things changed on the surface:

- **The daemon is gone.** `shards daemon start|stop|status` still parses — it is a hidden,
  non-spawning shim that keeps every key, string and exit code so no existing script crashes —
  and no command depends on a background process. Every command reads disk directly and a write
  is visible to the very next read by construction. What the daemon did for search freshness and
  folder reconciliation is now **`shards watch`**, an explicit foreground process you start when
  you want it. The one resident service is **`shards-host`**: the desktop app already runs it, and
  a `--json` task verb or `recent-activity` forwards to a per-user core it spawns on demand, or
  to the host `SHARDS_HOST_URL` pins. `SHARDS_CORE=off`, or no installed `shards-host`, runs the
  same verb in process; an installed core that cannot start fails the command at exit 1.
  `recent-activity` no longer emits `daemon down, scanning the folder directly`, because the
  direct scan is the default path; `search --health` keeps its `daemon_up` key at the same position
  and now reports watcher liveness.
- **Errors under `--json` are a JSON object on stderr**, not plain text. Human mode, stdout and
  every exit code are unchanged.
- **`--blocks` / `--blocked-by` are live**, not inert: they are cycle-checked and mirrored, and
  **exit code 5** is now reachable from `task claim --strict`. `--limit -1` keeps its meaning
  (negative is unbounded) and now parses in both the space-separated and the `--limit=-1`
  form. `task list` no longer reads `--limit 0` as "no rows": it is exit 2 naming `--all`, the
  one spelling for complete enumeration (shards#72).
- **`--help` is clap's rendering**, not rich's — no box drawing, and a bracketed string prints
  literally (`Owner identity (must be in [tasks].collections).`). Every usage line, ordering,
  help string, default and required marker is preserved; only the frame changed.
- **New keys are appended, never moved.** `shards status` keeps every key at its old position and
  adds the per-space, dependency, spaces and watcher groups after `agents` (with
  `dangling_links` now capped at 50 and `dangling_links_total` carrying the real count);
  `task get` appends `"ready"` after `body`, with `body_sha256` last; `session-start` gains
  `reason: "memory"` entries,
  `--no-memories` and `--budget`. Unknown config tables and keys are now ignored rather than
  rejected, so a fleet mid-upgrade keeps working.

Everything else — every flag, default, output line, key order, stderr notice and exit code — is
preserved. `shards --version` prints the product version (`0.3.0` in this release).

---

## Upgrading from mesh

Your vault needs no changes. Six steps:

```
Upgrading from mesh → Shards
  1. Binaries:   mesh → shards, mesh-mcp → shards-mcp (reinstall: ./scripts/install.sh)
  2. MCP config: "command": "mesh-mcp"  →  "command": "shards-mcp", server key "shards"
  3. Allowlists: mcp__mesh__*  →  mcp__shards__*   (tool names: mesh_* → shards_*)
  4. Plugin:     reinstall "shards" from the marketplace
  5. Env:        MESH_* → SHARDS_*   (legacy names remain compatibility fallbacks)
  6. Home:       mv ~/.mesh ~/.shards (~/.mesh remains a compatibility fallback)
  Your vault needs no changes.
```

`MESH_*` and `~/.mesh` remain compatibility fallbacks in this release. A one-line deprecation
notice on the error stream is planned (not built yet). MCP tool names have no `mesh_*` alias.
