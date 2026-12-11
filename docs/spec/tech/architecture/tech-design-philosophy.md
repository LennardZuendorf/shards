---
type: tech
applies: "**"
updated: 2026-12-10
---

# tech: Design Philosophy

## Design Philosophy

1. **One dispatcher, three transports.** UI, CLI and MCP route all vault work through the daemon to one synchronous Rust implementation. Each surface keeps its own presentation and permitted operations.
2. **The folder is the database.** Indexes, sync state and caches are rebuildable dot-paths.
3. **Sync core, async edges.** No async runtime in core; outer crates use `spawn_blocking`.
4. **Local trust, server enforcement.** Locally any process may act as anyone; on the server the
   actor comes from the token and nothing else (research: mcp-oauth §7).
5. **Local-first operation.** The first vault client starts the daemon. The UI, remote service and sync are optional.

Parent: [Section index](README.md).
