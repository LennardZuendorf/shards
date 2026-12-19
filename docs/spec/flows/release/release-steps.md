---
type: flow
updated: 2026-12-19
---

# Release: the operator steps, in order

`docs/releases.md` is the reference; if the two disagree it wins and this note is out of date.

## 1. Prepare the version — a pull request, not a tag

```bash
node scripts/release/version.mjs prepare 0.7.0
```

It rewrites every manifest. Open it as `chore(release): prepare 0.7.0`; it touches manifests and
docs only, so its own CI is the whole gate. Nothing is tagged, published or announced here.
`preflight` refuses a tag whose tree carries a different version, so a tag cut before this merges
can never publish — it fails before a single artifact is built.

## 2. Merge it, then tag exactly that version

```bash
git switch main && git pull --ff-only
git tag -a v0.7.0 -m "Shards 0.7.0"
git push origin v0.7.0      # the tag is the release trigger; merging is not
```

## 3. Watch the Release run, in this order

| Job | What it proves |
|---|---|
| `preflight` | the tag agrees with the tree, and the commit is reachable from `main` |
| `quality` | the tagged SHA passes the same gate a pull request does |
| `build` | every target built once, and the candidate survived the single-build daemon rehearsal |
| `server` | the server handoff, when that variant is enabled |
| `assemble` | one manifest over digests recorded from the bytes, not from a rerun |
| `brew` | the rendered tap files pass `brew style`, the smoke install works, and the candidate upgrades a verified previous release |
| `publish` | promotion: the draft is completed from the verified bytes (or adopted/verified when it already exists), then flipped |
| `notify-tap` | the tap was told; the job succeeds without waiting for the tap to merge |
| `verdict` | fails the run when `preflight`, `quality`, `build`, `assemble`, `brew` or `publish` did not succeed |

The release page is created **as a draft**, and only the last publish step flips it
(`gh release edit <tag> --draft=false`). A run that dies before the flip leaves a draft with no
assets: invisible on the releases page, looking like nothing happened. Check
`gh release view v0.7.0 --json isDraft`.

## 4. Verify from outside the pipeline

A green run is not a shipped release. All of these, not one:

```bash
gh release view v0.7.0 --json isDraft,assets     # isDraft: false, expected asset count
brew update && brew install LennardZuendorf/tap/shards-cli
shards --version                                  # prints 0.7.0
sha256sum shards-cli-0.7.0-<target>.tar.gz        # equals the tap's sha256 for that target
```

The tap is told at the tag and merges on its own schedule (over half an hour has been normal). Do
not hold the run open: install as above; if it still serves the old version, re-run `notify-tap`.
