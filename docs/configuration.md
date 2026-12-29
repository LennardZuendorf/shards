# Configuration

`shards init` writes a working config, and most people never need to change it. This page covers existing
vaults and the settings you are most likely to touch. [`config.example.toml`](../config.example.toml) documents every
key. Back to the [README](../README.md).

## Use a vault you already have

```bash
shards init --path ~/my-vault --obsidian
```

`--obsidian` makes the whole folder your notes space. Without it, Shards keeps notes in a `notes/` folder
inside the vault. It works for any Markdown folder, not only Obsidian.

What to expect:

- **Your files stay as they are.** You can search them immediately.
- **New folders appear as you use them:** `tasks/`, `memories/`, `scratch/` and `assets/`. Notes with a type
  also get a folder, such as `projects/` or `logs/`, at the top of the vault. If you want to keep the top
  level tidy, [move the spaces](#spaces).
- **Adoption is up to you.** `shards note list --foreign` lists files Shards did not create.
  `shards note adopt <file>` adds an ID so tasks and other notes can link to one. That edits its
  frontmatter.

`init` refuses to replace an existing config unless you pass `--force`.

## Config

The config file is `~/.shards/config.toml`. Only `vault_path` is required.

```toml
[core]
vault_path = "~/shards-vault"
agent      = "my-agent"         # who you are when nothing else says so
idle_timeout_s = 300            # how long the daemon waits before it exits; 0 means never

[search]
collection = "my-vault"         # indexed collection; leave out to use built-in search

[tasks]
collections = ["my-agent", "peer"]   # names allowed as owners; leave out to allow any
strict      = false                  # true: refuse to claim a blocked task
```

Change one setting without opening the file:

```bash
shards config set core.agent aurora
shards config show                    # settings in effect, after environment variables
```

Shards ignores keys it does not know, so an older version can read a newer config.

### Spaces

Every key in `[spaces]` is optional.

```toml
[spaces]
notes    = "."                  # the vault itself
tasks    = "work/tasks"         # a folder inside the vault
memories = "~/agent-memories"   # a folder somewhere else
scratch  = false                # off
```

Two spaces cannot share a folder. If notes use the vault itself, the other spaces must be folders inside
it.

### Search

Built-in keyword search needs no setup. To search by meaning, install
[indexed](https://github.com/LennardZuendorf/indexed) v0.0.11 or later, set `collection` and build the index:

```bash
shards config set search.collection my-vault
shards reindex
```

`reindex` covers everything under `vault_path`, not only the spaces. If `indexed` is missing, slow or fails,
Shards uses built-in search and says so. `shards search --health` shows which one would answer.

If you installed `indexed` in a virtual environment, tell Shards where it is:

```bash
export SHARDS_INDEXED_BIN=~/src/indexed/.venv/bin/indexed
```

`threshold` hides weak matches. Leave it out unless you need it: at `0.65`, matches in tags and body text
disappear.

### Agent identity

Give each agent its own name through its environment:

```bash
SHARDS_AGENT=claude-code
```

Shards uses the first name it finds: `--owner` before the command, `$SHARDS_AGENT`, `[core].me`, then
`[core].agent`. Set `me` to your own name if you also use the desktop app.

### People and agents in the desktop app

`[[members]]` controls how names appear in the app. The CLI and MCP server read only the ids: when
`[tasks].collections` is not empty, a member id is also a valid owner.

```toml
[[members]]
id     = "claude-code"          # the name used in owner and claimed_by
kind   = "agent"                # or "human"
name   = "Claude Code"
color  = "#7c3aed"
avatar = "avatars/claude.png"   # PNG, up to 512 KiB, beside the config or in the vault
```

Only `id` is required. An entry with no `id` or a repeated one is skipped, and a `kind` other than
`human` or `agent`, or a `color` that is not `#RRGGBB`, is left out. The command still runs and says
which on stderr. An avatar that cannot be used is left out without an error.

### Access from your tailnet

The daemon can accept calls from other machines on your Tailscale network. This is off by default.

```toml
[core.network]
expose = "tailnet"
actor  = "claude-code"          # the name every remote call uses
scopes = ["read"]               # add "write" to allow changes
```

Callers need the token in `core.token`, which the daemon creates on its first start with this setting. It
listens only on loopback or Tailscale addresses. Everyone with the token acts as the same `actor`, so do not
use it to tell people apart. The daemon has to be running to answer: `shards daemon start` keeps it up.

This is an HTTP interface, not an MCP server. `config.example.toml` has the details.

### Hub

`shards sync setup` writes a `[sync]` table and `shards sync unlink` removes it, so you do not edit it by
hand. See [`shards sync`](cli-reference.md#shards-sync). The hub server has its own
environment variables, listed in the [hub guide](../crates/shards-server/README.md#run).

## Environment variables

| Variable | Sets | Flag that overrides it |
|---|---|---|
| `SHARDS_CONFIG_PATH` | Which config file to use | `--config` |
| `SHARDS_VAULT` | The vault folder | `--vault` |
| `SHARDS_AGENT` | The acting agent | `--owner` |
| `SHARDS_INDEXED_BIN` | Where `indexed` is | |
| `SHARDS_CORE_IDLE_TIMEOUT` | Idle seconds before the daemon exits | |
| `SHARDS_TRASH` | `vault` deletes to `.shards/trash/` instead of the system Trash; `off` refuses deletes, except for assets | |
| `SHARDS_HUB_ADMIN_SECRET` | The hub's admin secret, for `shards sync setup` and `shards sync token` | |
| `SHARDS_SYNC_TOKEN` | This laptop's hub token, instead of the stored one | |
| `VISUAL`, `EDITOR` | The editor for notes, memories and scratch | |

The first three override the config file.
