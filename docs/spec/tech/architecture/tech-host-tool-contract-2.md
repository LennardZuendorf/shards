---
type: tech
applies: "**"
updated: 2026-12-27
---

# tech: Host Tool Contract (2/2)

**Current embedded-host identity.** `adopt_configured_identity` sets `$SHARDS_AGENT` to `[core].me` at process
start, before any thread exists, so the core acts as the human. The host reads display names,
kinds, colours and avatars from `[[members]]` (`crates/shards-host/src/members.rs`); the core reads
only their ids ([identity config](tech-data-contracts.md)). With
no `[core].me` the host acts as whatever `$SHARDS_AGENT` / `[core].agent` names.

**Shared daemon target.** Resolve the desktop human identity per UI request and retain the independent actor of every CLI or MCP caller. The daemon never adopts a client identity in process-wide environment. [Client context](tech-resident-core-consumers.md).

**Planned, not built** (design in [features/desktop-app/tech.md](../../features/desktop-app/tech.md)
§ Designed, not built): `call_undoable` undo tokens,
`host_config_set`, scratch body replace,
host adoption of `Server::call_with`, `Config::operator()`, vault-relative event paths with
`seq` and `config`. The core `call_with` / principal-aware `call_in` dispatcher is delivered
by private MCP; host adoption remains separate.

**Dropped** (owner, 2026-12-27): `host_memory_list` and `host_memory_recall_as` until a screen needs
them, restore-as-replace with `expected_sha256`, the kind → HTTP status map, `--static` and the token
gallery route. The feature design files still describe them.

Parent: [Section index](README.md).
