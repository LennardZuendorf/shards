# Desktop UI audit fixes

Status: approved 2026-12-24. Audited at `e3356fd` (v0.7.0 line), 2026-12-24.

## Context

**Serves:** the [desktop app contract](../../spec/features/desktop-app/product.md) (R14, R25, R27,
R28, R48) and the [design system](../../spec/tech/design-system/README.md).

**Constrained-by:** [layout](../../spec/tech/design-system/design-layout.md),
[empty states](../../spec/tech/design-system/design-empty-states.md),
[interaction conventions](../../spec/tech/design-system/design-interaction-conventions.md),
[R22 read-only notes](../../spec/features/desktop-app/product.md) and `AGENTS.md` (language
boundaries, Tauri 2, `Host::call` only).

## Intent

Evidence and repro steps for each finding are in the private audit report:
<https://claude.ai/artifact/UKWS4iUdni4v3qA3X7WUun>. The plan carries each instance into its task.

Fix all 15 findings of the desktop UI audit, so that the app never loses typed text by surprise,
behaves as a keyboard and desktop app should, and shows readable loading, empty and error states.

## Goals

- All 15 findings fixed, each with a test that fails before the fix where the test tools can see it.
- The spec updated before the code wherever behaviour or design rules change.
- Before and after screenshots for every visible change.
- `pnpm -C apps/desktop build`, `lint`, `test`, `a11y` and `cargo test -p shards-host` pass, or
  failures are reported as they are.

## Non-goals

- No illustrations in empty or error states. The line drawings from 0.4.0 and 0.4.1 stay removed
  (owner decision, 2026-12-24). The small status icons that exist today stay.
- No note creation or editing in the app (R22).
- No redesign, no new views, no Tauri 3, no core, CLI or MCP verb changes.
- No release, pull request or push to `main`.

## Constraints

- `AGENTS.md`: spec work goes through the `spec` skill; React and TypeScript in the frontend, Rust
  in the shell; UI reaches the core only through `Host::call`.
- Only Linux (Tauri under Xvfb) and Chromium can be tested. macOS and Windows behaviour is
  reported as unverified.
- A throwaway vault only.

## Approaches

1. **Batches by theme, data loss first (chosen).** Five batches, each a few small commits with its
   spec change first. The worst bugs land early and each batch can be reviewed or dropped alone.
2. **Strict finding order, 1 to 15.** Easy to track, but touches the shared dialog and header
   files several times.
3. **By screen.** Screenshots group neatly, but most findings live in shared components.

For empty states: keep them without drawings (chosen), or design new simpler drawings. New
drawings would need their own design round, and the owner asked to keep them out.

## Batches

Paths are under `apps/desktop/src` unless noted.

### A. Data loss and input

| # | Behaviour after the fix | Where |
|---|---|---|
| 1 | In the scratch conflict dialog the focused default is "Keep editing", so Enter and Escape keep the draft. "Discard & reload" and "Overwrite anyway" are separate, explicit buttons. | `components/scratch/ScratchViewer.tsx` |
| 3 | While a modal is open, no hotkey outside that modal fires. Enforced once, in the hotkey layer. | `lib/hotkeys.ts` |
| 4 | Closing any dialog, sheet or the palette returns focus to the element that had it. Enforced in the shared primitives. | `components/ui/{dialog,alert-dialog,sheet}.tsx`, `app/DetailPane.tsx` |
| 11 | Ctrl/Cmd+B does nothing while typing, and is listed in the shortcut sheet. | `components/ui/sidebar.tsx` |

### B. Visible breakage

| # | Behaviour after the fix | Where |
|---|---|---|
| 2 | Sidebar counts never overlap. Keep the rolling number and measure layout size, not the transformed box; if that does not hold, use a plain number. | `components/animate-ui/primitives/texts/sliding-number.tsx` |
| 6 | No white blocks in light mode: the sticky search strip and table header and group rows use the surface they sit on. | `views/tasks/SearchView.tsx`, `components/task/table/` |
| 10 | At 390px and 720px no header action is clipped or overlaps, titles and table group names stay readable, and actions that do not fit move to a second row or a menu. | `app/AppShell.tsx`, `views/agents/AgentsView.tsx`, `components/note/NoteFileReader.tsx`, `components/task/table/` |

### C. Loading and error states (brings the app in line with R28)

| # | Behaviour after the fix | Where |
|---|---|---|
| 7 | Skeletons are visible in both themes (at least as strong as today's dark mode, and visibly stronger in light). No zero counts, "Unknown" or "Nobody yet" while data is loading. | `components/ui/skeleton.tsx`, Memories, Notes, Agents, Settings views |
| 8 | Every read failure shows the message and "Retry". With cached data, the data stays and the error is an inline banner. A failed read is never shown as "not found". "Turned off" states link to Settings; filtered-to-nothing states offer "Clear". | Agents, Notes, Memories, Scratch, Project views; `components/memory/MemoryDetail.tsx`; `components/agent/hooks.ts` |

### D. Accessibility

| # | Behaviour after the fix | Where |
|---|---|---|
| 9 | Text meets 4.5:1 (search timestamps and highlight, scratch and harness captions, placeholders); every button has a name; the shortcut sheet scrolls by keyboard; the assign menu's hidden-focus report is checked by hand. The audit suite covers these states. | `views/tasks/SearchView.tsx`, `components/scratch/`, memory detail and add dialogs, `apps/desktop/a11y/run.mjs` |
| 14 | With reduced motion there is no smooth scrolling and no repeating animation. | `views/settings/SettingsView.tsx`, `views/tasks/UpcomingView.tsx`, `index.css` |

### E. Desktop behaviour, palette and polish

| # | Behaviour after the fix |
|---|---|
| 5 | The Tauri window zooms with Ctrl/Cmd plus, minus and 0 (`zoomHotkeysEnabled` and the matching capability). Minimum window width stays 760px and the spec records it. |
| 12 | Cmd/Ctrl+, opens Settings and Cmd/Ctrl+N opens quick add (desktop only). The browser context menu is suppressed except on text fields and selected text. No focus ring around the whole main pane. The native window follows the in-app theme. No traffic-light padding in full screen. The "reveal" label names the platform's file manager. Closing the window or quitting while there is unsaved text asks before discarding it; otherwise close and quit behave as today. |
| 13 | The palette meets R14: new task, new memory, open settings, recall playground; tasks, notes and memories by title; on a selected task: complete, priority, due, assign (the existing "Hand off to" results), move, duplicate, delete. An "assign" key exists in task lists (R27) and is listed in the shortcut sheet. It reuses existing task actions, dialogs and pickers. |
| 15 | A missing project shows "Project not found" with one way back, not the raw id. Headers do not repeat the empty-state sentence. No text below 12px on task and agent surfaces. Row shadows, monospace subtitles and coloured agent tile borders follow the design docs. All search entry points are called "Search". The two console errors are gone. |

## Spec changes

Through the `spec` skill, before the matching code, each with `updated:` bumped and
`vibe-spec validate` clean:

- R14: remove "new note", which contradicts the read-only notes browser (R22), and "delegate",
  which R48 replaced with assignment (no claiming or launching from the palette).
- R25: undo toasts last seven seconds, as built (the spec says six).
- Desktop product: minimum window width, the unsaved-text prompt, native menu and shortcut rules.
- Design docs that no longer match the app, updated to the app: the "More below" control instead
  of a bare chevron; done circle and selection colours; toasts (undo toasts, 7s and 10s);
  confirmation buttons may use carnelian; stale colour swatch and four-stone text.
- Design docs for the search name.

## Testing

Unit tests (vitest) for hotkey suppression, focus return, dialog default button, loading and error
branches and palette entries. Browser checks at 1280, 900, 720 and 390px in both themes, and the
a11y suite with the new states. A Tauri window pass on Linux for zoom, menus, close and theme.

## Left to the builder

Commit split inside a batch, component structure, exact colour tokens that meet the ratios, and the
layout of crowded headers.
