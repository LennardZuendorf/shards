# Polish for daily use: design

## Context

- **Serves:** roadmap row 17 (app-polish): friction in daily use and first run, ahead of the
  owner using the app every day.
- **Constrained-by:** desktop-app R13 (quick add), R23 (settings and first run), R35 (copy
  "Add project"); AGENTS.md language boundary (domain logic in Rust); memory, plugin and
  install areas belong to other sessions.

**Approval:** the owner approved the recommended order on 2026-12-25, on condition of review,
and delegated open points ("decide and list").

## Intent

A new user can start without a terminal, and daily capture does not lose or misdate tasks.

## Changes

1. **Quick add keeps what you type.** Enter submits when the typed token already equals the
   highlighted suggestion; Tab still completes. Escape or an outside click keeps the draft
   (in memory, until the app quits); Cancel and a successful add clear it.
2. **"every month on 1st"** parses like "every month on the 1st".
3. **Sidebar.** Labels start collapsed, which brings Agents and Memories into view (with four
   projects at 1280×820, Scratchpads and Notes are still just below the fold). The empty
   project row reads "Add project", which fits.
4. **First run.** With no config file the desktop app shows one screen: vault folder (system
   dialog, default `~/.shards/vault`) and your name. Rust core writes the config with
   create-new semantics; the app then connects. Browser mode is unchanged.
5. **Change vault.** Settings gets "Change folder…" (desktop only). It writes
   `core.vault_path`, so the CLI and agents follow, and rebinds the app.

## Non-goals

- **Updater:** needs a signing key only the owner can create, plus release, publish and tap
  changes, and a test on a Mac. A separate change.
- Apple signing (the owner declined), memory body edit guard (memory area), the agent connect
  command (install area), everything listed as "later" in row 17.

## Approaches

- **Where setup lives.** (a) a Rust core function called by a Tauri command, (b) shipping the
  CLI's `init` as a subprocess, (c) a host tool. (c) is impossible: without a config there is
  no daemon. (b) adds process parsing. **Chosen: (a).**
- **Sidebar.** (a) collapse Labels by default, (b) move project and label lists below Library.
  (b) contradicts the layout spec and hides projects. **Chosen: (a).**

## Acceptance

Each change has a test that fails before it; `task check` is green; the running app is checked
in a browser. The Mac window itself is not verified from Linux.
