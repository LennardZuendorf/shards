# Desktop Layout and Scroll Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** Implementation planning for already approved scope.

**Goal:** Make page controls consistent and responsive, and show when qualifying panes contain more content below.

**Architecture:** Keep page geometry and toolbar conventions shared while preserving existing route state. Extract task detail's overflow detection into a reusable cue attached to each qualifying pane's own scroll viewport; keep the cue outside its scrollable content.

**Tech Stack:** React 19, TypeScript, Tailwind, Vitest, existing browser accessibility and visual scripts.

**Spec:** [Desktop layout and scroll design](../specs/2026-12-11-desktop-layout-scroll-design.md); [refinement proposal](2026-12-11-shards-refinement.md), sections 1–2.

## Global Constraints

- Use 16 px narrow and 32 px wider header gutters. Preserve theme colors and plain scroll edge; no palette change.
- Preserve drafts, applied filters, route scroll position and selection through resizing and navigation; preserve `#main`, `[data-detail-root]` and `[data-detail-scroll]` selectors.
- Keep one primary heading, readable long titles, labeled primary controls, secondary overflow actions and distinct Search and command-menu names and shortcuts.
- Each qualifying cue reads **More below ↓**, controls only its own pane, does not cover content or create a false scroll range, and respects reduced motion and focus.
- Do not commit or change the workflow cursor as part of these tasks.

## Review Focus

- Long names and active filters at 390 px remain visible and operable (Tasks 1–2).
- Loading, disabled, empty, filtered-empty and error states keep an appropriate next action (Tasks 1–2).
- Resizing, navigation, docked/overlay changes and asynchronous growth preserve state and recalculate overflow (Tasks 2–3).
- A one-pixel boundary and the end/up transition do not create a false cue or trap focus (Task 3).
- Independent panes scroll only themselves and leave the last control reachable in both themes and reduced motion (Task 3).

## Ownership and integration

- Owner 1: shared geometry, task headers, Search/Inbox and shell header. Own `PageHeader.tsx`, `page-width.ts`, `TaskView.tsx`, relevant task/search routes, and shell header files except `AppShell.tsx`. The integrator handles any remaining AppShell header edits sequentially after owner 3 finishes.
- Owner 2: `NotesView.tsx`, `NotesTree.tsx`, `MemoriesView.tsx`, `SettingsView.tsx`, related controls and their unit tests. Do not edit reader components or AppShell.
- Owner 3: `AppShell.tsx` exclusively, `TaskDetail.tsx`, `NoteFileReader.tsx`, `MemoryDetail.tsx`, `ScratchViewer.tsx`, new shared scroll-cue module and its tests. Do not edit split-view layout files. The integrator handles subsequent AppShell header edits sequentially.
- Browser checks: owner 1 owns header/toolbar checks; owner 2 owns narrow split-view checks; owner 3 owns scroll checks. Owner 3 exclusively owns `apps/desktop/a11y/flint-visual-qa.mjs`; layout owners use distinct files or tests.

### Task 1: Shared page geometry and controls

**Files:** `apps/desktop/src/components/shared/PageHeader.tsx`, `page-width.ts`, `components/task/TaskView.tsx`, relevant task/search route files and shell header files except `AppShell.tsx`; associated tests and browser header checks.

**Interfaces:** Preserve existing `PageHeader` props and `PAGE_WIDTH` exports for callers; extend only if needed. Other routes consume the shared geometry.

- [ ] Add failing checks for 16/32 px gutters, a readable long title, one h1, labeled controls at 390/720/900/1280 px, and distinct Search and command-menu names/shortcuts. Include content and relevant non-content states.
- [ ] Run the affected Vitest tests and browser checks; confirm the new assertions fail for the intended missing behavior.
- [ ] Update shared geometry and route headers/toolbars for Inbox, Today, Upcoming, Waiting, Completed, Project, Labels, saved views, Search, Agents, Recall and Scratchpads. Preserve reading width for lists/Agents and room for boards/tables. Keep creation and empty-state actions predictable; put secondary actions in overflow.
- [ ] Run `pnpm -C apps/desktop test`, `pnpm -C apps/desktop build`, and the affected browser checks; verify headings, wrapping, keyboard focus return, shortcuts and row/card/toolbar overlap at all four widths.

### Task 2: Narrow split workspaces

**Files:** `apps/desktop/src/views/notes/NotesView.tsx`, `NotesTree.tsx`, `views/memories/MemoriesView.tsx`, `views/settings/SettingsView.tsx`, their relevant components/tests and separate narrow-view browser checks.

**Interfaces:** Continue to use the shared header conventions from Task 1; keep list selection, filters, drafts and scroll state owned by their current route stores.

- [ ] Add failing tests for Notes folder/tag access and visible active selection at 390 px, named Memories sort and selected tab semantics, and reachable Settings sections. Cover populated, empty, filtered-empty, loading, error and disabled states where applicable.
- [ ] Run targeted tests and browser checks; confirm failures reflect the missing narrow behavior.
- [ ] Add Notes popover or sheet at narrow widths with focus return, retain active filters in the list, label Memories sort at every width, expose selected tab programmatically, and provide narrow Settings section navigation. Preserve existing behavior on resize and navigation.
- [ ] Run `pnpm -C apps/desktop test` and the narrow browser checks at 390/720/900/1280 px in both themes; verify state, selection, focus return and no overlaps.

### Task 3: Pane-owned scroll cues

**Files:** `apps/desktop/src/app/AppShell.tsx` at `#main`, `components/task/TaskDetail.tsx`, `components/note/NoteFileReader.tsx`, `components/memory/MemoryDetail.tsx`, `components/scratch/ScratchViewer.tsx`; create a focused shared cue module and tests; own separate browser scroll checks.

**Interfaces:** Shared behavior accepts the pane's viewport and content elements and provides a visible **More below ↓** button associated with that viewport; it updates on scroll and observed size/content changes. Preserve `#main` and `[data-detail-scroll]` as the actual viewports. No nested list-pane cues are required by default; assess them during integration and add only where a pane's lower edge can be mistaken for content end.

- [ ] Add failing tests for fitting and overflowing content, one-pixel boundary, scrolling to end and upward, delayed content, growing textarea/list, pane resize and focus transfer when the cue disappears. Include independent main and detail panes and docked/overlay transitions.
- [ ] Run the targeted tests and confirm they fail before implementation.
- [ ] Extract the existing TaskDetail overflow behavior into the shared cue; observe viewport and content, preserve the full-body threshold so the cue cannot create its own overflow, and advance only its owning viewport by approximately its height. Respect reduced motion, keyboard activation and focus; integrate main and the three independent readers.
- [ ] Update old `Scroll task details down` browser selectors to the new visible cue. Run `pnpm -C apps/desktop test`, `pnpm -C apps/desktop build`, and scroll browser checks in both themes/reduced motion; verify final controls remain reachable and `#main` route scroll memory remains intact.

### Task 4: Integration verification

**Files:** Integrated changes and existing `apps/desktop/a11y/flint-regressions.mjs`, `flint-visual-qa.mjs`, `run.mjs`; coordinate any changes after owners finish.

- [ ] Apply any remaining AppShell header edits after owner 3 finishes, then reconcile browser selectors. Inspect the actual browser at 1280, 900, 720 and 390 px, including long names, widened panes, active filter labels, shortcuts, focus return, rows/cards/toolbars and every specified state.
- [ ] Run `pnpm -C apps/desktop build`, `pnpm -C apps/desktop lint`, `pnpm -C apps/desktop test`, and the browser accessibility/visual suites using the commands defined in `apps/desktop/package.json`. Record actual results and failures.
- [ ] Check the actual Tauri window and VoiceOver, including a short window, two resizable panes, 200% zoom and visible keyboard focus. Run `vibe-spec validate`; report any unavailable environment or check rather than claiming it passed.
