---
type: flow
updated: 2026-12-10
---

# product-cli: Configuration and identity precedence

## Configuration and identity precedence

The first source that is set wins. The `MESH_*` and `~/.mesh` rungs are a one-release
compatibility bridge ([product-roadmap.md](../../concepts/roadmap/README.md) § Decision log, D1) and are removed
in the release after shards-rebrand. This table owns the acting-identity rule; other docs cite it.

| Setting | Precedence (highest first) |
|---|---|
| Config file | `--config` > `$SHARDS_CONFIG_PATH` > `$MESH_CONFIG_PATH` > `~/.shards/config.toml` > `~/.mesh/config.toml` |
| Vault root | `--vault` > `$SHARDS_VAULT` > `$MESH_VAULT` > `[core].vault_path`; none set is a validation exit. `shards init` proposes `~/.shards/vault` (or `~/.mesh/vault` when only that exists) |
| Acting identity | `--owner` > `$SHARDS_AGENT` > `$MESH_AGENT` > `[core].me` > `[core].agent` (legacy key). Resolve the acting identity per local CLI invocation or MCP session. The desktop uses its configured human identity |
| Search binary | `$SHARDS_INDEXED_BIN` > `$MESH_INDEXED_BIN` > `indexed` on `PATH` |

Identity is a spelling convention for trusted local callers, validated against the configured
roster. The daemon binds each request to its caller's identity. It never lets its launcher's
environment or another client supply that identity. Remote callers use the authenticated
principal and grants of their remote profile. UI writes use the configured human identity.
Today the linked CLI and MCP use the legacy `[core].agent` fallback, and the embedded desktop
host sets its process environment at startup. Those behaviours are migration inputs.

`shards config set` is the one command that both creates the config and applies an edit when no
file exists: it seeds the defaults `init` writes and then sets the key. `init` remains the verb
that creates and attaches the vault directory. (`config path` and `completions` also exit 0
without a file, but they neither read nor write the config.)

---

Parent: [Section index](README.md).
