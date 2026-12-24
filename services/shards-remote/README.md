# Shards private remote MCP

Reach your vault over MCP from another device on your tailnet. This Node service accepts MCP requests
and forwards them to `shards-gateway`, which runs beside the vault. The gateway, written in Rust, decides
who may do what and runs every tool. This service stores no grants and no vault content.

```
MCP client ──tailnet──▶ shards-remote ──tailnet──▶ shards-gateway ──▶ vault
```

> [!WARNING]
> **Experimental and not deployed.** The code passes its local tests, but no image build, Vercel
> deployment or real tailnet run has been recorded. The root `vercel.json` keeps it at zero instances.
> Connecting the repository to Vercel is not approval to activate it.

Setting up the gateway and its grants is covered in [Private remote MCP](../../docs/private-remote-mcp.md).

## Check it

Use Node 24.15.0 and pnpm 12.6.0:

```sh
pnpm -C services/shards-remote install --frozen-lockfile --ignore-scripts
pnpm -C services/shards-remote test     # needs OpenSSL and loopback sockets
pnpm -C services/shards-remote lint     # strict type-check
pnpm -C services/shards-remote build    # compile to dist/
```

To include the test against the real gateway, which is skipped otherwise:

```sh
cargo build -p shards-gateway -p shards-host --bins
SHARDS_GATEWAY_BIN="$PWD/target/debug/shards-gateway" pnpm -C services/shards-remote test
```

## Configure it

`.env.example` lists every setting. Inject real values at runtime and never commit them.

Three secrets do three jobs. None replaces another:

| Secret | Proves |
|---|---|
| Tailscale enrollment key | This service may join the tailnet as a tagged, ephemeral node |
| Connector token | This service may talk to the gateway |
| Client grant token | The caller may use the vault; sent as the MCP bearer token |

Both origins must be exact `https://*.ts.net` origins, and the gateway needs a valid TLS certificate.
Grants are issued and revoked with `shards-gateway` on the vault machine, which must stay awake and
reachable.

## How it behaves

- **Requests:** only `POST /mcp`, one JSON-RPC message each. Batches, sessions and resume headers are
  rejected. `Host`, and `Origin` when present, must match the private origin.
- **Startup:** the supervisor joins the tailnet, starts Node on `127.0.0.1:8787` and checks that the
  gateway is compatible. Only then does it advertise the Tailscale Service. It never changes tailnet
  policy, so an administrator must set up the Service, HTTPS and access rules first.
- **Outbound traffic:** requests go through Tailscale's local proxy at `127.0.0.1:1055`. Set
  `SHARDS_OUTBOUND_PROXY` to change the port. Generic proxy variables have no effect.
- **Shutdown:** `SIGTERM` drains the Service, then gives open requests 20 seconds. If a child process
  exits unexpectedly, the instance stops.
- **Logs:** fixed lifecycle events only, never request content.

**Never retry a lost write automatically.** If a response disappears after the gateway may have run the
call, the result says `outcome_unknown`. Inspect the vault before you send it again. `completed` means the
call ran, not that it succeeded.

**Large integers** keep every digit on the wire, but most JavaScript clients round them when parsing. Use a
lossless JSON decoder or read the text content if you need full 64-bit values.

## Before the first deployment

The Dockerfile pins its Node and Tailscale images by digest and needs no TUN device or privileged mode.

```sh
docker build --platform linux/amd64 -t shards-remote:trial services/shards-remote
```

Keep the Vercel project root at the repository root. Then use a disposable vault, tailnet client and cloud
project to prove each of these:

- [ ] Vercel support confirms that inbound traffic over a Tailscale overlay is allowed
- [ ] A second tailnet client can connect; the public hostname and outsiders cannot
- [ ] The Service stays reachable through restarts, redeploys and overlapping instances
- [ ] A revoked grant stops working, and a lost write reports `outcome_unknown`
- [ ] Secrets are safe to inject: Vercel also passes environment variables as build arguments, although
      the Dockerfile uses none
- [ ] The trial's nodes, Service, keys and cloud resources are removed afterwards

Do not add a public route or Tailscale Funnel as a fallback.
