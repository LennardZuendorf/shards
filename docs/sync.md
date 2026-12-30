# Todoist and your remote server

Shards works on one machine. Two optional things connect it to others. Back to the [README](../README.md).

| You want | Use | Syncs |
|---|---|---|
| Your Todoist tasks in the vault, and changes sent back | [Todoist](#todoist) | tasks |
| Cloud agents and other laptops to see your tasks | [Remote server](#remote-server) | tasks by default, memories with [opt-in replication](#extend-a-trusted-link) |
| Other Markdown on another machine | git or a file sync you already have | files |

Neither needs a Shards account. The commands below need a Todoist account or a deployed remote server.

## Todoist

```bash
shards todoist connect            # not run: asks for your API token
shards todoist pull --dry-run     # not run: what a pull would change
shards todoist sync               # not run: both directions
shards todoist status
```

Start with no listed projects: everything is copied in and nothing is sent back. Add projects under
`[todoist]` when you want changes to travel. **Deletes then travel both ways.** The full rules are in the
[CLI reference](cli-reference.md#shards-todoist).

`shards watch` repeats the sync while it runs. So does the desktop app.

<a id="your-own-hub"></a>

## Remote server

The remote server runs as a Docker container on your own host. It holds your tasks, offers MCP over HTTP to
cloud agents, and runs the Todoist sync while your laptop is off.

Start with throwaway tasks. The first Fly.io deployment has passed task sync, Todoist sync and remote MCP checks.

### Link from Shards Desktop

1. Deploy the server using the [hosting examples](hub-deployment.md) or the [Docker Compose setup](../crates/shards-server/README.md#run).
2. Set `me` under `[core]` in the vault config. In **Settings → Remote server**, choose **Add server** and enter its base HTTPS URL. **Check server** tests server health before you link.
3. Enter a device name and the server admin secret. Choose **Link vault** to upload tasks, owner identity, time zone and member names. If this vault uses Todoist, its local Todoist sync stops when the link is saved. The server takes over after the initial task upload succeeds.
4. If the server needs a Todoist credential, choose **Enter Todoist API token** and enter your Todoist token and the server admin secret. This requires the [server credential key](../crates/shards-server/README.md#todoist). Use **Check credential status** to see how the server gets its token and whether the app can replace it. Verify the first Todoist run in **Settings → Todoist**.

### Check sync and connect agents

In **Settings → Remote server**, **Check connection** reports server health and device authorization separately. **Task sync** shows the last successful sync, pending changes, conflicts and any changes the server refused or held back. Choose **Sync now** for an immediate pass. If you linked but the initial upload or Todoist handoff did not finish, choose **Resume setup** with the same server and device.

Open **Agent tokens** to create, list or revoke tokens with the server admin secret. Choose read-only access for agents that only need to read tasks. Copy the new token and `/mcp` URL from the one-time setup dialog, then configure the [agent's MCP client](../crates/shards-server/README.md#connect-a-client).

### Use the CLI

```bash
shards sync setup --hub https://hub.example.com
shards sync status
shards sync token create worker --read-only
```

The daemon keeps a live stream open to the remote server and syncs when something changes. It also makes a
fallback pass: every 10 minutes while the stream is connected, the last pass had nothing refused and
the folder watcher runs, and every 60 seconds otherwise. So `sync status` can show a last success up
to 10 minutes old on a healthy link. The remote server's sync and MCP replies are gzipped.

See [`shards sync`](cli-reference.md#shards-sync) for conflicts, deletes and unlinking.

### Extend a trusted link

By default, the hub synchronizes tasks and a new agent key grants task access.
For a fresh disposable link, enable either or both options explicitly.

```bash
shards sync setup --hub https://hub.example.com --memories --forwarding
shards sync token create worker --profile agent --spaces tasks,memories,scratch
```

**Enabling memory replication copies complete shared and private Markdown to the hub volume
and every memory-enabled replica.** Protect those devices and their backups accordingly.
Agent keys are separate. A read grant respects the authenticated actor's visibility.
A device key for an existing task-only link does not gain privileges by editing configuration.
First finish outstanding syncs and back up the vault. Revoke the old device key through
`shards sync token revoke ID` and run setup again with the desired options.

Forwarding lets the daemon poll the hub for authorized note, project, scratch and asset calls.
Only one live device can serve the link. Tasks and synchronized memories stay available while
the laptop sleeps. Check `partial` and `missing_spaces` before treating search results as complete.
Graph and context queries follow links across authorized tasks, memories and notes.
A missing or oversized note snapshot makes a hub-seeded traversal partial. A note seed
requires the linked daemon. A local-only request that could not start reports `vault_unavailable` and `not_started`.

Connect each agent to the hub's HTTPS `/mcp` endpoint with its own bearer key.
Use `--read-only` for read access. Available spaces are tasks, memories, notes, scratch and assets.
Use `--allow` with a comma-separated subset of `guide:read`, `notes:adopt`,
`memories:supersede` and `memories:forget` for individual additional permissions.
Each mutation also requires write access to its space. Prefer separate create and supersede calls.

For linked and hub mutations, clients may set a unique 32-digit hexadecimal `_meta["shards/requestId"]`
in the MCP call parameters. To look up the recorded status, send the same tool and arguments
with the same key and ID and set `_meta["shards/outcome"]` to true. A lookup never executes
the write. An unknown outcome requires reading the authoritative record before retrying.
For note adoption, `committed_count` is the length of the confirmed prefix of the original
path list. After a lost reply or a partial result, submit the original request with
`_meta["shards/reconcile"]` set to true and omit `shards/outcome`. The original daemon
checks the recorded note IDs against the current files without repeating the adoption.
The response includes only the verified prefix of permitted IDs and relative paths.
Check any remaining paths individually before starting another batch.

If the lookup reports `reserve_started`, the device may have reserved the asset.
If it reports `parent_committed`, inspect the embed and sidecar. To reconcile a
pending attachment, repeat the same arguments and ID with `_meta["shards/reconcile"]` set to true
and omit `shards/outcome`. A reservation requires a matching device receipt before the hub
can link the parent. After parent commit the hub verifies the existing link and embed before
the daemon finishes the sidecar. For a note target, the daemon checks its receipt and the
existing embed before repairing the links. A replacement agent key cannot take over a
revoked key’s receipt. A changed asset revision or missing embed needs review.

Keep existing clients on their original profile during the pilot.
