---
type: tech
applies: "**"
updated: 2026-12-26
---

# design: Typography

## Typography

Geist serves words: headings, controls, task titles and body copy at weights 400 and 500. Geist
Mono serves data, the things the CLI would print: ids, dates, counts, paths, commands. Page titles
are 40px at weight 500 with -4% tracking, detail titles 24px with -3%, rows 15px, UI 14px, section
labels 13px and metadata mono 12px. Section labels are sentence case, not uppercase. The wordmark
is "shards" in lowercase Geist 500 with -5% tracking.

Fonts are bundled as woff2 with the OFL licence; opening the app offline makes no font request.
The app retains fallback fonts. Text has a 12px minimum. Metadata can wrap or move to the detail
view when space is limited. A truncated title keeps an accessible full label.

Parent: [Section index](README.md).
