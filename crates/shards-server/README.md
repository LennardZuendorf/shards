# shards-server

The single-owner Shards hub: task sync, Todoist sync and MCP for cloud agents, in one container.

Nothing is deployed and no image is published: you build it from source. The next step is deployment and
hub acceptance on the owner's host, so start with throwaway tasks.

## Run

Build from the repository root:

```bash
docker build -f crates/shards-server/Dockerfile -t shards-server .
docker run -d --name shards-hub -p 127.0.0.1:8080:8080 -v shards-data:/data \
  --env-file hub.env --restart unless-stopped --stop-timeout 60 shards-server
```

`hub.env` holds the settings. Keep it out of git.

| Variable | Meaning |
|---|---|
| `ADMIN_SECRET` | 32 to 512 letters, digits and symbols without spaces. Without it the admin routes answer 503. |
| `TODOIST_TOKEN` | Optional, for Todoist sync. |
| `ADMIN_SECRET_FILE`, `TODOIST_TOKEN_FILE` | Read the value from a file instead, as a Docker secret. Setting both forms is an error. |
| `SHARDS_MAX_VAULT_MB` | Vault limit, 1024 by default. |
| `PORT` | 8080 by default. |

With TLS from Caddy, use `compose.yaml` instead. `hub.env` goes next to it, and `HUB_DOMAIN` names
the host the certificate is for:

```bash
HUB_DOMAIN=hub.example.com docker compose -f crates/shards-server/compose.yaml up -d --build
```

## Set up

Link a vault from a laptop. `setup` asks for the admin secret at a hidden prompt, or reads
`SHARDS_HUB_ADMIN_SECRET`. It gives the hub your owner name, time zone and members, and uploads the tasks:

```bash
shards sync setup --hub https://hub.example.com
shards sync status
```

Make one token per cloud agent. `create` prints the token once, with a `.mcp.json` snippet:

```bash
shards sync token create claude-cloud     # [--read-only] [--days N]; 90 days by default
shards sync token list
shards sync token revoke ID
```

An agent token reaches tasks only. Notes, memories, scratch and assets are not on the hub.

The same admin routes work without the CLI, with the admin secret as the bearer token: `GET` and `PUT
/admin/vault`, `GET` and `POST /admin/tokens`, and `DELETE /admin/tokens/{id}`. Set the vault (`owner` and
`timezone`, optionally `members`) before the first token. Only the API makes a token that never expires:

```bash
printf 'Authorization: Bearer %s' "$SHARDS_HUB_ADMIN_SECRET" |
  curl -H @- https://hub.example.com/admin/tokens -d '{"agent":"claude-cloud","days":null}'
```

## Connect Claude Code

Add this to the repository's `.mcp.json` and give the session `SHARDS_TOKEN`. Never commit the token.

```json
{
  "mcpServers": {
    "shards": {
      "type": "http",
      "url": "https://hub.example.com/mcp",
      "headers": { "Authorization": "Bearer ${SHARDS_TOKEN}" }
    }
  }
}
```

A cloud environment must also allow the hub's host name.

## Todoist

Set `TODOIST_TOKEN` on the hub. If Todoist is on in the vault you link, `shards sync setup` hands the sync
to the hub, which then runs it while the laptop is off. It repeats at `[todoist].interval_secs` when
`[todoist] background` is on, at most once a minute.

## Limits

| What | Limit |
|---|---|
| Request body | 4 MiB; a sync request 2 MiB and 200 changes |
| Vault | 1 GiB, `SHARDS_MAX_VAULT_MB` |
| Requests | 300 a minute for each key |
| Members | 100 |
| Deleted records | kept 30 days |

## Operate

- **TLS:** the platform or a reverse proxy terminates HTTPS. `compose.yaml` runs the hub behind
  Caddy, as above. Never publish port 8080 directly.
- **Platforms:** any host with a persistent local or block volume and one replica. A deploy that
  overlaps two instances waits 30 s for the lock, then exits with a message.
- **Permissions:** the image runs as UID 10001. If `/data` is not writable by it, the server exits
  and names the UID. A new named volume already has that owner; give a mounted folder to it
  (`chown 10001:10001 <folder>`).
- **Health:** `/health` returns 503 when a commit cannot reach the volume or SQLite cannot be read.
  The container's health check runs `shards-server health`.
- **Shutdown:** SIGTERM stops new requests and drops open connections after 30 s; the hub always
  finishes the running call and its commit, then exits.
- **Upgrade:** back up, rebuild or pull, restart. Migrations go forward only; going back needs the
  backup.
- **Backup:** stop the container and copy `/data`, or take an atomic volume snapshot.
- **Restore:** put `/data` back, owned by UID 10001, and accept it before the start:

  ```bash
  docker run --rm -v shards-data:/data shards-server new-epoch
  ```

  Laptops then compare everything instead of trusting an old cursor. Check the key list: a key
  revoked after the backup works again.

## Develop

```bash
cargo test -p shards-server
task e2e        # real CLI and daemon against the hub; also the image when Docker runs
```
