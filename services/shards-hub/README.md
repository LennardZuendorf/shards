# Shards hub

An always-on Shards MCP server for cloud agents, on Cloudflare Workers. The Worker handles HTTP,
tokens and storage. The Rust core runs inside it as WebAssembly and applies every task rule.

The tests run the hub in the local Workers runtime against a fake Todoist. No acceptance run against
a deployed hub is recorded, so start with throwaway tasks.

## Use

### Deploy

You need Rust, Node 22 or newer, pnpm and a Cloudflare account on the paid Workers plan.

```bash
rustup target add wasm32-wasip1
cd services/shards-hub
pnpm install
pnpm wrangler login
pnpm run deploy
pnpm wrangler secret put ADMIN_SECRET   # paste a long random secret when asked
```

`pnpm run deploy` prints the hub's address. The vault is kept in the EU. To change that, edit
`VAULT_JURISDICTION` in the repository's `wrangler.jsonc` before the first deployment; later changes start
an empty vault.

#### From GitHub, in the Cloudflare dashboard

Connect the repository to a Worker named `shards-hub` and keep the default settings: no build command,
and `npx wrangler deploy` as the deploy command. `wrangler.jsonc` installs what the build needs and
runs it. Then add `ADMIN_SECRET` under **Settings → Variables and Secrets**.

Make the secret with a password manager and keep it there: at least 32 letters, digits and symbols,
without spaces or accents.

### Set up the vault and add an agent

On the laptop whose vault you want on the hub, with `[core].me` set to your name:

```bash
shards sync setup --hub https://shards-hub.YOUR-SUBDOMAIN.workers.dev
shards sync token create claude-cloud   # shows the token once
shards sync token list
shards sync token revoke TOKEN-ID
```

Each command asks for the admin secret at a hidden prompt, or reads `SHARDS_HUB_ADMIN_SECRET`.
`setup` names you as the owner, sends your time zone and members, creates the laptop's device token
and uploads the tasks. The device token has no expiry. Each laptop needs its own `--device` name (the
host name by default): `setup` stops when another live token has it. `token create` takes `--spaces`,
`--read-only` and `--days`.

`shards sync unlink` hands Todoist back and removes the link. If the hub cannot be reached,
`shards sync unlink --force` removes the link without it, keeps every local task and says what stays
behind: the device token and possibly a running Todoist sync.

What the CLI cannot do goes through the admin API. Pass the secret on stdin, so that it is in no
process list, file or shell history:

```bash
HUB=https://shards-hub.YOUR-SUBDOMAIN.workers.dev
read -rs SECRET   # paste the admin secret
printf 'Authorization: Bearer %s\n' "$SECRET" |
  curl -sS -H @- -X POST $HUB/admin/tokens -d '{"agent":"claude-cloud","days":null}'   # never expires
unset SECRET
```

A token names one agent. Optional fields are `spaces` (`tasks` by default, also `notes`, `memories`
and `scratch`), `access` (`write` or `read`) and `days` until expiry (90, or `null` for none).

`PUT /admin/vault` also takes `members`: names the laptop's tasks already use. They are accepted on
synced tasks but hold no token, and agents cannot assign a task to them.

### Connect Claude Code

Add this to the repository's `.mcp.json` and give the session `SHARDS_TOKEN`. Never commit the token.

```json
{
  "mcpServers": {
    "shards": {
      "type": "http",
      "url": "https://shards-hub.YOUR-SUBDOMAIN.workers.dev/mcp",
      "headers": { "Authorization": "Bearer ${SHARDS_TOKEN}" }
    }
  }
}
```

A cloud environment must also allow the hub's host name.

### Todoist

The hub syncs a linked vault with Todoist itself. It needs the API token as a secret:

```bash
pnpm wrangler secret put TODOIST_TOKEN   # paste the token when asked
```

`PUT /sync/todoist` turns it on and starts a run. A timer then repeats it every `interval_secs`
seconds, at least 60; `0` means no repeat. Turning it off waits for a running sync to end. Upload
the laptop's Todoist files and every task before turning it on: a linked task the hub does not have
counts as deleted, and its item is closed. `shards sync setup` stops before this step while a task
is missing, and names it. Fix the file and run setup again.

Each run records its state in the `todoist/status` record, which `POST /sync` returns:
`state`, `last_ok`, `last_error`, `consecutive_failures`, `next_due` and the counts in
`last_report`. A missing token shows there as an error. Turning it off sets `off`. A run the hub
stopped names the reason, such as a timeout or a reply over 8 MiB.

The hub's own device name is `shards-hub`, so no laptop can take it.

## Develop

`pnpm test` builds the core and runs the hub in the local Workers runtime. `pnpm lint` type-checks.

End to end, with two laptops on the real binaries: `cargo build -p shards -p shards-host --bins` at the
repository root, then `pnpm test:e2e`. `SHARDS_E2E_SEED=7` picks the seed of its random run.

## Notes

### Limits

300 requests per minute per token, one MCP message per request, 4 MiB per request (HTTP 413, with or without a length header). A search query has at most 1,000 characters.
The vault holds at most 40 MiB. At the limit, a change that would grow it is refused (HTTP 507 on
sync) and one that shrinks it still works. With 5,000 tasks a call takes 0.2 to 0.7
seconds locally. Memory at that size is near what Cloudflare allows and is not yet measured there.

### Sync

A device token syncs one laptop. It works only on these routes, and agent tokens never do.

| Route | Use |
|---|---|
| `POST /sync` | `{since, epoch, request, changes}` returns `{rev, epoch, results, records, more}`. 200 changes and 2 MiB per request, 500 records or 2 MiB per reply. `request` is a random id, or null without changes; a repeated id returns its stored verdicts and applies nothing. 409 `cursor_ahead` when the hub is behind `since`, 409 `other_hub` when `epoch` is not this hub's, 507 when storage is full, 500 `nothing_stored` when the hub failed before it stored anything |
| `GET /sync/stream` | WebSocket. Sends `{"rev":N}` on connect and after each change. `ping` gets `pong` |
| `POST /sync/restore` | `{key}` brings back a record deleted in the last 30 days |
| `PUT /sync/todoist/files` | `{files: {stem: text}}` stores Todoist state, only while Todoist is off |
| `PUT /sync/todoist` | `{enabled, projects, interval_secs}`. While Todoist is on, 409 for every device but the one that turned it on, unless that one has no working token left |
| `POST /sync/todoist/run` | 202, and a run starts at once. 409 while Todoist is off |

A failure that stored nothing is 507 or a 500 with `kind: "nothing_stored"`, on `/sync/restore` and
`/sync/todoist/files` too. The laptop then drops the request and sends those changes one by one,
deletes first; `shards sync status` lists what stays refused. After any other 5xx or a lost reply it
repeats the same request, because the change may have been applied. 401 means the device token no
longer works: run `shards sync setup` again.

Back to the [README](../../README.md).
