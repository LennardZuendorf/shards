# Configuring Shards

What `shards init` writes, what each key does, and how to attach Shards to a vault you
already have. Back to the [README](../README.md).

---

## Attaching Shards to a vault you already have

Point `init` at the folder; `--obsidian` makes its Markdown the notes space instead of nesting a
new `notes/` directory inside it:

```bash
shards init --path ~/my-vault --obsidian
shards task new "Day 1" --quiet
```

This **creates `tasks/` inside the existing folder and moves nothing**. Shards does not touch
existing Markdown on its own, so it keeps its path and bytes — but that also means every lens
hides it: without a shards id there is nothing to match. `shards note list --foreign` is how you
see those files (id `null`, title from the first `# H1`, else the filename), and
`shards note adopt <file>` mints an id in place — that write adds frontmatter, and the file is a
shards note from then on. The other spaces (`tasks/`, `memories/`, `scratch/`, `assets/`) are
created lazily on first write.

If you would rather not run `init` first, `shards config set core.vault_path ~/my-vault` seeds the
config on its own: either order works in 0.2.0 and later. Do not run `init` afterwards, though — it refuses
an existing config (exit 2). This path keeps the default layout, where a `notes/` directory inside
the vault is the notes space, which is not what an Obsidian-style vault wants; use
`init --path ~/my-vault --obsidian` for that. On 0.1.0 the reverse order applies: `config set`
needs an existing config, so run `init --path …` first.

Then:

```bash
shards note new "hello" --body "first note" --type note
shards task new "do something" --body "details" --priority high
shards memory new "operator prefers terse output" --kind preference --importance 4 --body "Terse. No prose."
shards task list
shards search "something"
```

---

## Config

Config lives at `~/.shards/config.toml`. A missing config exits 2 with a three-line message naming
the resolved path and the required key. The one exception is `shards config set`: with no file it
seeds the default config `init` starts from and then applies the key, so one setting never needs
an `init` first (`init` stays the verb that creates and attaches a vault). A committed reference
copy — every key `src/config.rs` reads, documented — is
[`config.example.toml`](../config.example.toml); `config.toml` itself is gitignored, since it names a
real vault path and identity.

```toml
[core]
vault_path = "~/shards-vault"   # required; ~-expanded then canonicalised at load
agent      = "my-agent"       # optional; the default owner/claimer identity

[spaces]                      # entirely optional; every key optional
notes    = "notes"            # relative path | absolute path | "." | false
tasks    = "tasks"
memories = "memories"
scratch  = "scratch"
assets   = "assets"

[search]
collection = "my-vault"       # optional; unset ⇒ `indexed` is never invoked
hybrid     = true             # dense-vector recall via indexed; default true
# threshold = 0.65            # deliberately unset; applies only when written
engine     = "auto"           # auto | indexed | builtin | substring
spaces     = ["notes", "tasks", "memories", "assets"]   # the default search corpus

[tasks]
collections = ["my-agent", "peer"]   # roster of valid --owner values; [] = open roster
strict      = false                  # default for `task claim --strict`
```

**`[[members]]` (desktop app only).** Optional rows that describe who appears in the app's
roster. The CLI and MCP core ignore the table; only `shards-host` (`host_members`) reads it.

| Key | Meaning |
|---|---|
| `id` | the identity, as written in `owner` / `claimed_by` (required; duplicates keep the first row) |
| `kind` | `human` or `agent` (guessed from the id when omitted) |
| `name` | display name (defaults to the id) |
| `color` | display colour hint |
| `avatar` | a PNG path: relative to the config file's folder, then to `vault_path`; absolute only inside either. Must end in `.png`, start with the PNG signature and be at most 512 KiB. |

An unusable `avatar` (missing, wrong type, too large, or resolving outside the config folder
and the vault, including through `..` or a symlink) is dropped silently: the member is still
listed, without an avatar. The host returns a valid one as a `data:image/png;base64,...` URL.

**`indexed` version floor.** Shards decodes the `indexed.search/1` payload, so it needs
`indexed >= v0.0.11`; the previous `results` shape still decodes for one release. `indexed` is
often installed in a virtualenv, which is not on `PATH` — point `SHARDS_INDEXED_BIN` at its
`bin/indexed` (`SHARDS_INDEXED_BIN=~/src/indexed/.venv/bin/indexed`). If a future `indexed`
changes the payload again, Shards answers from the built-in engine and prints
`search: indexed returned an unrecognised payload (expected indexed.search/1, indexed >= v0.0.11); using the built-in engine`
— never an empty page reported as `indexed`.

**`[spaces]` semantics**, per key, in order:

| Value | Meaning |
|---|---|
| absent | the built-in default (`notes`, `tasks`, `memories`, `scratch`, `assets` under the vault) |
| `"subdir"` | a path relative to `vault_path` |
| `"/abs/path"` | an absolute folder, `~`-expanded; added to the sandbox explicitly and listed by `shards status` |
| `"."` or `""` | the vault root itself |
| `false` | the space is **disabled** — every verb for it exits 2 with `space 'scratch' is disabled in [spaces]`, and it contributes no sandbox root and no search corpus |

Three checks run at load, all exit 2 before any I/O: two enabled spaces may not resolve to the
same directory (except that the notes space may be the vault root while the others are strict
subfolders of it); when notes *is* the vault root, every other enabled root must be a strict
descendant and is excluded from the notes walk; and a relative root may not resolve outside
`vault_path`. Type and status routing is always relative to the **space root**, never the vault
root — with `notes = "."`, `note new --type log` lands in `<vault>/logs/`.

An omitted `[spaces]` table, or any omitted key, resolves to the layout the Python-era version used —
**a pre-rewrite config behaves identically with zero edits.**

**Environment and global flags**

| Var / flag | Effect | Precedence |
|---|---|---|
| `--config PATH` | config file location | above everything |
| `SHARDS_CONFIG_PATH` | config file location, `~`-expanded, only when non-empty | above `~/.shards/config.toml` |
| `--vault PATH` | `[core].vault_path` | above `SHARDS_VAULT` |
| `SHARDS_VAULT` | `[core].vault_path` | above the file |
| `SHARDS_AGENT` | `[core].agent`, only when non-empty | above the file |
| `SHARDS_INDEXED_BIN` | the `indexed` binary to invoke, `~`-expanded; used only when it names an existing executable, e.g. `~/src/indexed/.venv/bin/indexed` for a virtualenv install | above the `PATH` lookup |
| `EDITOR` / `VISUAL` | interactive body for `note new` / `memory new` / `scratch set` | `VISUAL`, then `EDITOR` |
| `XDG_RUNTIME_DIR` | `shards watch` lock directory, else `~/.shards/run/` | — |

The daemon uses the OS account's private runtime directory for vault ownership. Set
`[core].idle_timeout_s` to change the default 300-second idle timeout. Zero keeps the
daemon running. Active work and live watch, desktop or MCP connections hold it open.

`[core].path` and `[core].tolaria_path` are permanent input aliases for `vault_path`
(precedence `vault_path` > `path` > `tolaria_path`, no warning). Unknown tables and keys are
ignored, never rejected, so a fleet mid-upgrade keeps working; a leftover `[daemon]` table is
inert. A `vault_path` that exists and is not a directory is a config error (exit 2).

`shards config show` prints the *effective* config after the environment overlay, plus every
resolved space path and the sandbox roots — the fastest way to answer "where will my write
land". `shards config set core.agent value` edits the file in place, preserving comments and key
order; when the file does not exist it writes the default `init` config first, then applies the
key.

---
