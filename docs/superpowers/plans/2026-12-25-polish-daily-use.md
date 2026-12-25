# Polish for daily use: plan

**Spec:** `docs/superpowers/specs/2026-12-25-polish-daily-use-design.md`

plan approved: yes (owner's standing approval of 2026-12-25, conditional on review)

| Task | Work | Check |
|---|---|---|
| 1 | Quick add: Enter on a complete token, kept draft, "on 1st" | vitest: `lib/quickadd/parse.test.ts`, a QuickAdd component test |
| 2 | Sidebar: Labels collapsed by default, "Add project" copy | vitest sidebar test; screenshot at 1280×820 |
| 3 | Core: `create_first_config` (never overwrites) | `cargo test -p shards` |
| 4 | Shell commands and first-run screen | `cargo test -p shards-desktop`; vitest for the screen |
| 5 | Settings "Change folder…" | vitest; `cargo test -p shards-desktop` |
| 6 | Review, `task check`, PR | review verdict recorded; CI green |
