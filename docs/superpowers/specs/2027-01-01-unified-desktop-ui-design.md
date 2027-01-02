# Unified desktop UI design

Build on PR #316's Base UI migration. Shards owns the styled shadcn wrappers and shared screen components. Base UI supplies control semantics, and Animate UI adds motion to compatible controls through those wrappers. Screens compose the shared pieces and retain their own data, actions and layout decisions.

## Approaches considered

- Shared shadcn wrappers with Animate UI's Base UI adapters provide broad motion coverage and keep Shards' existing themes and component APIs. This is the chosen approach.
- Shards-authored CSS transitions work on Motion 12 and remain suitable for elements without adapters. Maintaining every overlay and control animation this way would duplicate Animate UI's work.
- Switching the component system to Coss UI would keep Base UI while adding another set of theme and component contracts. The existing base-nova wrappers already provide the foundation.

## Interaction and architecture

Use one Motion 15 version. Review each wrapper against the Animate UI adapter, retaining Shards' popup markers, dismissal order, focus return and Select positioning. Use 120 ms for control feedback and 200 ms for panels. Under reduced motion, show the final state immediately. Completion uses a restrained check with no pop. Keep drag transforms, virtual-list measurements and pane resizing immediate.

Reuse existing page, pane and action primitives across actual screens. Extract recurring markup where viewport, accessibility and state ownership agree. Preserve the existing Tauri transport and the app's local and query state ownership.

Run the existing shadcn CLI as the MCP server from the desktop package so it reads the configured Animate UI registry. Use Animate UI's package exports for primitive adapters and the registry for individual source components. Keep the upstream notice and a Tauri/React skill in the repository.

ACP chat and execution have a separate delivery path. When there is session data to render, start with shadcn AI Elements patterns over the same shared components. Bencho's handoff view is a reference for a later multi-agent surface.
