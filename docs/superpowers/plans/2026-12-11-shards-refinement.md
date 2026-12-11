# Shards refinement plan

Status — proposed for approval. Baseline — desktop refinement commit `8d97f2e`.
**Spec:** [Desktop app requirements](../../spec/features/desktop-app/product.md) and [shared design system](../../spec/tech/design-system/README.md). See the proposed design direction below for the requested changes.


## Outcome

Make it easier to tell where you are, what you can do, what needs attention, and whether more content is available below. Apply the same rules across the desktop. Fix task behavior that diverges from the core and retire redundant code once its live callers and tests are covered.

## Design direction

The current [color spec](../../spec/tech/design-system/design-colors.md) allows one accent and reserves it for a short list of uses. One option is a stronger neutral hierarchy and a broader role for carnelian. That adds some separation, but selection and urgent states would still compete for emphasis. The proposal is to use distinct surface tones and a small functional palette. Use a cool accent for active navigation and selections, carnelian for overdue work and things that need attention, and a quiet green for completion. Pair every meaning with a label, icon, or control state. If priority needs a stronger cue, emphasize P1 with its flag and label alongside the attention accent. Approve the change to the shared color rules before implementing the palette.

For scrolling, a scrollbar or a fade helps expose the edge, but the existing task-detail chevron is easy to miss. The proposal is a visible **More below ↓** button inside the pane that owns the scroll. It appears only when there is meaningful content below, advances that pane by roughly one viewport, and disappears at the end. Use it where a pane's lower edge is easy to mistake for the end of the content. Scrollbars, wheel, trackpad, touch, and keyboard continue to work.

## Work and acceptance checks

### 1. Shared layout and responsive controls

- [ ] Use `apps/desktop/src/components/shared/PageHeader.tsx` and `page-width.ts` as the starting point for page geometry. Standardize the inner header gutter at the existing 16 px narrow and 32 px wider values. Keep a centered reading column for task lists and Agents, room for boards and tables, and compact headers in split workspaces. Let long titles wrap or fit in the compact header. Use one primary heading and predictable spacing between title, toolbar, and content.
- [ ] Put view-specific controls in a consistent place. Apply it to Inbox, Today, Upcoming, Waiting, Completed, Project, Labels, saved views, Search, Agents, Memories and Recall, Notes, Scratchpads, and Settings. Keep the primary controls labeled as space shrinks. Use an overflow menu for secondary actions. Use the same Search action in the toolbar and sidebar and give the command menu its own distinct name and shortcut.
- [ ] Make Notes folders and tags a popover or sheet at narrow widths, with active selection visible in the list. Keep the Memories sort control named at every width, expose the selected tab programmatically, and keep Settings sections reachable on narrow windows. Cover content, empty, filtered-empty, loading, error, and disabled states. Give each empty state one prominent next action and keep creation in a predictable place in populated views.
- [ ] Compare the rendered header and toolbar at 1280, 900, 720, and 390 px. Test long project names, widened panes, active filter labels, shortcuts, and focus return. Check task rows, board cards, and toolbars for overlap. Preserve each route's draft, applied filters, scroll position, and selection behavior through resize and navigation.

### 2. Show when there is more to scroll

- [ ] Start with the overflow detection in `apps/desktop/src/components/task/TaskDetail.tsx`. Compare the scroll viewport with its content, and update after scrolling, resizing, or content changes. Use the same behavior on the main workspace and independently scrolling readers or detail panes where content can be hidden below. A pane that fits or has reached the end hides its cue. In split views, the cue advances the pane that owns it. Skip decorative fades where they obscure text or controls.
- [ ] Test short and long content, a one-pixel rounding boundary, and returning upward from the end. Exercise a growing textarea, delayed content, list expansion, a resized pane, and transitions between docked and overlay detail. Check that the cue never hides the last control or adds a false scroll range, and that keyboard activation retains focus or transfers it to the scroller when the cue disappears. Verify reduced motion and both themes.

### 3. Use color and type to show what matters

- [ ] After approval, update the design rules and tokens in the color, typography, and layout notes under `docs/spec/tech/design-system/`. Preview the palette on Today, a project board, Notes, and Settings in both modes. Use distinct frame, navigation, content, and detail tones. Give hover, selection, and keyboard focus distinguishable states. Make overdue dates and needs-input states readable even when rows wrap.
- [ ] Use the UI sans for explanatory text. Keep monospace for dates, counts, identifiers, shortcuts, and code. Check links, chips, selected and disabled controls, and task states against their actual backgrounds. Check 4.5:1 for normal text and 3:1 for essential control boundaries and focus rings. Check that all state cues also work in grayscale.

### 4. Make readiness and recurrence agree with the core

- [ ] Use the Rust core's effective blockers and readiness as the authority. Trace the existing desktop host task-read path before deciding how to deliver the derived data in one batch. Keep view scoping and Waiting semantics intact. Test an edge declared only in `blocks`, both directions together, completed or missing blockers, and tasks across different views or projects. Assert parity in list, table, filters and Waiting, and retain the existing CLI claim behavior.
- [ ] Read and display valid stored recurrence rules faithfully. Cover negative and multiple monthly days, yearly month lists, and repeat-from-completion. Keep raw rules round-trippable when the simple picker cannot express them. Verify the label and editor through task details, due chips, and Quick Add. Remove the desktop next-occurrence calculation after confirming it has no live callers.

### 5. Consolidate verified copies

- [ ] Share inline rename behavior across list, board, and table. Preserve grid keyboard handling, drag isolation, focus, selection, save on blur or Enter, and cancel on Escape. Verify each layout.
- [ ] Move legacy view option assertions to the live view-state parser and task pipeline. Verify saved views decode and round-trip older formats, then remove the duplicated test-only runtime path.
- [ ] Share note and memory CLI body and editor resolution. Share small metadata rendering helpers across notes, memories, and assets where their contracts match. Keep flags, input precedence, JSON field order, and related-item behavior covered through shipped commands. Share only the candidate distance and ranking logic in note and memory resolution. Keep adopted IDs, foreign paths, and corrupt-file recovery rules in their owning spaces.

## Final verification

- [ ] Run desktop build, lint, Vitest, and the full browser accessibility and visual suites. Add targeted scans for narrow Memories, Notes, and Settings, and a real fixture pass through Search, Quick Add, and task detail. Review light and dark screenshots for empty and populated views, normal and compact density, and mouse and keyboard states.
- [ ] Check the actual Tauri window and VoiceOver, including a short window, two resizable panes, 200% zoom, and visible keyboard focus. Use a disposable vault with long text and mixed task states.
- [ ] Run the targeted Rust integration suites through CLI and host, then workspace formatting, clippy, and tests for the affected crates. Validate the spec with `vibe-spec validate`.

Implementation follows approval of this plan and the expanded color direction. The suggested order is layout and scrolling, then palette, then task correctness and code cleanup. Readiness and recurrence can proceed independently once approved.
