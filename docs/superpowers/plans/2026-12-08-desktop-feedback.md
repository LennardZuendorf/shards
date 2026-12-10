# Desktop feedback implementation plan

> **For agentic workers:** Use `superpowers:executing-plans` or `superpowers:subagent-driven-development`. Track each step with its checkbox.

**Spec:** [Desktop feature plan, units 49–54](../../spec/features/desktop-app/plan.md).

**Goal** — Implement [desktop-app/49–54](../../spec/features/desktop-app/plan.md#desktop-app49--keep-task-rows-readable-when-content-wraps). Use the existing React 19, TypeScript, Tailwind 4 and Tauri 2.12 shell, shared task components, and Vitest and Playwright harnesses.

## Global constraints

Use the existing pnpm package at `apps/desktop`. Run interactive checks against a throwaway vault. Keep query persistence, saved-view storage, project icon keys and the app's typography and focus indicators. Paths below are relative to `apps/desktop` unless noted.

## Review focus

- An overdue child can appear without its parent and with several metadata chips.
- An empty applied query can coexist with an invalid, unfinished text draft.
- Navigating between saved views must switch the heading icon and text together.
- Native traffic lights sit above the WebView and require an actual macOS check.
- Small icons must remain distinct and the empty sidebar must still allow keyboard creation.

## 1. Task title wrapping and row alignment — /49

- [x] Extend the existing Today fixture in `a11y/flint-visual-qa.mjs` with a long open parent outside Today and an overdue child. Give the child a multi-word title, tags, assignee and project. Assert an ordinary word fits on its first line, the row stays inside its container and actions never overlap text. Exercise the existing desktop/narrow, compact/comfortable, hover and keyboard matrix.
- [x] In `src/components/task/TaskRow.tsx`, give the child title the first text line. Put its parent breadcrumb beneath it in a constrained, truncatable track. Let metadata wrap below when space is tight. Keep checkbox, avatars and actions aligned with the first title line in List. Preserve existing editable title and Board card behavior.
- [x] Re-run the visual fixture with its existing center tolerances. Inspect a standalone child, a nested child and a Board card with keyboard focus.

## 2. Empty filter strip — /50

- [x] Extend `src/components/task/query-bar.test.tsx` to cover empty Today, opening Filter and editing its query, matching rows, clearing the last filter and dismissing the editor. Assert that an invalid first expression stays editable. Navigate between two label or project IDs and verify their independent applied queries and transient editing state.
- [x] Coordinate `FilterMenu.tsx` and `FilterChips.tsx` inside the shared `src/components/task/TaskView.tsx`. Scope transient editing to the current route including its parameters. Show the regular-list strip for an applied query or explicit editing. Make the query editor reachable from the existing Filter popover when empty. Keep Save view reachable for an empty query with a customized layout using the existing Save as view action in Filter. On explicit dismissal, restore focus to the trigger. Keep the editor mounted during the popover-to-editor focus handoff.
- [x] Reuse `useListQuery` for the applied value and `QueryBar.tsx` for mode, input and draft ownership. Keep saved views' direct QueryBar editor and empty-result clearing usable. Adjust tests that previously accessed the empty strip directly to enter through Filter. Exercise Inbox, Today, Upcoming, Project and Label. Run `pnpm -C apps/desktop exec vitest run src/components/task/query-bar.test.tsx src/views/tasks/saved-view-page.test.tsx` from the repository root.

## 3. Destination heading icon and text — /51

- [x] Cover a label, a project with an explicit icon, a default saved view and a saved view with a chosen shard. Include one truncated title and navigation between two instances of the same route. Compare the rendered glyph to its sidebar counterpart and inspect alignment with the visible title.
- [x] Size and align the decorative icon slot in `src/components/shared/PageHeader.tsx` relative to the heading. Prevent the icon from shrinking as the adjacent title truncates. Audit `src/views/tasks/{ProjectView,LabelView,SavedViewPage}.tsx` for conflicting fixed sizes. For saved views, use the same choice as `src/app/Sidebar.tsx` ViewRow: the selected ProjectShardIcon or the default ShardsGlyph.view.
- [x] Pin both saved-view glyph cases in `src/views/tasks/saved-view-page.test.tsx` or the existing browser fixture. Inspect narrow and wide headings at actual size.

## 4. Native title bar after sidebar collapse — /52

- [x] Reproduce in the macOS window on Scratchpads using `SHARDS_CONFIG_PATH=<demo>/config.toml pnpm -C apps/desktop tauri dev` with an explicit demo vault. Record the native frame, toggle and breadcrumb geometry before, during and after collapse. Repeat with sidebar button and keyboard shortcut.
- [x] Compare `src/app/AppShell.tsx` Header and SidebarInset, `src/app/Sidebar.tsx`, the runtime marker in `src/main.tsx`, and the CSS rule `html[data-runtime="tauri"] .titlebar-inset` in `src/index.css` to the window configuration in `src-tauri/tauri.conf.json`. Correct the verified source of overlap. The existing 76px left padding already reserves horizontal space. Check the frame origin and vertical position before changing it.
- [x] Verify native traffic lights, sidebar toggle, breadcrumb and drag region remain usable after collapse and reopen. Check browser mode on the same route. Document any native check that could not be run.

## 5. Project shard legibility — /53

- [x] After /51, render all eight paths from `src/lib/shards-icons.ts` at 14 and 16 pixels in light and dark. Compare visible path bounds. The chip outline spans about 7 of the 24 viewBox units, while whole spans roughly 15.
- [x] Adjust undersized geometry inside `PROJECT_SHARDS` so small variants have a comparable visible footprint while retaining their identifying shapes. Keep `PROJECT_ICONS` ordering and `resolveProjectIcon` stable. Inspect a default icon, a valid override and an invalid stored icon in the picker, sidebar and heading.
- [x] Run `pnpm -C apps/desktop exec vitest run src/lib/identity.test.ts` and compare the before/after raster appearance at the two actual sizes.

## 6. Empty sidebar Views section — /54

- [x] Change the empty-group case in `src/app/sidebar-views.test.tsx` to expect one New view row, an accessible Manage views control and no padded explanatory text. Exercise keyboard creation and populated/collapsed states.
- [x] Remove the empty dashed card from the saved-views section in `src/app/Sidebar.tsx`. Reuse the existing New view row. Run `pnpm -C apps/desktop exec vitest run src/app/sidebar-views.test.tsx`. Inspect the section empty and after creating its first view in desktop navigation and the narrow drawer.

## Final checks

- [x] Run `pnpm -C apps/desktop test`, `pnpm -C apps/desktop lint`, `pnpm -C apps/desktop build` and `pnpm -C apps/desktop a11y`. Inspect each check's result. Keep geometry assertions in the existing browser harness.
- [x] Check the six fixes against the original screenshots. Record which browser checks and native macOS checks ran. Update feature-plan progress for verified deliverables through the spec workflow and run `vibe-spec validate` and `git diff --check`.

## Verification record

All six units were implemented locally. The desktop suite passed 1,629 tests. Lint and the production build passed. Both Flint suites passed 37 cases each. Axe reported zero violations and the zoom pass reported zero findings.

Browser checks covered wrapped task rows, headings, filters and keyboard view creation. All eight project shards were rendered at 14 and 16 pixels in both themes. The native macOS Scratchpads check sampled live window geometry through collapse and reopen. Screen capture permission was unavailable.

## Local retest follow-ups

- [x] Leave room beneath the final Library tray at maximum navigation scroll so its outline stays visible above the account footer. Verified 8px of trailing space at 1280×520 and 720×520, including the narrow drawer.
- [x] Use a 24px icon beside the title and align the count beneath the title on labels, projects and saved views.

## December 9 local preview

- [x] #211. Make nested children and standalone subtasks identifiable in a filtered list. Verify keyboard collapse and parent navigation at desktop and drawer widths.
- [x] #212. Compare Today’s selected label with its visible rows, count, reschedule targets and stored query across Mine and Everyone. Case-insensitive label selection and deadline-only matches have regression coverage.
- [x] #213. Place layout and grouping in View, saving in Filter and scope beside the count. Verify Search access with the sidebar expanded and collapsed and check the palette in a short window. Verify the last Filter checkbox is reachable with both docked panes widened.
- [x] #214. Resize both docked panes with a pointer and keyboard. Preserve widths across reload and check draft selection and transitions to narrower layouts.
- [x] #215. Compare the solid and heavier outline marks at 16, 32 and 64 pixels on light and dark backgrounds. Select the solid mark and regenerate native resources.
- [x] #216. Colour default agent shards consistently by member identity. Check both Crew agents on light and dark surfaces across reloads, custom avatars and configured colours.
- [x] Run the desktop tests, lint, production build and browser accessibility and layout checks. Package and open the native preview. The December 9 build passed 1,631 desktop tests and 84 browser checks, with zero axe violations and zoom findings.

## Preview retest on December 9

Use a throwaway vault with a task due today, enough Upcoming days and rows to scroll, and a
standalone MEDIUM subtask with a long title, parent, labels, project and assignee. Start with
no Waiting items or scratchpads, then add one of each for the populated checks. Use both
themes and keyboard focus as well as pointer hover. [Layout](../../spec/tech/design-system/design-layout.md)
and [empty states](../../spec/tech/design-system/design-empty-states.md) define the shared behavior.

### 1. Sidebar at 180px

- [ ] In native macOS, reduce the docked sidebar to 180px with the handle. The brand and
  Search stay inside the sidebar divider and clear of the traffic lights. Search has a
  visible focus indicator and opens the palette by pointer and keyboard. Collapse and
  reopen the sidebar, then repeat at the 224px default and with a narrow drawer.
- [x] In `a11y/flint-regressions.mjs`, compare the visible Search and brand bounds with the
  sidebar edge. Use native macOS to verify clearance from the window controls.

### 2. Today with docked detail

- [ ] Open a Today task at a docked width of at least 1100px. Compare the vertical centers
  of the sidebar controls, main header controls and detail actions with the existing
  1 CSS px tolerance. Resize both docked panes and close and reopen detail. Check that the
  header controls stay reachable by pointer and keyboard and that overlay detail opens
  and closes below 1100px.
- [ ] Keep the center and control reachability checks in `a11y/flint-regressions.mjs` and
  `a11y/flint-visual-qa.mjs`. Inspect the visible native title bar with the docked pane open.

### 3. Upcoming sticky week

- [x] Scroll Upcoming until the week strip is pinned, then slowly scroll a day group
  beneath it. The group heading and its chevron move under the strip together. No stray
  chevron is visible at the left edge, and week navigation remains clickable.
- [ ] Select a visible day, then use Next week and Today. After each day jump and the end
  of scrolling, the selected day's heading is visible at or below the strip's bottom
  edge and the selected date matches the visible group. Repeat with both docked panes
  open and across a month boundary. Exercise a day jump on a narrow window too.
- [x] In `a11y/flint-visual-qa.mjs`, compare the settled day heading and sticky strip
  bounds after a jump. Inspect the left edge during actual scrolling.

### 4. Empty Waiting on me

- [ ] Open Waiting on me with no eligible items. Check for one page heading, one concise
  empty message, and one Open Agents link that reaches Agents. There is no illustration,
  sample `status:blocked` badge or empty count line. Add one eligible task and verify that
  the queue and its count appear in place of the empty body.
- [x] Cover the empty versus populated rendering in `src/views/tasks/waiting-view.test.tsx`.

### 5. MEDIUM label with a narrow task list

- [x] Open MEDIUM. Check that the heading has no decorative icon and its count starts
  at the title's left edge. Compare a second label. Open a project and saved view to
  confirm their selected icons still render.
- [ ] With both docked panes open, inspect the standalone subtask in List at comfortable
  and compact densities. Its first title line aligns with the checkbox, avatar and row
  actions. The parent breadcrumb and metadata can wrap or truncate within the row.
  Hover and Tab through the controls and confirm that they stay reachable without
  covering text. Keep the existing row geometry checks in `a11y/flint-visual-qa.mjs`.

### 6. Empty Scratchpads and shared empty states

- [ ] Open an empty Scratchpads view. It shows a concise message and one Add scratchpad
  control, with no illustration, sample `owner:-` badge, filter, Hide stale toggle or
  zero count. Open the add dialog with the button and with `n`. Create the first scratchpad
  and confirm that the filter, stale toggle and counts appear. Filter out that result and
  confirm the filter stays reachable so it can be cleared.
- [ ] In `src/views/scratch/scratch-view.test.tsx`, check the empty collection and
  no-matching-results states separately. In `src/components/shared/EmptyState.test.tsx`,
  check the compact empty content and the plain error presentation. Find every empty-state
  renderer under `src/` and inspect the resulting empty routes, including tasks, Notes,
  Memories, Recall, Agents and Scratchpads, for illustrated scenes and sample metadata.
  Check one error state's status and recovery control.

### Verification and preview

- [ ] Run `pnpm -C apps/desktop test`, `pnpm -C apps/desktop lint`,
  `pnpm -C apps/desktop build` and `pnpm -C apps/desktop a11y`. Record their results and
  the browser checks above by viewport and pane state.
- [ ] Package with `pnpm -C apps/desktop tauri build --debug --bundles app` and launch
  the executable named by `CFBundleExecutable` in the bundle’s `Contents/Info.plist` with
  `SHARDS_CONFIG_PATH` set to the demo config. Repeat all six screenshot checks in the
  running native preview. Record observed
  results and any native check that could not run before marking a case complete.
- [x] Run `vibe spec validate` and `git diff --check` after updating the verification record.

### Final local verification

All six screenshot fixes are included in the Shards Local Test bundle. The final production assets passed 42 browser interaction checks and 46 visual checks. Axe and zoom each reported zero findings. All 1,623 frontend tests passed. Lint exited successfully with the existing warnings. The spec validator and Git whitespace check passed.

On macOS, Search stayed inside the 180px sidebar and the centers of the navigation, main and docked detail actions aligned within 0.5 CSS px. Chromium verified day jumps at 1100px and 1280px, the text-only label heading, subtask wrapping, and the empty-state actions. The native bundle signature, icon and visible macOS window were verified. The unchecked manual scenarios above include additional permutations to try during local testing.

## Flat center and rounded docked panes

Follow the [shared layout contract](../../spec/tech/design-system/design-layout.md).
Use the current Today preview with a detail open as the comparison. Pick a task with enough
body text and activity to make the detail scroll in a short window.

### Shell and card edges

- [x] In `src/app/AppShell.tsx` and `src/styles/flint.css`, remove the center
  column’s card treatment so it uses the flat frame. Give the docked navigation in
  `src/app/Sidebar.tsx` and `src/components/ui/sidebar.tsx` and the docked detail in
  `src/app/DetailPane.tsx` rounded edges and subtle fills from the existing neutral palette.
  Keep the existing spacing of header controls and the navigation content.
- [x] Size the docked detail card to the shell’s vertical inset with its body as the scroll
  region. Keep the rounded bottom edge visible and the last content and controls inside it.
  Preserve the existing resize handles and responsive detail sheet.
- [x] Extend the existing shell geometry cases in `a11y/flint-regressions.mjs` and
  `a11y/flint-visual-qa.mjs`. With both panes docked, measure equal top and bottom insets
  and retain the existing 1 CSS px center tolerance for the navigation, main and detail
  header controls. Compare open, closed and resized detail and collapsed and reopened
  navigation. Confirm that at 180px sidebar width Search still fits and the resize handles
  remain reachable by pointer and keyboard.

### Short-window and native verification

- [x] At 1280×520 and a taller docked window, scroll the detail body to the bottom. Its
  lower corners and edge should stay visible. Tab to Add a comment, type a draft and confirm
  that the full field, focus outline and Send comment button are visible and usable.
  Compare the main scroll position before and after scrolling detail. Repeat after changing
  the detail width and confirm the draft still appears.
- [x] At 1100px and immediately below it, verify docked detail and then overlay detail.
  Confirm the sheet’s close and focus behavior and the sidebar drawer below 768px. Resize
  a docked pane with pointer and keyboard, reload, and confirm the chosen widths persist.
- [x] Inspect light and dark against the native macOS frame at normal and short heights.
  Look for a flat center, visible rounded bottom edges on both cards, and aligned header
  controls in the WebView. Run the existing frontend tests, lint, build and
  accessibility/browser suite, then package and open the local preview. Record observed
  results and run `vibe spec validate` and `git diff --check`.

### Shell verification results

The final browser run passed 45 interaction checks and 51 visual checks, with zero failures,
axe violations or zoom findings. All 1,623 frontend tests passed. Lint finished with warnings.
The production build, spec validation and whitespace check passed.

At 1280×520, the editable detail kept its bottom comment field, focus outline, caret and
Send comment control reachable. Scrolling detail left the center scroll position in place.
Long read-only content reached its bottom. The responsive rerun passed with docked detail
at 1100px and overlay detail at 1099px.

Native WebKit at 1100×520 and 1100×868 showed matching 8px card insets in light and dark.
Detail scrolling and focus worked at both sizes. The signed local preview opened in a
separate visible macOS window and the earlier window stayed open. Header geometry was
checked in the WebView. An isolated native window measured a 15-point gap between the
collapsed navigation toggle and the zoom button. Clearance in the composited app window
remains unverified.

## Native title strip, detail edge and footer

Follow the [shared layout contract](../../spec/tech/design-system/design-layout.md).

- [x] Remove the detail scroll gradient from `src/styles/flint.css` and its class from
  `src/components/task/TaskDetail.tsx`. Keep the scroll-region marker and behavior.
  In light and dark, inspect the bottom edge before, during and after scrolling a long
  task at 1280×520 and in the overlay. The edge stays plain and the comment field,
  focus outline and Send comment button remain reachable.
- [x] In `src/app/AppShell.tsx` and `src/index.css`, reserve a dedicated draggable strip
  above all three columns when the existing native macOS overlay marker is present.
  Start the docked cards and center column at y=40 with traffic lights at y=20. Apply the
  same top edge to the fixed navigation and through the shared `src/components/ui/sheet.tsx`
  for the portaled sidebar drawer and detail sheet. Remove the horizontal traffic-light
  indent from the main and navigation headers. Check header alignment with the sidebar
  expanded, collapsed and detail docked. Exercise the narrow drawer and detail sheet and
  confirm the ordinary inset in the browser.
- [x] Add one visible 1px separator above `SidebarFooter` in `src/app/Sidebar.tsx`.
  It spans above the combined account, settings and sync area. Check docked navigation
  and the drawer in both themes, with and without a sync status row and after scrolling
  navigation to its end. Account controls stay accessible in a short window.
- [x] Extend the existing checks in `a11y/flint-regressions.mjs` and
  `a11y/flint-visual-qa.mjs` for the native marker, browser inset, detail edge and footer.
  Run the frontend test, lint, build and accessibility scripts, package and open the
  native local preview, then record observed results with `vibe spec validate` and
  `git diff --check`.

### Verification results

The complete browser suite passed 45 interaction and 53 visual checks with zero failures.
Axe reported no violations and the zoom pass had no findings. The browser verified the
portaled narrow drawer and detail sheet and the ordinary browser inset. All eight dedicated
detail and footer cases passed. All 1,623 frontend tests and the production build passed.
Lint exited successfully with warnings.

The signed native preview opened. At window heights 520 and 868, native WebKit showed
columns starting at y=40 and an 8px bottom inset in light and dark. Detail focus and
scrolling worked at both heights.

- [ ] Verify actual window movement by dragging the strip in the running native preview.
  macOS preflight returned false for posting mouse events and for Accessibility. Tests
  verified the strip receives pointer hits and carries the Tauri drag marker. No permission
  changes were requested.

## Native toolbar and detail scroll cue

Follow the [shared layout contract](../../spec/tech/design-system/design-layout.md).

- [x] Replace the empty native strip in `src/app/AppShell.tsx` and `src/index.css` with
  a full-width, 40px-high toolbar. Place the existing sidebar toggle just after the traffic
  lights. Put Search Shards with its ⌘K shortcut and the existing Add task action on
  the right. Keep blank toolbar space draggable and buttons clickable and focusable.
  Start the fixed navigation, center and docked detail at y=48. Their 8px gap under the
  toolbar matches the outer and bottom insets. Keep the breadcrumb and contextual actions
  in the route header. Remove the duplicate global controls from the native route header
  and `src/app/Sidebar.tsx`. Keep the sidebar Search route and ordinary browser chrome.
- [x] Check the expanded, collapsed and narrow native shell for exactly one global
  toggle, Search Shards and Add task. Activate each by pointer and keyboard and confirm
  Search Shards opens the palette, Add task opens Quick Add and the sidebar Search row
  navigates to Search. Measure the 8px docked gap and matching outer and bottom insets
  in both themes. Open the narrow sidebar drawer and detail sheet and verify that the
  shared Sheet starts at the toolbar edge at y=40, with focus and dismissal working.
  Enter and leave Focus and check that its pared-down chrome,
  shortcuts and saved sidebar state still work.
- [x] In `src/components/task/TaskDetail.tsx`, show a plain down-chevron on the existing
  task scroll body while content remains below the viewport. Give it the accessible
  name “Scroll task details down” and scroll only the detail body on activation.
  Recompute on scroll, resizing and content changes. Check long and short tasks in
  docked and overlay modes, in both themes. The cue disappears at the end, reappears
  after scrolling up, and leaves the comment field, submit action and native scroll
  paths available. If activation removes the focused cue, return focus to Task content.
- [x] Extend the existing interaction and visual browser checks for both chrome layouts,
  modal keyboard behavior and the scroll cue. Run frontend tests, lint, build and the
  browser accessibility suite, then package and open the native preview. Record
  toolbar button reachability, traffic-light clearance and actual drag results or
  permission limits. Run `vibe spec validate` and `git diff --check`.

### Verification results

All 1,623 frontend tests and the production build passed. Lint finished with prior
warnings. The full browser suite passed 45 interaction checks and 54 visual checks,
with zero failures, axe violations or zoom findings. One separately run case passed
native-mode navigation and Focus behavior in Chromium. Interactive Enter and Escape
events restored focus to the launcher. An isolated synthetic Escape attempt in native
WebKit was inconclusive.

The signed Shards Toolbar Preview opened in a visible macOS window. Native WebKit
measured the toolbar from y=0 to y=40, docked content at y=48 and the bottom inset at
8px. At 720px wide the toggle began at x=84 and the toolbar controls fit. The detail
chevron scrolled the body and disappeared at the end. The previous macOS permissions
limitation still applies to physical window dragging. The browser verified the drag
surface and interactive controls.

## Flush docked navigation

Follow the [shared layout contract](../../spec/tech/design-system/design-layout.md).

- [x] In `src/app/Sidebar.tsx`, use the regular docked sidebar with a continuous square
  surface and one 1px right divider. In `src/index.css`, align its fixed surface with
  the left window edge. It runs from y=40 to the window bottom on native macOS and from
  y=0 to the bottom in the browser. Preserve the footer separator, the internal header
  alignment, and the 8px insets and rounded corners of the right detail card.
- [x] Extend the current browser geometry checks in `a11y/flint-regressions.mjs` and
  `a11y/flint-visual-qa.mjs`. Compare the sidebar edges, right divider and header
  centers with docked detail open in light and dark. Resize to 180px by pointer and
  keyboard, reload, and confirm the handle, saved width and footer controls remain usable.
  Collapse and reopen navigation, then verify the drawer appearance and focus handling
  at the existing narrow viewport. Exercise a 520px-high docked window.
- [x] Run frontend tests, lint, build and the browser suite. Package and open the
  native local preview and inspect the divider beneath the toolbar, sidebar footer and
  inset detail card. Record results with `vibe spec validate` and `git diff --check`.

### Verification results

All 1,623 frontend tests and the production build passed. Lint completed with
warnings. The full browser rerun passed 48 interaction and 56 visual checks,
with zero failures, axe violations or zoom findings. Two timing-sensitive assertions
in the initial run were updated to wait for the viewport to settle and the composer
to mount. One interim zoom scan timed out while the build assets were being replaced.

The signed Shards Local Preview opened in a visible macOS window. Native WebKit
showed the square docked sidebar and neutral divider from y=40 to the window bottom.
The right detail card ran from y=48 to 8px above the bottom, and the narrow drawer
started at y=40. Spec validation and the whitespace check passed.

## Space after flat task-group dividers

The Today Overdue divider and first task row met at the same edge. Use a
4px gap below the divider for an expanded flat group with tasks.

- [x] In `src/components/task/TaskList.tsx`, space the nonempty list after its titled
  flat group header. Keep the existing row-to-row spacing, group controls and icons.
  Nested, collapsed and empty groups retain their current layout.
- [x] In `a11y/flint-visual-qa.mjs`, compare the divider’s bottom and first task’s top
  in Today Overdue, at wide and narrow widths. Expect 4 CSS px. Check the first two
  task rows retain their current spacing, and collapse and reopen the group to confirm
  that the added gap follows the visible rows. Run focused browser checks and
  `vibe spec validate` and `git diff --check`.

### Verification results

The screenshot was interpreted as feedback on the gap under the Overdue divider.
The focused browser checks measured 0 CSS px before the change and 4 CSS px after it.
Nested groups and rows retained their existing spacing. The user approved the latest preview.
