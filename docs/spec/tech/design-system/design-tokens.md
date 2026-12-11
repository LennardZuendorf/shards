---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-11
---

# Design tokens

The canonical colour values and semantic aliases for both modes live in
`apps/desktop/src/styles/flint.css`; do not duplicate them here. Dark is the default, with no
palette preferences. Warm neutral frame, sidebar, card and detail roles are visually distinct.
Active navigation and tabs use muted cool slate-blue; active and selected task surfaces use a
background-aligned warm neutral distinct from hover. Overdue, needs-input and danger use
carnelian independently of selection; completion uses muted green. Status text and icons accompany colour. The `--sh-*` to shadcn mapping stays
in `flint.css`.

```yaml
typography:
  display: {fontFamily: "Geist", fontSize: 44px, fontWeight: 500, letterSpacing: -4%}
  title: {fontFamily: "Geist", fontSize: 26px, fontWeight: 500, letterSpacing: -3%}
  row: {fontFamily: "Geist", fontSize: 15px, fontWeight: 400}
  ui: {fontFamily: "Geist", fontSize: 14px, fontWeight: 400}
  mono: {fontFamily: "Geist Mono", fontSize: 12px}
rounded: {avatar: 6px, chip-square: 6px, nav: 10px, row: 14px, panel: 22px, card: 28px, control: pill, chip: pill, person: 9999px}
spacing: {steps: "4 8 12 16 24 32 48", row: 48px, row-compact: 36px, sidebar: 224px, detail: 372px, focus: 620px, palette: 620px}
motion: {hover: 120ms ease-out, sheet: 200ms, reduced: none}
```

Task-surface values are CSS tokens in `flint.css` (`--task-row-h`, `--task-row-h-compact`,
`--task-gutter`, `--task-row-inset`, `--task-cell-px`, `--task-head-h`, `--task-gh1-h`,
`--task-gh2-h`, `--task-query-h`, `--task-popover-pad`); [layout](design-layout.md) lists them.

Parent: [Design system](README.md).
