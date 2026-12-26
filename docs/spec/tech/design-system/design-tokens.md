---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-26
---

# Design tokens

The canonical colour values and semantic aliases for both modes live in
`apps/desktop/src/styles/flint.css`; do not duplicate them here. Dark is the default, with no
palette preferences. `--sh-tone` and `--sh-on-tone` name the graphite accent by its job;
`--sh-mark-1`, `--sh-mark-accent`, `--sh-mark-2` and `--sh-mark-3` colour the mark only. The
`--sh-*` to shadcn mapping stays in `flint.css`: background and card are the panel surface, the
sidebar is the frame, primary and ring are the tone, hover is raise, the current item is selection,
popover is sheet and destructive is carnelian.

```yaml
typography:
  title: {fontFamily: "Geist", fontSize: 40px, fontWeight: 500, letterSpacing: -4%}
  head: {fontFamily: "Geist", fontSize: 24px, fontWeight: 500, letterSpacing: -3%}
  body: {fontFamily: "Geist", fontSize: 15px, fontWeight: 400}
  ui: {fontFamily: "Geist", fontSize: 14px, fontWeight: 400}
  small: {fontFamily: "Geist", fontSize: 13px, fontWeight: 400}
  mono: {fontFamily: "Geist Mono", fontSize: 12px}
rounded: {agent: 6px, nav: 10px, row: 14px, panel: 20px, control: pill, person: 9999px}
spacing: {steps: "4 8 12 16 24 32 48", nav: 32px, control: 36px, control-in-row: 30px,
          row: 48px, row-compact: 36px, gutter: 8px, sidebar: 224px, detail: 372px,
          focus: 620px, palette: 620px}
motion: {hover: 120ms ease-out, sheet: 200ms, reduced: none}
```

Task-surface values are CSS tokens in `flint.css` (`--task-row-h`, `--task-row-h-compact`,
`--task-gutter`, `--task-row-inset`, `--task-cell-px`, `--task-head-h`, `--task-gh1-h`,
`--task-gh2-h`, `--task-query-h`, `--task-popover-pad`); [layout](design-layout.md) lists them.

Parent: [Design system](README.md).
