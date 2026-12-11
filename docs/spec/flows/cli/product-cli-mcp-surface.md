---
type: flow
updated: 2026-12-10
---

# product-cli: MCP surface

## MCP surface

- Agent tools are named `shards_*` only. `mesh_*` names are not aliased; an agent configured with
  old names reconnects to `shards-mcp` and re-reads the tool list.
- UI-only host tools (`host_*`, [tech.md](../../tech/architecture/README.md) § Host Tool Contract) are available to the local UI through the daemon. Both local and hosted MCP exclude them.
- No agent tool name contains delete, remove, clear, status, reindex or daemon; those
  verbs stay outside agent MCP (pinned by the MCP name-ban test). The local memory tool profile includes `shards_memory_forget`; remote access uses its own explicit policy.
- Every tool parameter carries a description; enums list the real domain literals.
- Failures cross as the same structured envelope the CLI emits, never a stack trace.

---

Parent: [Section index](README.md).
