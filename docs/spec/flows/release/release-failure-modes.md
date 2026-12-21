---
type: flow
updated: 2026-12-19
---

# Release: failure modes that have already happened

| Symptom | Real cause | Action |
|---|---|---|
| Run "completed", release page absent | a job was **cancelled** on runner capacity; `cancelled` is not `failure`, so downstream reads `skipped` | rerun the cancelled jobs; the `verdict` job now fails such a run and names them |
| Release page present, `isDraft: true`, no assets | the run died before the flip | rerun the publish job; delete a mismatched draft asset first (`gh release delete-asset <tag> <file> --yes`) |
| `unrecognized release archive name` | a hand-written target list that predates the newest target | derive from `config.TARGETS` |
| `brew style` fails in the `brew` job | generated tap files break `Cask/StanzaOrder` or `Layout` | fix the template, never the tap |
| tap render: `missing cli/<target> artifact` | the manifest has no URL for a Linux arch | strict on purpose for published taps |
| tap PR red: `install: abandoned` | the tap's shared verify gate cannot install the package | one gate blocking every release in the tap — diagnose at the tap |
| `notify-tap` red: `HOMEBREW_TAP_TOKEN is not set` | the repository secret is missing (it is passed to the tap's `notify.yml` as `token`) | add the secret, rerun `notify-tap`: it re-sends and never rebuilds |

## Rules that are not negotiable

- **Never move or re-cut a published tag.** If a tag published nothing at all, reclaim the number:
  delete the empty release *and* its tag, prepare that version, tag the new commit. Never move a
  public tag to a different tree.
- **Never publish from a rebuild.** The publisher uploads the bytes the candidate verified.
- **Notes state only what that version adds.** Use
  `gh api -X POST repos/<owner>/<repo>/releases/generate-notes -f tag_name=v<new> -f previous_tag_name=v<prev>`
  for the true set; anything in the previous release is not a change.

## Known open questions

- The tap's `install: abandoned` verify failure blocks **every** package in the shared tap at once.
  A release can be complete and still not reach a user.
- The upgrade gate wants per-target receipts (compatible-or-bootstrap, two refusals, three skew
  categories). A predecessor that shipped no daemon makes "compatible" impossible, which is why the
  build instead proves the candidate against itself in one run.
