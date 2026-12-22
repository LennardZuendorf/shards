# Shards hub implementation plan

**Spec:** [Shards hub design](../specs/2026-12-22-shards-hub-design.md)
**Order:** units run in sequence unless noted. Each unit is one reviewable change.

## hub/0 — Publish a current release

Handled separately by the owner. The hub does not depend on it.

## hub/1 — Core builds for WASM

- Move terminal, process, watcher and HTTP dependencies behind non-WASM targets in `Cargo.toml`.
- Remove the domain's references to `crate::cli` (`src/ctx.rs`, `src/mcp/{errors,tools}.rs`,
  `src/search/{mod,health}.rs`, `src/domain/lenses.rs`) by moving shared helpers down.
- Add WASM variants for `src/storage/{atomic,lock,raw}.rs`, and gate the trash and `indexed` lookup.
- Read `[core].timezone` wherever the core computes local dates.
- Return `claim_conflict` with a visible holder from `src/mcp/remote.rs::safe_error`.

**Done when:** `cargo build --target wasm32-wasip1` runs in CI, the native suite passes with no
golden changes, and tests cover time zones, visible holders and hidden holders.

**Open:** the CI step. Add it to the Linux `check` job in `.github/workflows/quality.yml`, using a
login that may edit workflows:

```yaml
      - name: Core builds for the hosted hub (wasm32-wasip1)
        if: runner.os == 'Linux'
        run: |
          rustup target add wasm32-wasip1
          cargo clippy --locked -p shards --lib --target wasm32-wasip1 -- -D warnings
```

## hub/2 — Hub service (built)

- `crates/shards-hub`: a WASI command that reads one request and writes one result, no unsafe code.
- `services/shards-hub`: Worker, Durable Object, Markdown in SQLite, hashed tokens and an admin API
  behind one secret. The official SDK handles MCP framing for current and older clients.
- Stored files are read-only in memory, so a changed path is a new object and commits are exact.

Tests in the Workers runtime cover claim races, wrong actor, missing scope, revocation, restart, a
trap during a call and a failed commit. File revisions move to hub/4, which defines their use.

**Open:** a CI job, which needs a login that may edit workflows. It runs `pnpm install
--frozen-lockfile`, `pnpm lint` and `pnpm test` in `services/shards-hub` on Linux.

## hub/3 — Real cloud proof

Deploy to the owner's Cloudflare account with disposable tasks. From a real Claude Code cloud
session, list, claim, append and finish a task with the laptop off.
Load 5,000 tasks and make 200 calls as well. Locally the runtime settles about 170 MB above idle,
and Cloudflare allows 128 MB per isolate.
**Done when:** the run is recorded, including whether a network secret reaches MCP requests. If it
does not, decide between an environment variable and OAuth before hub/4. **Needs owner access.**

## hub/4 — Task sync

- File revisions and tombstones in the hub's SQLite.
- `src/sync/`: bases, scan, apply and the pure merge. The same merge runs in the hub.
- The daemon schedules passes. `shards sync` adds `setup`, `--once`, `status`, `conflicts`,
  `resolve`, `restore` and `token create|list|revoke`.
- Longer ids, hub-first claims, tentative claims and the mass-delete stop.

**Done when:** a seeded simulator with two devices, random edits, disconnects and crashes ends
with identical vaults, no duplicate ids and no lost version. Both sides' claim races have one winner.

## hub/5 — Todoist on the hub

Record-and-replay HTTP, alarm schedule, base handover, and a refusal on linked laptops.
**Done when:** existing Todoist tests pass through replay, handover creates no duplicate, and a
crash after a Todoist write but before the commit recovers.

## hub/6 — `shards setup`

Service install, plugin install with its MCP connection and skills, a cloud variant of the plugin, hub link, token output, checks, `--dry-run` and `--undo`.
Reuse the packaging and verification in PR #260. Can run beside hub/5.
**Done when:** a clean macOS and Linux account goes from install to a verified task in every
client found, a second run changes nothing, and undo restores the original files.

## hub/7 — OAuth

Add `workers-oauth-provider` and an owner-only consent page that selects the agent and spaces.
Move this before hub/4 if hub/3 shows static tokens cannot work.
**Done when:** Claude.ai connects, refreshes and loses access after revocation.

## hub/8 — Daily use, then clean up

Use the hub for seven days with real tasks. Then remove the retired gateway, service and specs,
and start memories and notes sync as a separate feature.
