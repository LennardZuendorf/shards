# Deploy a Shards remote server

The remote server runs from the same Dockerfile on each provider. Build from the repository root, run one instance, mount a persistent disk at `/data`, and let the platform serve HTTPS. The native server listens on port 8080 and reports disk and SQLite health at `/health`. Start with a throwaway vault.

| Host | Configuration | Verification |
| --- | --- | --- |
| Fly.io | [fly.toml](../fly.toml) | CLI deployment, restart, task and Todoist sync, and a fresh Codex MCP session verified |
| Railway | [.railway/railway.ts](../.railway/railway.ts) | Setup example. Hosted acceptance pending |
| Render | [render.yaml](../render.yaml) | Setup example. Hosted acceptance pending |
| Docker with Caddy | [compose.yaml](../crates/shards-server/compose.yaml) | Existing self-hosted setup |

Create a separate `ADMIN_SECRET` for each remote server and keep it in the provider's secret store. Use a random value of 32 to 512 characters with no spaces. Save it in your password manager for linking vaults and issuing agent tokens.

For Todoist token management from Shards Desktop, also set `SHARDS_TODOIST_CREDENTIAL_KEY` to a separate 64-character hexadecimal secret. Generate it with `openssl rand -hex 32`. Keep a secure backup of this key apart from the volume backup and use the same key when restoring that volume. After linking, enter the Todoist API token in the app. You can also supply `TODOIST_TOKEN` or `TODOIST_TOKEN_FILE` as a deployment credential. See [Todoist on the remote server](../crates/shards-server/README.md#todoist) for how the two sources work together.

## Fly.io

Run from the repository root after signing in with `fly auth login`. Choose an available app name and set `primary_region` in [fly.toml](../fly.toml) before the first deployment.

```bash
app=your-shards-server
fly apps create "$app"
fly config validate --strict --app "$app"
```

In Bash, run the following and paste your saved admin secret at the hidden prompt.

```bash
read -r -s -p 'Server admin secret: ' hub_admin
printf '\n'
printf 'ADMIN_SECRET=%s\n' "$hub_admin" | fly secrets import --stage --app "$app"
unset hub_admin
```

To enable Todoist token management from the app, store the credential key before deploying. For a deployment-managed Todoist token, use the same secret import procedure with `TODOIST_TOKEN`.

```bash
read -r -s -p 'Todoist credential key: ' todoist_credential_key
printf '\n'
printf 'SHARDS_TODOIST_CREDENTIAL_KEY=%s\n' "$todoist_credential_key" | fly secrets import --stage --app "$app"
unset todoist_credential_key
```

```bash
fly deploy --remote-only --ha=false --app "$app"
fly volumes list --app "$app"
fly checks list --app "$app"
curl -fsS "https://$app.fly.dev/health"
```

Fly creates a 2 GB volume on first deploy. Verify one started Machine and one attached volume in the selected region. Keep autostop off so scheduled Todoist sync can run while your laptop is offline. For GitHub deployment, use repository root as the working directory and `fly.toml` as the config path, and keep the deployment to one Machine. [Fly configuration](https://docs.fly.io/reference/configuration) · [Fly deploy CLI](https://docs.fly.io/flyctl/cmd/fly_deploy)

## Railway

Use the current TypeScript configuration format and Railway CLI 5.42.1 or later. Create an empty project in the Railway workspace and environment you want to use. From the repository root:

```bash
pnpm -C .railway install --frozen-lockfile
railway login
railway link
railway config plan
railway config apply
```

In the `shards-server` service, add `ADMIN_SECRET` under **Variables**. Add `SHARDS_TODOIST_CREDENTIAL_KEY` for app-managed Todoist credentials or `TODOIST_TOKEN` for a deployment-managed token. Generate a public domain under **Networking** and use port 8080 if Railway asks for a target port. Then upload the repository root:

```bash
railway up --service shards-server
```

The example keeps one replica awake and provisions a 2 GB volume. Railway mounts the volume as root. The start command sets the mount owner to UID/GID 10001, then drops privileges before starting `shards-server`. Verify the deployment logs and HTTPS `/health` before linking the vault. Volume-backed redeploys can briefly interrupt service. [Railway IaC](https://docs.railway.com/infrastructure-as-code) · [Volume permissions](https://docs.railway.com/volumes#permissions) · [Start command](https://docs.railway.com/deployments/start-command)

## Render

Connect the repository branch containing [render.yaml](../render.yaml) as a **Blueprint**. Render prompts for `ADMIN_SECRET` and `SHARDS_TODOIST_CREDENTIAL_KEY` during creation. For an existing service, add the credential key manually under **Environment**. Supply `TODOIST_TOKEN` there if you use a deployment-managed token. The Blueprint selects a paid `1c-2g` service, one instance, a 2 GB disk at `/data`, and a manual deploy policy.

Wait for the generated `.onrender.com` HTTPS URL to pass `/health`. Check the first deployment's logs for storage permissions. The image's UID 10001 must be able to write to the mounted disk. Services with disks stop the old instance before a replacement starts, and Render uses its default 30-second shutdown grace for these services. Verify restart recovery on this host. [Render deploys](https://render.com/docs/deploys) · [Render Blueprint reference](https://render.com/docs/blueprint-spec) · [Persistent disks](https://render.com/docs/disks)

## Link and verify

1. Confirm `GET https://YOUR-SERVER/health` succeeds and the provider shows one instance and one attached persistent disk.
2. Set `[core].me` in the disposable vault's config. In **Settings → Remote server**, choose **Add server**, check the HTTPS URL, enter the admin secret and link the vault. The operator can also use `shards sync setup --hub https://YOUR-SERVER --device test-laptop` from the terminal.
3. Use **Check connection** and **Sync now** or check `shards sync status`. Confirm the device is authorized, a sync succeeded and there are no pending changes. If you configured Todoist, enter the API token if prompted and verify an actual successful run from the remote server.
4. Create a read-only token under **Agent tokens** or with `shards sync token create test-agent --read-only`. Configure a fresh Codex session with the `/mcp` URL and agent token. Confirm tool discovery and a read-only task list. Revoke the test token when done.
5. Restart the service. Confirm the same volume is attached and the test task is still readable through a fresh or reconnected client. Test on a disposable server before putting real tasks on a new provider.

Fly is the reference deployment. Promote Railway or Render to verified after this full check on each provider. Evaluate future configs against the same requirements: durable writable storage, one always-on instance, HTTPS with MCP and sync-stream support, managed secrets, health checks and graceful shutdown. See the [remote server operator guide](../crates/shards-server/README.md) for backup, restore, limits and token handling.
