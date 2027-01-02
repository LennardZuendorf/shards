---
name: tauri-react
description: Use when implementing or reviewing Shards desktop React 19 components, Tauri 2 IPC, or desktop interactions and performance.
license: MIT
---

# Shards desktop React and Tauri

Adapted from [Tauri Frontend](https://github.com/fxckcode/tauri-skills/blob/main/skills/tauri-frontend/SKILL.md). The React guidance follows [React's documentation](https://react.dev/learn/you-might-not-need-an-effect) and [Vercel's React Best Practices](https://github.com/vercel-labs/agent-skills/tree/main/skills/react-best-practices).

## Tauri and data

- Check `apps/desktop/package.json` and the installed types. Vite builds static assets for the Tauri 2 WebView. Use the [Tauri Vite guide](https://v2.tauri.app/start/frontend/vite/) when changing the build.
- Route vault operations through `src/lib/transport.ts` and the typed host APIs. Rust owns validation and domain rules. Keep Tauri capabilities limited to the commands and platforms that need them.
- Model pending, failure and stale data at the UI boundary. Preserve drafts while a write is pending, and clear only the submitted snapshot after success.
- Register listeners in an effect or the existing shared transport. Release the handle even if unmount happens before registration resolves. See the [Tauri listener lifecycle](https://v2.tauri.app/develop/calling-frontend/).
- Verify the production build and browser fixture transport. Use the native WebView when behavior depends on IPC, window chrome, a system setting or a native keyboard shortcut.

## React and components

- Derive values during render, handle user actions in event handlers, and reserve effects for external synchronization. Keep keyed draft state with its route or entity, and subscribe to external state at the consumer.
- Use `src/components/ui` for shadcn/Base UI wrappers, `src/components/shared` for repeated product UI, and feature components for domain actions. Compose through Base UI's `render` prop and preserve supplied refs and event handlers.
- Run the pinned shadcn CLI from `apps/desktop`. Inspect registry source, dependencies and the diff before copying anything. Keep the existing design tokens and theme.
- Use Animate UI through the shared wrappers. Test keyboard interaction, focus return, light and dark themes, and reduced motion. Leave list measurements and drag/resize geometry under their existing owners.
- Run the desktop lint, tests, build and Chromium checks in `apps/desktop/README.md`. Check lazy route chunks before adding a dependency to the root shell.
