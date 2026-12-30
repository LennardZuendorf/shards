---
updated: 2026-12-30
---

# Desktop remote server management

Status is proposed. A person using Shards Desktop can link their current vault to a deployed Hub, see whether it is syncing, and issue or revoke credentials for remote agents. The Fly.io acceptance run proved this workflow through the CLI and a fresh Codex desktop session. Today the owner's app shows Todoist status, while the Hub link, sync diagnostics, and agent tokens require a terminal.

## Context

- Serves [Hosted Hub](../../spec/decisions/hosted-hub.md) and [the remote server operator workflow](../../sync.md#remote-server).
- Constrained by the single-owner, task-only Hub, the existing CLI transport and local daemon admission, and the [desktop design system](../../spec/design.md).

## Proposed approach

Add **Settings → Remote server** with **Connection**, **Task sync**, and **Agent tokens**. Use **Remote server** in UI and operator docs. The crate and binary stay `shards-server`. Keep **Settings → Todoist** for the Todoist integration. Its status shows **Runs on this Mac** before linking and the remote server as the owner after linking, with a shortcut between the two panels. Use shared Rust commands under the selected vault daemon so Desktop and CLI agree on link, sync, errors, and credentials. Use the existing Settings rows and dialogs.

A compact connection row in Settings is sufficient for the first release. A sidebar indicator is a follow-up if it can use a cheap cached state. A standalone connection manager would duplicate the app's selected vault, introduce another navigation surface, and separate status from its recovery actions.

### Connection

Show the selected vault, Hub URL, and device name. An unlinked vault offers **Add server**, then **Check server** and **Link vault**. Check Hub tests public HTTPS health without uploading tasks or enrolling a device. For linked vaults distinguish public Hub health, device authorization, and the last successful task sync. A public health response alone cannot establish that the device is authorized. Use available authenticated sync evidence or an explicit bounded connection check. Never claim realtime transport from the presence of a link. If surfacing stream state, read it from the current daemon generation.

Link takes the URL, device name and a write-only admin secret. Show the existing owner identity and require it before enrollment. Before confirming, show that the Hub receives tasks, owner, time zone and member names. If Todoist is configured, the link review explains that local Todoist sync stops when the link is saved. The same **Link vault** action confirms this and the task upload. The daemon rechecks the current config before setup. Setup transfers sync state and settings. After linking, ask the operator to enter their Todoist API token again if the server needs one. The connection flow does not retrieve the Mac’s saved Todoist token. Local background Todoist sync stops when the link is saved. The server enables Todoist after a successful complete task upload. Report the first server-side Todoist run independently. A partial task upload or missing server credential can leave Todoist paused or failing while the vault shows as linked. Show the reported state and the action to resume setup or fix the credential. If already linked to another URL, preserve that link until the operator explicitly unlinks. A failed or interrupted initial upload can leave a valid link. Refresh authoritative state and offer resume or reconciliation without duplicate enrollment.

Unlink should use the existing graceful flow. If it is blocked, show the pending changes and separately confirm any forced unlink. A forced unlink can strand unsent or unfetched changes. After graceful unlink, show local Todoist as resumed only when the handback succeeded. If another device owns Todoist on the server or unlink is forced, keep local background Todoist disabled.

### Task sync

Show last success, last error, pending changes, conflicts, refused changes, held deletes and lost claims when present. Distinguish stale evidence, unreachable Hub, invalid or revoked device key and older local daemons. **Sync now** uses the same normal pass as the CLI. Keep held deletes protected. Display an in-progress action and refresh the status after the daemon reports the outcome. On lost replies, reread state before offering another mutation.

### Todoist credential on a linked vault

Show **Enter Todoist API token** in Remote server and Todoist settings after linking when the server needs a credential. Show **Todoist sync paused** independently of task sync and offer the action beside the status. The dialog shows the destination server and asks the user to enter their Todoist API token again, with the server admin secret. Keep the token field empty when opening the dialog and clear it after submission or dismissal. Once a writable credential is present, offer **Replace Todoist API token**. Saving does not reveal the existing value.

Send the credential over the admitted local daemon to the selected server’s admin API over HTTPS. Store it in a server-managed secret store. A deployment-provided credential remains supported. Report its source and require an explicit operator transition before a UI-managed credential takes precedence. Saving a credential does not enable Todoist if the integration is off. For an active handoff, retry Todoist only after the task upload and handoff finish, and report the server’s actual result separately from credential storage. On failure, keep the vault linked and show the recovery action. If replacement validation fails, retain the previous working credential.

### Agent tokens

Require the admin secret before listing agent tokens. Show agent labels, scope, creation, expiration and revocation state. Use stable IDs to identify tokens because names can repeat. Device credentials belong to the link and cannot be revoked from this panel. Create accepts agent name, read-only or read-write access, and expiry. Propose read-only and the CLI's 90-day expiry as defaults. The task scope is fixed. Follow the CLI's local roster and rebind rules.

Show a new token once, with **Copy token**, the `/mcp` URL and credential-free setup instructions for Codex and Claude Code. A fresh client should prove it can discover tools and read a task. On a lost create reply, list existing tokens and allow recovery by revocation and reissue. Require confirmation before revocation. Keep admin credentials ephemeral and token values out of persisted UI state, logs, URLs, telemetry and diagnostic output. Clear credential dialogs when the selected vault or Hub changes.

## Acceptance

- A desktop user can check, link, sync and unlink a vault through the admitted daemon. The CLI reports the same state and Todoist handoff.
- A healthy endpoint paired with an invalid device token appears unauthorized. An unreachable endpoint preserves the timestamp of the last successful pass.
- A desktop-issued read-only token works in a fresh Codex session through `/mcp`. Revocation prevents a new call. A list response never includes credential values.
- A linked vault can set and replace the remote Todoist credential in Desktop. The server persists the accepted credential across restart, and a failed replacement leaves the existing credential usable. The credential never appears in a status response.
- Switching vaults during a check or write cannot update the new vault's UI or reveal the old vault's credential.

OAuth for ChatGPT web apps, public multi-owner hosting and new sync spaces are outside this draft. Proposed host-only commands require explicit contract approval before implementation.
