---
type: concept
updated: 2026-12-10
---

# product: Requirements (3/3)

8. **R8 Multiplayer** *(Later)*. Teams SHALL share workspaces with verified human and agent
   members. A workspace has roles, invites, shared projects, comments and @mentions,
   notifications, an activity feed and presence. Agents never cost a seat.
9. **R9 Desktop app.** Shards SHALL ship a keyboard-first desktop app, macOS first, with Inbox,
   Today, Upcoming, Projects (list and board), Labels, Search, Agents, Memories, Scratchpads and
   Notes; a command palette, quick add, a detail pane, light and dark themes. Changes from any
   writer appear within 1 s with no reload; destructive actions are undoable in the session.
10. **R10 Surface parity.** The UI, CLI and local stdio MCP SHALL use the same daemon for vault work.
    Human CLI output and `--json` SHALL reflect the same committed state. MCP keeps its tool profiles;
    UI-only tools stay private to the UI, and R3 governs local agent memory removal. CLI startup and
    first use with a cold daemon have separate [budgets](../../tech/architecture/tech-performance-budgets.md).
11. **R11 Spaces and sandbox (carried over).** The five spaces SHALL stay configuration, not
    layout. An existing vault is exposed as it is. A foreign file changes only on explicit adopt.
    Shards confines record access to the configured, enabled space roots, including any external roots.
12. **R12 One name, safe upgrade.** Everything the user sees SHALL say Shards: `shards`,
    `shards-daemon`, `shards-mcp`, `shards_*`, `SHARDS_*`, `~/.shards`. For one release, `MESH_*` and `~/.mesh` are
    read when the Shards equivalent is absent. Tool names get no aliases.

13. **R13 Private remote MCP.** Enrolled clients SHALL reach a private MCP server with separate
    actors and per-space permissions. The server forwards to one local vault without syncing
    its content to the cloud. The first deployment targets Vercel with built-in Tailscale
    support and no public MCP route or cloud UI. Local authorization is authoritative.
    *Test:* private reachability, rejected public access, permission isolation and live local
    file parity pass; unverified platform support blocks this deployment.

Parent: [Section index](README.md).
