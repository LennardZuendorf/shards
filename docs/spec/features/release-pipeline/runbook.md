---
type: feature-runbook
feature: release-pipeline
sibling: plan.md
parent: ../../flows/delivery/README.md
updated: 2026-12-18
---

# Releasing Shards: the operator runbook

`docs/releases.md` is the reference. This is the checklist an operator follows, in order, with the
failure modes that have each cost a real release. If the two disagree, `docs/releases.md` wins and
this file is out of date.

## 1. Prepare the version — a pull request, not a tag

```bash
node scripts/release/version.mjs prepare 0.7.0
```

It rewrites every manifest. Open the PR as `chore(release): prepare 0.7.0`; it touches manifests and
docs only, so its own CI is the whole gate. **Nothing is tagged, published or announced here.**

Why a PR: the pipeline refuses a tag whose tree carries a different version, so a tag cut before
this merges can never publish. It fails in `preflight`, before a single artifact is built.

## 2. Merge it, then tag exactly that version

```bash
git switch main && git pull --ff-only
git tag -a v0.7.0 -m "Shards 0.7.0"
git push origin v0.7.0      # the tag is the release trigger; merging is not
```

## 3. Watch the Release run for five things, in this order

| Stage | What it proves |
|---|---|
| `preflight` | the tag agrees with the tree, and the commit is reachable from `main` |
| `build` | every target built once, and the candidate survived the single-build daemon rehearsal |
| `assemble` | one manifest over digests that were recorded from the bytes, not from a rerun |
| `brew` | the rendered tap files pass `brew style`, and the smoke install works |
| `publish` | upgrade proof, then the draft flip after the **complete** asset set is attached |

The release page is created **as a draft** and only `flipDraft()` publishes it. A run that dies
before the flip leaves a draft with no assets: it is invisible on the releases page and looks like
nothing happened. Check `gh release view v0.7.0 --json isDraft`.

## 4. Verify from outside the pipeline

A green run is not a shipped release. All three, not one:

```bash
gh release view v0.7.0 --json isDraft,assets        # isDraft: false, expected asset count
brew update && brew install LennardZuendorf/tap/shards-cli
shards --version                                     # prints 0.7.0
sha256sum shards-cli-0.7.0-<target>.tar.gz           # equals the tap's sha256 for that target
```

## 5. The tap is a pull request, not a push

The publish step does **not** write to the tap. It dispatches `repository_dispatch` to
`LennardZuendorf/homebrew-tap`, whose reconciler renders `Formula/shards-cli.rb` and
`Casks/shards.rb` from the published manifest and opens `publish/shards` against a main that accepts
only pull requests. A release therefore ends with **a tap PR to squash**, and the publish step polls
the tap's cask for the version, failing with a sentence rather than going green on an accepted
dispatch.

## Failure modes that have already happened

| Symptom | Real cause | Action |
|---|---|---|
| Run "completed", release page absent | a job was **cancelled** on runner capacity; `cancelled` is not `failure`, so downstream reads `skipped` | rerun the cancelled jobs; the `verdict` job now fails such a run and names them |
| Release page present, `isDraft: true`, no assets | the run died before the flip | rerun the publish job; delete a mismatched draft asset first (`gh release delete-asset <tag> <file> --yes`) |
| `unrecognized release archive name` | a hand-written target list that predates the newest target | derive from `config.TARGETS` |
| `brew style` fails in the `brew` job | generated tap files break `Cask/StanzaOrder` or `Layout` | fix the template, never the tap |
| tap render: `missing cli/<target> artifact` | the manifest has no URL for a Linux arch | strict on purpose for published taps |
| tap PR red: `install: abandoned` | the tap's shared verify gate cannot install the package | one gate blocking every release in the tap — diagnose at the tap |
| `HOMEBREW_TAP_TOKEN is not set` | repository secret missing (it is passed into `publish.yml` as the `tap-token` input) | add the secret; the step fails loudly on purpose |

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
