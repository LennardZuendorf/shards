# Development

Build and run Shards from a checkout. Before you change anything, read [AGENTS.md](../AGENTS.md) for the
rules of the repository. Back to the [README](../README.md).

## CLI and MCP server

You need Rust 1.94+; `rustup` picks the pinned version.

```bash
cargo build -p shards -p shards-host --bins   # CLI, MCP server and daemon
cargo test -p shards                          # core tests
./scripts/smoke.sh                            # every command against a temporary vault
./scripts/install.sh                          # install into ~/.cargo/bin
```

Build the daemon together with the CLI. The CLI starts the `shards-daemon` that sits beside it.

## Checks

CI runs only what a change can affect, and [`task`](https://taskfile.dev) runs the same locally:

```bash
task check            # what a PR runs for your changes; `task check -- --all` for everything
task spec             # the spec tree (needs `vibe` or `vibe-spec`)
task lint             # format, clippy, types
task test             # Rust with the coverage floor (needs cargo-llvm-cov), frontend, remote, release
task e2e              # release binaries, desktop workflows, accessibility (needs Playwright Chromium)
```

## Desktop app

You also need Node 24 and pnpm. Start with a demo vault, so you do not test on your own files:

```bash
bash scripts/demo-vault.sh --force            # writes /tmp/shards-demo
pnpm -C apps/desktop install
```

`--empty` skips the content and shows the first-run screens.

**In a window:**

```bash
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml pnpm -C apps/desktop tauri dev
```

**In a browser**, which is quicker for UI work. Stop the demo's daemon first, because a vault can have only
one:

```bash
./target/debug/shards --config /tmp/shards-demo/config.toml daemon stop
cargo run -p shards-host --bin shards-host -- --config /tmp/shards-demo/config.toml   # port 7878
pnpm -C apps/desktop dev                      # in a second terminal: http://localhost:5173
```

The development host accepts only local connections. Vite adds the access token for you.

**As an app bundle**, on macOS:

```bash
pnpm -C apps/desktop tauri build --debug --bundles app
SHARDS_CONFIG_PATH=/tmp/shards-demo/config.toml \
  ./target/debug/bundle/macos/Shards.app/Contents/MacOS/shards-desktop
```

The [desktop README](../apps/desktop/README.md) covers UI checks and where things live.

## Testing against `indexed`

Tests use a stand-in for `indexed`. To test the real one:

```bash
SHARDS_INDEXED_BIN=/path/to/indexed cargo test --test indexed_conformance -- --nocapture
```

Without a binary the test prints `skipped`. The **Weekly** workflow runs it; you can also start it by hand.
`scripts/record-indexed-envelope.sh` records a new fixture.

## Releases

See [Releases](releases.md).
