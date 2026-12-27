---
type: flow
updated: 2026-12-27
---

# plan-now: Owner actions

## Owner actions

Only the owner can do these; agents may not commit. Order follows gate 14: the 0.3.0 bump
is a precondition of the rename commit, so it comes before it.

- [ ] **By 2026-10-22:** rule on DR1–DR6 and DR8, or let the defaults apply.
- [ ] **By 2026-10-23:** approve the 0.3.0 bump (shards-rebrand/6); `shards --version` prints
  `0.3.0`.
- [ ] **By 2026-10-24:** commit the rename alone (shards-rebrand/8 procedure). Gate 14 target.
- [ ] **By 2026-10-27:** commit the landed task-model-v2 code (15), rebased on the rename.
- [ ] **By 2026-10-28:** commit the desktop-app code (16), after 15.
- [ ] **At the Now exit review (2027-01-12):** record K20 and rule on DR7.

Parent: [Section index](README.md).
