# Todoist and your own hub

Shards works on one machine. Two optional things connect it to others. Back to the [README](../README.md).

| You want | Use | Syncs |
|---|---|---|
| Your Todoist tasks in the vault, and changes sent back | [Todoist](#todoist) | tasks |
| Cloud agents and other laptops to see your tasks | [Your own hub](#your-own-hub) | tasks |
| Notes and memories on another machine | git or a file sync you already have | files |

Neither needs a Shards account. The commands below need a Todoist account or a deployed hub, so they were
**not run** for this page, apart from the two `status` commands.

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

## Your own hub

A hub is a small server in your Cloudflare account. It holds your tasks, offers MCP over HTTP to cloud
agents, and runs the Todoist sync while your laptop is off. It needs a paid Workers plan.

It has been tested only in a local Workers runtime, never deployed. Start with throwaway tasks.

1. Deploy it, following the [hub guide](../services/shards-hub/README.md).
2. Link this vault:

   ```bash
   shards sync setup --hub https://shards-hub.YOUR-SUBDOMAIN.workers.dev   # not run
   shards sync status
   ```

3. Make a token for each cloud agent:

   ```bash
   shards sync token create worker           # not run
   ```

4. Connect the agent with that token, and [schedule it](agent-tasks.md#cloud-agents).

Notes, memories, scratch and assets do not sync. See
[`shards sync`](cli-reference.md#shards-sync) for conflicts, deletes and unlinking.
