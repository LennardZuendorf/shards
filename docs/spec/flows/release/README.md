---
type: hub
updated: 2026-12-19
---

# Release

How a Shards version reaches a user: a version pull request, a tag, one build that is promoted as
its own bytes, and a Homebrew tap that merges on its own schedule. `docs/releases.md` is the
reference for every command and setting; these notes are the operator's short form, plus the
failure modes that each cost a real release.

- [The operator steps, in order](release-steps.md).
- [Failure modes that have already happened](release-failure-modes.md).
- Why the pipeline is shaped this way: [release-pipeline tech](../../features/release-pipeline/tech.md).

## Shape

`preflight` → `quality` → `build` (+`server`) → `assemble` → `brew` → `publish` → `notify-tap` →
`verdict`. The tag is the trigger, not the merge. `publish` flips the draft once the complete asset
set is attached; `notify-tap` tells the shared Homebrew tap and does not wait for it. Shards never
writes the tap.
