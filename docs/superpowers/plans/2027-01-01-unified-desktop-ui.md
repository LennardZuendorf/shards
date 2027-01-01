# Unified Desktop UI Implementation Plan

> Use Superpowers execution guidance to implement and review each task. Steps use checkbox syntax for tracking.

**Goal** — Simplify desktop screens and give shared controls consistent motion.

**Architecture** — Keep the shadcn base-nova wrappers introduced by PR #316. Add Animate UI adapters at their import boundary and reuse shared page, pane and action components in the app.

**Tech stack** — React 19, Vite, Tailwind 4, Base UI 1.10, Animate UI 2.5.2, Motion 15, Tauri 2 and pnpm.

**Spec:** [Unified desktop UI design](../specs/2027-01-01-unified-desktop-ui-design.md).

## Global constraints

- Existing wrapper exports, keyboard semantics and host operations remain compatible.
- Use 120 ms for interaction feedback and 200 ms for panels. Follow the system preference for reduced motion.
- Use one desktop shadcn configuration and CLI. Keep user MCP credentials out of the repo.

## Tasks

- [x] Baseline PR #316 at `4c4a9026` with its frozen lockfile. Record build, test and accessibility failures for comparison.
- [x] In `apps/desktop/package.json` and the lockfile, upgrade Motion and add Animate UI. Verify build and peer resolution and isolate this dependency upgrade in a commit.
- [x] In `src/components/ui`, integrate compatible adapters and remove competing CSS animations. Share presentation across overlay and menu families. Exercise real open/close, rapid reopen, nested Escape, Select keyboard behavior and reduced motion.
- [x] Migrate repeated page/pane and action markup to shared compositions. Verify accessible labels, scroll ownership, and responsive draft focus.
- [x] Configure shadcn MCP from `apps/desktop` using the existing Animate UI registry. Add and use a repo-local Tauri/React skill. Verify MCP initialization and configured registry discovery.
- [x] Run desktop build, lint, tests and available Chromium checks. Validate the Vibe spec and Git whitespace.

## Verification

- The production build, lint and Vibe validation completed. The full unit run found four date-fixture failures also present on PR #316 and a Select failure in jsdom. The latter passed with the native fallback, alongside the final Notes and focus tests.
- Chromium verified normal and reduced motion, rapid reopening, focus return, keyboard Select and the painted Notes indicator in both themes. Axe reported zero violations. After explicitly enabling Notes tab activation on focus, all six Notes keyboard and filter-persistence scenarios passed.
- The seven real-host workflows passed. Across 20 external writes, live refresh measured 428 ms p95 against the 500 ms budget.
- The shadcn MCP handshake and project registry discovery passed. Live registry requests are restricted by the Cloud proxy.
