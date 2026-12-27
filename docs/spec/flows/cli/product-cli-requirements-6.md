---
type: flow
updated: 2026-12-27
---

# product-cli: Requirements (6/10)

### Requirement: No rename fallbacks (CLI-R5)

Only `SHARDS_*` variables and `~/.shards` paths SHALL be read. The `MESH_*` variables and
`~/.mesh`, bridged for one release after the rename, are not read.

#### Scenario: Legacy names

- **GIVEN** `$MESH_CONFIG_PATH` and `~/.mesh/config.toml` point at a config and no `~/.shards` config exists
- **WHEN** a command runs without `--config`
- **THEN** it reports that no config was found at `~/.shards/config.toml`

Parent: [Section index](README.md).
