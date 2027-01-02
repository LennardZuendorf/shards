# Development

Build and run Shards from a checkout. Before you change anything, read [AGENTS.md](../AGENTS.md) for the
rules of the repository. Back to the [README](../README.md).

## CLI and MCP server

You need Rust 1.94+; `rustup` picks the pinned version.

```bash
cargo build -p shards -p shards-host --bins   # CLI, MCP server and daemon
cargo test -p shards                          # core tests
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

### Shards Preview on macOS

Run `task preview` from the checkout you want to test. You need macOS 13.3 or later,
Xcode Command Line Tools, rustup, Node 24, pnpm 12 and [Task](https://taskfile.dev/).
The first build compiles the desktop and its bundled CLI, MCP server and daemon.
It installs and opens **~/Applications/Shards Preview.app** with a teal play badge.
You can open it again from Finder. Your stable app and shell commands stay in place.

Choose a separate folder on first launch. Preview suggests `~/Shards Preview Vault`
and saves its settings in `~/.shards-preview/config.toml`. A vault can have only one
daemon. Keep using different folders to run both apps together. Preview ignores
inherited Shards vault and connection overrides.

To update, quit **Shards Preview** and run `task preview` again. The task verifies
the new app before replacing the old one and stops the daemon for the Preview
configuration so the next launch uses the new build. Stable Shards can stay open.

For [native chat](workspaces.md#chat-in-the-desktop-app), start Ollama, run
`ollama pull llama3.2:3b`, then use **Cmd+J → Link adapter** and select the
`ollama_acp` executable printed by the task. Linking is optional.

## Testing against `indexed`

Tests use a stand-in for `indexed`. To test the real one:

```bash
SHARDS_INDEXED_BIN=/path/to/indexed cargo test --test indexed_conformance -- --nocapture
```

Without a binary the test prints `skipped`. The **Weekly** workflow runs it; you can also start it by hand.
`scripts/record-indexed-envelope.sh` records a new fixture.

## Releases

See [Releases](releases.md).
