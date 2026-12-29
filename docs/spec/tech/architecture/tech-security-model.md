---
type: tech
applies: "**"
updated: 2026-12-28
---

# tech: Security Model

## Security Model

| Boundary | Rule |
|---|---|
| Local (CLI, stdio MCP, app) | Same-user trust. Identity is a spelling convention; `private` memory is a courtesy filter |
| Tauri webview | No filesystem plugin; vault I/O only through `shards_call`. One capability (`apps/desktop/src-tauri/capabilities/default.json`, window `main`) grants exactly `allow-shards-call`, `core:event:allow-listen`/`allow-unlisten`, `core:window:allow-start-dragging`/`allow-internal-toggle-maximize`, `opener:allow-open-url`, `opener:allow-default-urls`, `allow-shards-open`, `core:webview:allow-set-webview-zoom`, `core:window:allow-set-theme`, `core:window:allow-is-fullscreen`, `allow-shards-set-unsaved` (the last four added by the desktop audit fixes), `allow-shards-setup-status`, `allow-shards-setup`, `allow-shards-pick-folder`, `allow-host-pick-vault` (first run and Change folder; the folder dialog and the config write stay in Rust). `shards_open {path, with: obsidian|default|reveal}` opens a file outside the app from Rust: the path must canonicalise to a regular file inside an enabled space root of the current vault, so the webview gets no general `opener:allow-open-path` scope. Production CSP `default-src 'self'; script-src 'self'`, `connect-src 'self' ipc: http://ipc.localhost`, `img-src` adds `data: blob: asset: https:`, `object-src`/`frame-src 'none'`, `form-action 'none'`; `dangerousDisableAssetCspModification: ["style-src"]` (gap: owner review). Markdown via react-markdown without raw HTML; links open outside the app, remote images load on click (`safe-markdown.tsx`). No `quickadd` window yet |
| `shards-host` HTTP (dev/browser) | Binds 127.0.0.1 only (`--port`, `$SHARDS_HOST_PORT`, default 7878). Every route: `Host` must be `localhost`, `127.0.0.1` or `[::1]` with an optional port (DNS-rebinding guard), else 403. An `Origin`, when present, must be `http://` + a loopback host on **any** port (each worktree's Vite has its own port); `null`, `https:` and `tauri://localhost` are refused (403). `/api/call` needs `x-shards-client: 1` (forces a CORS preflight the server never answers), else 403. `/api/call` and `/api/events` need `x-shards-token` (constant-time compare), else 401. The token is 32 random bytes hex, new per launch, written 0600 to `$SHARDS_HOST_TOKEN_FILE` or `~/.shards/run/host-<port>.token` (stale file or symlink unlinked, then exclusive create) after the port is bound. The Vite dev proxy reads the file on every request and adds the header, so the browser never holds the token. `/api/health` needs only the `Host` check. No CORS headers at all |
| Daemon target (UDS + optional tailnet) | The primary local path is a per-vault Unix socket (`shards-<hash12>.core.sock`, parent 0700, socket 0600) with a peer-uid check (the 0600 `shards-<hash12>.core.token` beside it is for the shared client; the socket listener never consults it); loopback TCP keeps the host guard above. Network is off by default. `[core.network] expose = "tailnet"` binds only a Tailscale CGNAT address and requires a stable bearer token; `scopes` is read-only unless `write` is listed, and the actor comes from config, never arguments. `Tailscale-User-Login` is ignored. `host_*`, `/api/events` and `/api/shutdown` are refused off-loopback. Full rules: [threat model](tech-resident-core-network-threat-model.md) |
| `shards-server` (not deployed) | Publicly reachable; the server speaks plain HTTP, so the platform or a reverse proxy must terminate TLS; no network restriction yet. One bearer API key per agent, stored as a SHA-256 hash, expiring (90 days by default, or never on request), revocable, rate limited (300 requests a minute). Agent keys carry `tasks:read` or `tasks:write` only; device keys are for laptop sync. An admin secret from the environment or a secret file guards management; without one the admin routes answer 503. The actor comes from the key. Actor args (`claimer`, release `owner`, author `owner`, write `agent`) are absent or equal to it, else `identity_mismatch`; assignee `owner` may name any valid member. No `host_*` tools. The volume holds task text in clear: the Markdown files, and in SQLite the pending journal and the last text of deleted tasks for 30 days. Restoring a backup brings back keys revoked after it. [Decision](../../decisions/hosted-hub.md). Later scope: OAuth 2.1, accounts, teams and billing ([remote MCP](../../features/remote-mcp/tech.md)) |

**Private MCP (local implementation):** a protected local grant file supplies actors, sponsors, scopes and
credential verifiers without sync. A separate connector credential authenticates the cloud
forwarder. Rust constructs immutable per-call authority and checks visibility before
selection. No host tools, UI, public OAuth or cloud grant-authority cache. The
[persistent contract](../surfaces/tech-surfaces-private-remote-mcp-1.md#private-remote-mcp) owns the full rules;
the `shards-server` row above is a separate profile. The private profile retires after hub acceptance.
`shards-server` applies the principal's scope, object-visibility and revocation checks at dispatch, through the same core. The local operator identity and the single-principal tailnet credential cannot represent a hosted caller.

Private MCP extends S1 with principal-aware `call_in`, keeping desktop's principal-free
`call_with(cfg, name, args)` convenience wrapper over the same implementation. Both are built;
desktop adoption remains separate. No desktop work depends on the private deployment's
platform gate.

Parent: [Section index](README.md).
