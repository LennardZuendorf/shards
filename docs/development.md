# Building and running from source

The CLI, the stdio MCP server and the desktop app all build from this checkout. The app is a
long-running process by choice: no CLI, MCP or vault command needs it. Back to the
[README](../README.md).

---

## Desktop app

**Desktop app** (needs Rust 1.94+, Node 24 and pnpm). Build a demo vault first, then
pick a mode. Each mode is a long-running process: stop it with Ctrl-C when you are done.

```bash
cargo build -p shards -p shards-host --bins    # build the demo CLI and its local daemon
bash scripts/demo-vault.sh --force             # /tmp/shards-demo/{config.toml,vault}; --empty for first run
pnpm -C apps/desktop install

# 1. Browser mode: shards-host (HTTP + SSE on 127.0.0.1) and Vite (http://localhost:5173)
./target/debug/shards --config /tmp/shards-demo/config.toml daemon stop      # stop the socket-only demo owner
cargo run -p shards-host --bin shards-host -- --config /tmp/shards-demo/config.toml  # port 7878
pnpm -C apps/desktop dev                                                    # second terminal
#    other ports: shards-host --port 7901, then (no `--` before --port, or Vite stays on 5173)
#    SHARDS_HOST_URL=http://127.0.0.1:7901 pnpm -C apps/desktop dev --port 5201 --strictPort

# 2. Desktop window in dev mode (Vite on 5173 + the Tauri shell)
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml pnpm -C apps/desktop tauri dev

# 3. A built app bundle (unsigned, debug)
pnpm -C apps/desktop tauri build --debug --bundles app
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml \
  ./target/debug/bundle/macos/Shards.app/Contents/MacOS/shards-desktop
```

`shards-host` writes a per-launch token to `~/.shards/run/host-<port>.token` (mode 0600). The
Vite dev proxy reads it and adds the `x-shards-token` header, so the browser never holds it.
The host refuses non-loopback `Host` headers and foreign origins. The app acts as `[core].me`
from the config (the demo sets `me = "lennard"`). Point either mode at your own vault with
`--config` / `SHARDS_CONFIG_PATH`.

## CLI and MCP without installing

```bash
cargo build --release -p shards -p shards-host   # CLI, MCP, harness, daemon and dev host
./scripts/smoke.sh      # verb smoke test against a throwaway vault
```

The live `indexed` conformance test needs an `indexed` binary. The required CI matrix has none, so
it prints `skipped: indexed binary not found` there; the opt-in `Indexed conformance` workflow
(Actions -> Run workflow) runs it for real. Locally: `SHARDS_INDEXED_BIN=/path/to/indexed cargo test --test indexed_conformance -- --nocapture`.
`scripts/record-indexed-envelope.sh` re-records its fixture.
