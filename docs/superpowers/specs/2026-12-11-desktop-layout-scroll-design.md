# Desktop layout and scroll design

## Context

**Serves:** The approved [refinement proposal](../plans/2026-12-11-shards-refinement.md), sections 1 and 2: consistent responsive page controls and a clear indication of content below.

**Constrained-by:** [Shared layout](../../spec/tech/design-system/design-layout.md) and [design system](../../spec/tech/design-system/README.md). Preserve the task-detail plain scroll edge and down chevron. Palette changes are outside this slice.

## Approach

Use the existing page header and width conventions across routes, adapting the content width to the view. Keep primary controls labeled as space narrows and move secondary actions to overflow. A single shared scroll-cue behavior extends task detail to other independently scrolling panes. A scrollbar or fade alone is less explicit; a fade can obscure content.

## Design

- Use 16 px narrow and 32 px wider header gutters. Keep task lists and Agents in a centered reading column, provide room for boards and tables, and compact split-workspace headers. Long titles remain readable. Each page has one primary heading and predictable title, toolbar, and content spacing.
- Put view-specific controls consistently across the routes listed in the proposal. Keep Search consistent between toolbar and sidebar, and distinguish the command menu by name and shortcut. At narrow widths expose Notes folders and tags in a popover or sheet, preserve the active selection, name Memories sorting and expose its selected tab, and keep Settings sections reachable. Make state-specific next actions and creation placement predictable.
- Each qualifying scroll pane owns a visible **More below ↓** button on a plain edge while meaningful content remains below. It advances only that pane by roughly one viewport. Hide it when content fits or the end is reached; restore it when scrolling upward. Do not cover the last control or create a false scroll range. Respect reduced motion and retain focus or move it to the scroller when the button disappears.
- Preserve drafts, applied filters, scroll position, and selection through resizing and navigation. Use existing theme colors and controls; do not introduce a palette change.

## Verification

Check content and empty, filtered-empty, loading, error, and disabled states. Inspect 1280, 900, 720, and 390 px widths, long titles, resized panes, active filter labels, shortcuts, focus return, and overlaps. Exercise short and long content, rounding boundaries, delayed or growing content, expansion, resize, docked and overlay details, keyboard activation, reduced motion, and both themes. Confirm each cue operates its own pane and leaves all content reachable.
