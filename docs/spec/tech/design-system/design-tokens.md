---
type: tech
applies: "apps/desktop/src/**"
updated: 2026-12-09
---

# Design tokens

Values are the raw `--sh-*` custom properties in `apps/desktop/src/styles/flint.css`. One palette,
two modes (dark is the default). No stone variants exist.

| Role | Dark | Light |
|---|---|---|
| frame | `#0F0E0D` | `#F6F4F0` |
| tray | `#131211` | `#FAF8F5` |
| card | `#171614` | `#FFFFFF` |
| raise | `#1F1D1B` | `#EFECE6` |
| sheet | `#1F1D1B` | `#FFFFFF` |
| line | `#2C2A27` | `#E2DED7` |
| line-strong | `#3A3733` | `#D3CEC5` |
| input | `#76716A` | `#86817A` |
| fg | `#ECE9E3` | `#151413` |
| muted | `#9D988F` | `#6B665E` |
| carnelian | `#E8622C` | `#B4471A` |
| carnelian-bg | transparent | transparent |
| danger | = carnelian | = carnelian |
| shadow-* | none, or `0 0 0 1px var(--sh-line)` | same |

Semantic aliases resolve only to neutrals or carnelian: `--status-awaiting` and `--warning` are
carnelian and `--due-overdue` resolves to the foreground (chalk), not carnelian; priorities, success, info and identity surfaces are neutrals. Default agent glyphs use identity colours. `--color-carnelian`
is exposed in the Tailwind theme. The `--sh-*` to shadcn mapping stays in `flint.css`.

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
