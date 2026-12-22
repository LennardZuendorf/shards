# Shards hub

An always-on Shards MCP server for cloud agents, on Cloudflare Workers. The Worker handles HTTP,
tokens and storage. The Rust core runs inside it as WebAssembly and applies every task rule.

**State:** tested locally in the Workers runtime, never deployed. It holds its own tasks and does
not sync with a local vault yet. Use throwaway tasks until sync exists.

## Deploy

You need Rust, Node 22 or newer, pnpm and a Cloudflare account on the paid Workers plan.

```bash
rustup target add wasm32-wasip1
cd services/shards-hub
pnpm install
pnpm wrangler login
pnpm run deploy
(umask 077; openssl rand -base64 48 > ~/.shards-hub-admin)
pnpm wrangler secret put ADMIN_SECRET < ~/.shards-hub-admin
```

`pnpm run deploy` prints the hub's address. The vault is kept in the EU. To change that, edit
`VAULT_JURISDICTION` in `wrangler.jsonc` before the first deployment; later changes start an empty
vault.

## Set up the vault and add an agent

```bash
HUB=https://shards-hub.YOUR-SUBDOMAIN.workers.dev
admin() { curl -sS -H "Authorization: Bearer $(cat ~/.shards-hub-admin)" "$@"; }

admin -X PUT  $HUB/admin/vault  -d '{"owner":"YOUR-NAME","timezone":"Europe/Berlin"}'
admin -X POST $HUB/admin/tokens -d '{"agent":"claude-cloud"}'   # shows the token once
admin         $HUB/admin/tokens                                  # list
admin -X DELETE $HUB/admin/tokens/TOKEN-ID                       # revoke
```

A token names one agent. Optional fields are `spaces` (`tasks` by default, also `notes`, `memories`
and `scratch`), `access` (`write` or `read`) and `days` until expiry (90, or `null` for none).

## Connect Claude Code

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

## Limits

300 requests per minute per token, 4 MiB per request. With 5,000 tasks a call takes 0.2 to 0.7
seconds locally. Memory at that size is near what Cloudflare allows and is not yet measured there.

## Develop

`pnpm test` builds the core and runs the hub in the local Workers runtime. `pnpm lint` type-checks.
