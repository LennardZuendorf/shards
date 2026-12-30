---
updated: 2026-12-30
---

# Desktop remote server management implementation plan

**Goal** — Connect and diagnose a Shards Hub and manage its agent tokens from Desktop.

**Architecture** — The selected vault daemon owns shared operations. The CLI and admitted Desktop calls use the same Rust logic and error mapping. React binds to the selected vault and renders the result.

**Spec:** [Desktop remote server management](../specs/2026-12-29-hub-desktop-management-design.md)

**Status** — Draft for review. The proposed host-only contract and implementation require approval.

## Global constraints

- Keep sync and credentials task-only. Reuse shared Rust operations and existing daemon admission. Agent MCP tool profiles keep their current scope.
- Gate results by the current vault and Hub generation. Keep secret-bearing results in short-lived memory and never emit their values in logs, events, or diagnostics.
- Keep existing CLI behavior and wire output compatible. Preserve configured data and explain partial or unknown outcomes.

## 1. Read-only connection and sync status

Files: `src/cli/sync.rs`, `src/sync/{mod,state,client}.rs`, `crates/shards-host/src/{tools,lib,sync_loop}.rs`, `apps/desktop/src/views/settings/SettingsView.tsx`, new `apps/desktop/src/views/settings/RemoteHubSettings.tsx` and `apps/desktop/src/lib/api/hub.ts`.

- [ ] Extract the CLI status snapshot into the sync module with the same fields and serialization. Assert unlinked, stale, refused, held-delete and error results against current CLI fixtures.
- [ ] Propose admitted `host_hub_status` (current vault, no args) and `host_hub_check` (optional target URL). Return the configured Hub, device and task status from the snapshot. Report HTTPS health and device authorization separately as checked, failed or unknown. Use existing URL validation and bounded requests. A check of an unlinked URL must never attach a credential. If reusing a credential, require the current URL and keep redirects from forwarding it to another origin.
- [ ] Add Settings navigation and typed query responses. Refresh on section entry, focus and explicit action. Do not poll a whole-vault scan from the sidebar. Treat unknown tools and malformed replies as unavailable. Test a healthy URL with a revoked device key and an offline Hub with a previous success.
- [ ] Run `cargo test -p shards --test sync_hub`, `cargo test -p shards-host --test desktop_admission` and targeted Vitest for Remote server settings. Verify the proposed tools are absent from agent MCP discovery.

## 2. Link, sync and unlink

Files: `src/sync/{link,pass}.rs`, `crates/shards-host/src/{tools,lib}.rs`, `crates/shards-host/src/bin/shards-host.rs`, `crates/shards-host/src/bin/daemon/jobs.rs`, the Settings panel and API from task 1.

- [ ] Propose admitted `host_hub_link` (URL, device, admin secret, confirmed link consequences), `host_hub_sync_now` (normal pass) and `host_hub_unlink` (graceful by default, force explicitly confirmed). Use existing link, pass and unlink semantics through the resident daemon. Register long operations in the daemon job dispatch. Keep ordinary sync away from the allow-deletes path. Recheck the latest Todoist config in Rust before honoring the link confirmation.
- [ ] Use a single Link vault confirmation for the initial task upload and the effect on configured local Todoist sync. After linking, prompt for a fresh Todoist API token only if the remote server needs one. Bind the input and reply to the selected vault. Test a partial link before Todoist handoff, a missing server credential after link, resume with the same device, current-vault change during a request, a busy sync, and forced unlink while offline. Update the Todoist settings panel to show the current owner and link to Remote server. Test a successful handback and another device retaining Todoist ownership. Persist no secret in Settings. On unknown outcomes, refresh and reconcile before retry.
- [ ] Assert status parity after each action in `crates/shards-host/tests/sync_daemon.rs` and keep `tests/daemon_cli_routing.rs` passing. Run targeted desktop tests for confirmation, retry and accessibility.

## 3. Remote agent tokens

Files: `src/cli/sync.rs`, shared token operations under `src/sync/`, host dispatch, and the Settings panel and API. Reuse existing server contracts in `crates/shards-server/src/admin.rs`.

- [ ] Move token orchestration shared by the CLI and Desktop into Rust sync operations. Propose admitted `host_hub_token_list`, `host_hub_token_create` (agent, read-only flag, days), and `host_hub_token_revoke` (token ID), each using a write-only admin credential. Preserve roster registration and rebind behavior. List agent metadata, filter device keys, and use stable IDs for revocation.
- [ ] Implement one-time display with copy and the MCP URL. Use read-only and 90 days by default. Scope one-time replies to the active UI session and current vault. Use direct one-time response delivery with reconcile-on-loss. The existing job endpoint allows repeated reads. If secret-bearing jobs become necessary, require an acknowledged consumption path. Never retain a secret-bearing reply after consumption or for another session. After a lost create reply, reconcile through the list and offer revoke or reissue.
- [ ] Test one-time secret handling, duplicate labels, foreign-vault replies, roster partial failure, and tainted error output. Run `cargo test -p shards --test sync_client`, `cargo test -p shards-server --test mcp`, and targeted desktop tests. Confirm remote MCP access using a newly issued read-only token and confirm it fails after revocation.

## 4. Todoist credential management after linking

Files: server admin dispatch and Todoist integration under `crates/shards-server/src/`, shared sync client under `src/sync/`, admitted host dispatch, and the Remote server and Todoist settings panels.

- [ ] Design and obtain contract approval for an admin-only write route such as `PUT /admin/todoist/credential` and an admitted host call such as `host_hub_todoist_set_credential`. Bind the request and its response to the selected vault and canonical server URL. Status may expose only credential presence, source and the actual last run. Ordinary device and agent tokens cannot write it. Never publish secret-bearing inputs or replies in events, logs, or resumable job payloads.
- [ ] Choose the server-side secret storage during contract review. For disk-backed storage, require authenticated encryption using an established library and a deployment-supplied key kept outside the data volume. Test continuity across restart and preserve the existing `TODOIST_TOKEN` and `TODOIST_TOKEN_FILE` startup behavior. Explicitly confirm a source change before an app-managed credential overrides a deployment-provided credential.
- [ ] Render **Enter Todoist API token** or **Replace Todoist API token** after linking. Start with an empty write-only field and accept an explicit entry. Validate the candidate before replacing a working credential. Deny cross-origin redirects, clear fields on submit or selection change, and confirm the successful operation with redacted status. An enabled handoff can resume only after the initial upload and state transfer succeed. A vault with Todoist disabled stays disabled when a credential is saved. Verify a first run and its actual reported result.
- [ ] Test absent and invalid credentials, existing deployment secrets, replacement failure, restart persistence, a wrong admin secret, device and MCP denial, vault switch, and lost replies. Run the existing server Todoist and admin integration tests and targeted desktop Settings tests before hosted acceptance.

## 5. Desktop acceptance

- [ ] Extend the desktop daemon surface checks and Hub end-to-end harness in `apps/desktop/e2e/daemon-surfaces.ts` and `crates/shards-server/e2e/e2e.test.ts`. If status polling is added, include the read in the desktop accessibility harness's read allowlist.
- [ ] In a disposable vault, link through Settings, confirm one synced task from a second client, restart the Hub and confirm that the task and link survive. Test a revoked token and a Hub outage. Verify Settings on an isolated browser and the packaged desktop where available. Record fixture versus hosted results.
- [ ] Run `cargo fmt --all --check`, the repo lint gate, desktop build and tests, `pnpm -C apps/desktop e2e:daemon`, and `task e2e`. Update the operator guide with the released UI flow after the acceptance checks.
