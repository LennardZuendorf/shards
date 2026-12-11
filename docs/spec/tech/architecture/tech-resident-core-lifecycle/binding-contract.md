---
type: tech
applies: "**"
updated: 2026-12-10
---

# Daemon binding contract

A serving `shards-daemon` holds the vault's exclusive lifetime lock, publishes its local discovery
endpoint and answers its versioned health check. An on-demand start and an explicit keep-running
start use the same discovery path. The client attaches to the winner. The desktop and browser-dev
bridge cannot bind a competing vault service.

## Instance identity and state directory

For a given OS user and canonical vault, GUI, CLI, MCP, harness and explicit starts resolve a single
authority directory. Resolve the effective uid's home from the OS account, independent of caller
environment. Below that directory, use `.shards/run/<key>/`, where `key` is the first 16 hex of
`sha256(canonical vault path)`. A competing configuration source or incompatible client-side override
for this vault fails the handshake. Revision changes to the bound source follow the rules below.
Configuration cannot change which lock is taken. If the owner-private directory or identity cannot be
verified, fail before spawning or modifying endpoint state. An endpoint override can direct a
connection, but cannot select a second lifetime lock.

The directory is 0700, files 0600. It holds `core.lock`, `core.json` (pid, version, protocol,
socket, listener, started_at, vault, in_flight), `core.http-token` for loopback, the persistent
network `core.token` and `core.log`. Under the same user's `.shards/run/`, the socket is
`shards-<hash12>.core.sock` with `shards-<hash12>.core.token` beside it. Validate the served vault
in the handshake. A path-length fallback publishes loopback through the same locked manifest.

**Acceptance.** Race a desktop-style launcher with no `XDG_RUNTIME_DIR` against CLI and MCP launchers
with different runtime directories. All see the same owner, endpoint and vault, including after
restart. Client-specific `HOME`, socket or config overrides cannot create an additional serving
process or reclaim a live owner's socket. An incompatible request fails without processing vault data.

## Changes to the bound configuration

The daemon binds the canonical config source and holds one validated revision. CLI `config set` and the UI-only `host_config_set` retain their existing key permissions and atomic, format-preserving writes. While the daemon serves the vault, route these edits through the same serialized update path. Check the source revision before committing so an intervening edit is reported as a conflict. Config-only setup before a daemon exists remains local.

For an ordinary setting or configured operator change, publish the complete validated revision before acknowledging success. Each admitted call keeps its original config and actor through completion. Later admissions use the new revision. Signal a config change to subscribers. Session actor overrides keep their existing precedence.

Observe external edits, including replacement by rename. Refresh the bound source before admitting a client with a newer revision. A stale client can refresh its handshake against that source. An invalid edit reports the parse or validation error and blocks new vault admissions until the source is corrected and revalidated.

A change to the vault, enabled roots, pinned path identities or authorization policy requires an explicit local rebind. Stop admitting affected calls under the old authority, drain admitted work and revalidate the new roots, identities and grants before admitting new work. A successful config write reports when rebind is required. An external edit uses the same gate. A local operator can stop the old binding and restart against the corrected source. A vault change connects to the target vault's own lock. Old clients must explicitly rebind before accessing that target. Revocation checks still apply at dispatch. Configuration edits never widen remote grants.

## Transition from the existing host

In the current implementation `shards-host --service` requests the lifetime lock and binds the
per-vault endpoint. Its lock location depends on the launching environment's `XDG_RUNTIME_DIR` or `HOME`. A mixed-version upgrade must detect and drain the legacy owner, or refuse to start if exclusive ownership cannot be established. It must not unlink or adopt a live legacy endpoint. Plain `shards-host` is an earlier standalone loopback development host and
holds no daemon authority. The daemon release must use the same lock, vault key and discovery
protocol on every entry point. An old standalone host is never discovered as the daemon. The
[transport](../tech-resident-core-transport.md) describes the guarded loopback alternative when
the Unix socket path cannot fit. A clean stop removes per-launch endpoint state under the lock.

The 2026-12-05 opt-in binding decision applied to the legacy host executable during migration.
The 2026-12-10 target makes daemon dispatch mandatory for surface vault operations.
