# Build, test and release Shards

Feature branches merge into `main` continuously. Pull requests and `main` pushes run CI.
A pushed version tag builds and tests release artifacts, publishes a GitHub release with
checksums and provenance attestations, then notifies the stable Homebrew tap. Ordinary
merges do not publish. A prerelease tag publishes downloads without changing stable Homebrew.

[v0.1.0 is published](https://github.com/LennardZuendorf/shards/releases/tag/v0.1.0).
Its native builds and Homebrew lifecycle checks passed on Apple Silicon and Intel.
The stable tap is active, and installation from the public release URLs passed on both
architectures. See [release evidence](research/release-pipeline/2026-11-02-v0.1.0.md).
The first release had no earlier version against which to test an upgrade.

**v0.2.0 is prepared and merges ahead of its tag.** The version bump, the
[v0.2.0 release notes](release-notes/v0.2.0.md) and the README first-run recipe land on `main`
first; publication still starts with the owner's tag push.

| Version | State |
|---|---|
| **v0.2.0** | Prepared; the tag is the owner's click |
| **v0.1.0** | Published 2026-11-02; current stable Homebrew tap |

**Upgrading 0.1.0 → 0.2.0 is a binary swap** — the vault format, config schema and frontmatter
keys are unchanged — but two CLI differences need a script edit: `--all` now exists (`--limit
1000` was the 0.1.0 workaround for the silent 20-row cap), and `task list --json` returns
`{"tasks": [...], "total": N}` instead of a bare array.

**Before tagging v0.2.0, three checks.** The notes state no pull-request count, so these keep
them true as more work merges:

1. Every pull request in `v0.1.0..HEAD` is named in the notes — as a change or under "Merged,
   not user-facing". Run this with the commit you are about to tag checked out; it prints
   nothing when the accounting is complete:

   ```bash
   comm -23 <(git log v0.1.0..HEAD --pretty=%s | grep -oE '#[0-9]+' | tr -d '#' | sort -u) \
            <(grep -oE '#[0-9]+' docs/release-notes/v0.2.0.md | tr -d '#' | sort -u)
   ```

2. Re-read "What you can do" against `git log --date=short v0.1.0..HEAD` on the day of the tag:
   a behaviour that merged after the notes were written is added, or carved out explicitly.
3. The tag will serve: the release PR merged ahead of it, `node scripts/release/version.mjs
   check v0.2.0` agrees with the tag name, and the tag commit is reachable from `main`.

## Variants

Candidates built from this checkout include the vault daemon. Earlier published CLI and desktop artifacts shipped the CLI and MCP binaries.

| Variant | Artifacts and installation |
|---|---|
| CLI + MCP | `shards-cli-VERSION-TARGET.tar.gz`; CLI, MCP and daemon executables, three shell completions, license and README |
| Desktop + CLI + MCP | `Shards-VERSION-TARGET.dmg`; app plus matching private copies of all three executables |
| Server | Disabled until the separately implemented server meets its release contract |

Mac targets are Apple Silicon and Intel, macOS 13.3+. The standalone Linux tools target
x86_64 with glibc 2.35+. Minimum macOS metadata is checked; a newer CI runner does not prove
runtime compatibility on macOS 13.3. Linux desktop and Windows are not release targets.

## One-time activation

1. Merge this pipeline through normal review and CI. Existing required-check names acquire
   the reusable `quality` workflow prefix; compare the actual check names and update branch
   protection before requiring them. The pipeline does not change repository protection.
2. Create or reuse the public `LennardZuendorf/homebrew-tap` repository with default branch
   `main`. The tap is shared by several LennardZuendorf projects and is protected: only its own
   reconciler (`.github/workflows/publish.yml` in the tap) writes it, through an auto-merged PR.
   Shards never pushes to the tap and opens no PR there. The tap renders `Formula/shards-cli.rb`
   and `Casks/shards.rb` itself by running `packaging/homebrew/render` from the Shards release
   tag. See "How releases arrive" in the tap README.
3. Add `HOMEBREW_TAP_TOKEN` to the Shards repository as a repository secret. It is a
   fine-grained personal access token on `LennardZuendorf/homebrew-tap` only, with
   **Contents: read and write** and **Pull requests: read and write**. The same secret is
   shared with the tap's reconciler. Shards uses it only to send a `repository_dispatch`.
4. Permit the publisher's declared GitHub Actions permissions: release contents writes,
   Actions artifact reads, OIDC and artifact attestations. The built-in token publishes
   Shards releases; it cannot notify another repository's tap.
5. Keep the tap token a repository secret, not a `release` environment secret. `release.yml`'s
   `notify-tap` job passes `token: ${{ secrets.HOMEBREW_TAP_TOKEN }}` to the tap's shared
   `notify.yml` from a caller job with no environment, so an environment secret is not visible to
   it. The job only dispatches; it never waits for the tap to merge. The default
   routine has no additional manual approval after a tag push; environment protection may add
   one if desired.
6. Run a manual candidate first. Inspect every matrix target, native app result and generated
   tap lifecycle test. Publish the first version only after its evidence is approved.

No deployment, first tag, repository creation or secret configuration is implicit in local
implementation. Never paste tokens into commands, URLs, logs or the repository.

## Daily development and version preparation

Use feature branches and merge to `main` when CI passes. Keep release-only version changes
in the same reviewed flow. The root `Cargo.toml` package version is authoritative.

```bash
node scripts/release/version.mjs prepare 0.3.0
node scripts/release/version.mjs check
node --test scripts/release/*.test.mjs
```

`prepare` synchronizes product package metadata and local Cargo lockfile entries. It does
not commit, tag or push. Commit the reviewed version change and merge it into `main` before
tagging. The example version is illustrative; choose the intended release version explicitly.

Direct Cargo desktop checks need generated sidecars and frontend output first:

```bash
node scripts/release/desktop.mjs stage
pnpm -C apps/desktop build
cargo clippy -p shards-desktop --all-targets --locked -- -D warnings
cargo test -p shards-desktop --locked
```

Tauri's normal dev/build hooks stage the tools automatically. Generated sidecars, package
outputs and dependency caches are ignored. The CLI still builds independently of Tauri.

## Build an unpublished candidate

Run the **Release** workflow manually on the intended ref. Its default selection is all
enabled variants; `cli` selects tools only. Manual runs never publish.

For a local native Mac candidate:

```bash
node scripts/release/cli.mjs aarch64-apple-darwin dist/release
node scripts/release/desktop.mjs build aarch64-apple-darwin dist/release
```

Use `x86_64-apple-darwin` on Intel. These wrappers run the produced executables natively;
do not claim cross-architecture runtime evidence from a cross build. Desktop packaging uses
locked Cargo dependencies and creates the DMG directly from the signed app and Applications
link, without a writable packaging mount. Its isolated launch check establishes
that the native process starts and stays running; it is not a full native UI acceptance test.
Desktop compilation has a 45-minute command limit within the 60-minute native build job.
Image creation and other release commands retain their shorter limits.

The GitHub matrix assembles `release-manifest.json` and `SHA256SUMS` only after all selected
targets pass. The manifest names the source commit, variant status, target, payload hash,
size, signing state and evidence. `server_not_implemented` is explicit, not a successful build.

## Verify daemon upgrades

The native tools build stages the candidate archive over a running instance and uploads a
`daemon-rehearsal-TARGET` receipt. The **Daemon upgrade acceptance** workflow takes a published predecessor tag or retained Release run ID, plus the candidate
Release run ID. It exercises both packages on the selected native target.
Select `compatible`, `major-mismatch` or `protocol-mismatch` for the supplied pair. The receipt
records the two archive and executable hashes, running daemon identities and observed outcome.

For a compatible pair the workflow calls the older CLI against the candidate daemon and the
candidate CLI and stdio MCP against the older daemon. It holds a write across replacement,
interrupts a committed reply and checks the Markdown outcome after reconnect. The negative
controls verify refusal, authenticated busy stop and recovery using the upgraded installation.
For local runs with verified release archives:

```bash
export SHARDS_UPGRADE_OLD_SHA256 SHARDS_UPGRADE_NEW_SHA256  # set from the two verified manifests
node scripts/release/daemon-upgrade.ts "$old_archive" "$new_archive" compatible
```

On the first release of a major/protocol family use independently versioned bootstrap packages
and label the receipt `bootstrap`. Use retained published bytes for an available compatible
predecessor. For a fresh feature, pass its actual repository-reviewed fixture as JSON in the
workflow or as the argument following the mode. A fixture may exercise one or more cases:

- `{"cliTextFrame":true}` exercises the additive bounded CLI text transfer with a 3 MiB Markdown
  body whose JSON encoding exceeds the ordinary request limit.
- `{"cliTrashPolicy":true}` checks the optional CLI deletion policy against a daemon predating
  that input, then verifies the chosen Trash destination and preserved bytes after upgrade.
- `{"cliPresentation":true}` checks the optional structured presentation result and replays
  a read captured from the previous CLI to verify its original terminal output.
- `operation` gives the new MCP tool `name` and its valid `arguments`.
- `input` gives a shared note mutation's `tool`, new input `name` and `value`, common `arguments`
  and a matching full `cliWithInput` argument array. Use the literal `$note` for the disposable
  note ID. Set `defaultBody` and `requestedBody` to distinct expected Markdown fragments.
- `result` gives an additional field and expected value in the shared note read result, as
  `{"field":"FIELD_NAME","value":"EXPECTED_VALUE"}`.

Record a separate pair when a candidate has no additive change. Complete native desktop
and published-package checks against the [upgrade acceptance matrix](spec/flows/delivery/plan-daemon-upgrade-acceptance.md)
before promotion. On macOS, supply a candidate run with the DMG to exercise the packaged native
app. The runner needs an interactive session with Accessibility and Automation available.

The publisher checks successful **Daemon upgrade acceptance** receipts produced on the default
branch. Each shipping tools archive needs its exact digest in a compatible pair and both
isolated incompatibility controls. Each DMG needs its exact digest in a native common read,
write and reconnect against the two daemon PIDs. A matching published predecessor requires
its real archive digest in a compatible or refusal receipt. Use `predecessor-mismatch` if both
major and protocol changed at once. The first daemon-bearing release needs bootstrap evidence.

A tag build can stage its artifacts before receipts exist. Use its run ID as soon as the
target build job succeeds, even when the publication guard is pending or has failed. Run the
acceptance scenarios on the default branch and rerun **only failed jobs** on the original tag
run to keep its immutable payloads. Historical feature pairs are accepted for categories with
no added capability on the candidate. A newly advertised category needs a proof from the current
compatible pair. Expired GitHub Actions receipts can be regenerated against the retained bytes.

Run the 24-hour daemon soak from an extracted candidate tools package with Node 24.
Supply the directory containing the three executables and a fresh receipt path. The
runner creates an isolated config and vault. Each cycle checks a CLI write through MCP,
event delivery after 305 quiet seconds, and exit after the final watcher releases its lease.

```bash
node scripts/release/daemon-soak.ts "$installed_bin_dir" "$new_receipt_path"
```

Keep the process running until the receipt records `passed`. Each cycle records the
observed timings, and the first line identifies the exact installed binaries by SHA-256.

## Tag a release

After the reviewed version is on `main`, create a matching tag and push only that tag:

```bash
git switch main
git pull --ff-only
node scripts/release/version.mjs check v0.3.0
git tag -a v0.3.0 -m "Shards 0.3.0"
git push origin v0.3.0
```

The pipeline refuses tags whose version disagrees with the product or whose commit is not
reachable from `main`. Failed, cancelled or unexpectedly skipped prerequisites block publication.
It publishes the verified candidate bytes, without rebuilding in the publisher. A same-name
existing asset must have identical bytes; conflicting tags or assets are refused.
Publication is serialized across tags. An older stable tag can publish its own downloads but
cannot move GitHub's latest release back from a newer stable version.

For a prerelease, prepare and tag a version such as `0.3.0-rc.1`. Its downloads appear as a
GitHub prerelease. It does not notify the tap, which remains on the prior stable version.

**The release page is born a draft.** Tagging creates nothing visible: the publisher creates the
page as a draft, attaches the verified bytes, checks every asset's digest, and only then flips it
to published. For a page the publisher created, a run that fails, is cancelled or uploads only part
of the set **before** publication therefore leaves a draft — invisible to users, `latest`
untouched, notes preserved, one rerun from publication. The one failure a draft cannot cover is
after the flip: if the `notify-tap` job then fails, the page is already public, and that is
recovered in place as "Retry or recover a release" says, never by publishing by hand. Never create
the page by hand in the GitHub UI or with `gh release create` without `--draft`: a page published
before its assets exist is an install promise with nothing behind it, which is how `v0.5.2` and
`v0.6.0` shipped empty. `publish.test.mjs` fails if any script or this guide creates a page without
`--draft`.

## Homebrew installation after activation

Tools only:

```bash
brew install LennardZuendorf/tap/shards-cli
```

Desktop plus tools:

```bash
brew install --cask LennardZuendorf/tap/shards
```

The daemon-bearing formula installs public `shards`, `shards-mcp` and `shards-daemon` commands. The app contains private matching
tools under `Shards.app/Contents/MacOS/`; the cask does not create duplicate command links.
`bin/shards` resolves the resident core beside itself before it consults `PATH`, so the formula's
own `brew test` asserts that all three commands exist and that `shards-daemon --version` reports
the formula's version: a tap that silently loses the daemon then fails at install instead of in
the user's first `--json` call.
Agents may use the formula's `shards-mcp` on PATH, or the absolute bundled executable path
for an app-only DMG installation. Public tools can be newer after an independent brew upgrade.
Homebrew's `crystal` formula also owns a `shards` executable. Installation refuses that
conflict and unrelated command files; it never forces link replacement.

```bash
brew update
brew upgrade LennardZuendorf/tap/shards-cli
brew upgrade --cask LennardZuendorf/tap/shards
```

Removing the desktop leaves the tools installed:

```bash
brew uninstall --cask LennardZuendorf/tap/shards
```

Remove the tools separately if desired. Uninstallation does not delete vaults or configuration.
There is no `zap` rule for user data.

## First Mac launch

The initial packages have ad-hoc integrity signatures, without an Apple Developer ID or
notarization. macOS may prevent first launch. After attempting to open the app, use
**System Settings → Privacy & Security → Open Anyway** only when you trust the source and
have verified the download. The package does not remove quarantine or disable Gatekeeper.
See [Apple's per-app approval instructions](https://support.apple.com/en-us/102445).

## Installation verification

The tag workflow tests both native Mac architectures using the generated tap against local
candidate payloads. It verifies tools-first and desktop-first installs, reinstall, desktop
removal, command conflict refusal and preservation of disposable vault/configuration data.
It downloads and verifies the prior stable release for an actual upgrade test when one exists.
On the first release, it reports that no previous upgrade baseline exists.

The test changes Homebrew and therefore requires an explicit disposable-machine guard:

```bash
SHARDS_BREW_SMOKE_DISPOSABLE=1 node scripts/release/brew-smoke.mjs dist/release aarch64-apple-darwin --previous /path/to/previous-dist
```

Do not run it against a personal Homebrew installation. Once the tap has merged the update,
its own CI repeats installation against the real versioned release URLs. Candidate-local
tests and public installation evidence are separate results.

## Retry or recover a release

- A failed source/build/install job publishes nothing. Fix it in a feature branch, merge,
  prepare a new version and tag it. Do not move an existing public version tag.
- A run that fails **before publication** on a page this publisher created leaves that page a
  **draft** — the page is born a draft, so nothing is promised to users. Rerun the failed jobs: the
  publisher finds the draft, keeps its notes, uploads any missing assets and flips it only after the
  full set verifies. A run that fails after publication (the `notify-tap` job) has already published
  the page; recover that with the `notify-tap` bullet below, which reruns the dispatch instead of
  re-touching the page. A rerun that stops on `existing asset differs` met a same-named asset with
  other bytes on the draft: delete that asset (`gh release delete-asset <tag> <file> --yes`) or the
  whole draft, then rerun the failed jobs; the version stays, and the flip still waits for the full
  set to verify. To abandon a stranded draft instead, first confirm it is still a draft and no rerun
  is active (`gh release view <tag> --json isDraft` must print `true`), since a failed job can follow
  a flip that already succeeded; then delete the release object and prepare the next version —
  `gh release delete <tag> --yes` removes the page and leaves the tag alone; a
  draft that carries a tag you must also retire is a tag you delete separately, never a published
  tag you move.
- If a transient publication step fails, rerun failed jobs in the tag workflow. It verifies
  candidate identity and reuses identical assets. An existing incomplete draft can be completed.
  A published release with **no assets** is adopted: the publisher uploads the verified payloads
  and then requires the complete set. A published release that already carries assets is refused
  unless it holds exactly the verified payload set; a partial or changed published release is
  never overwritten. That refusal also covers the one case a draft cannot: a page that was
  **published before this rule existed** (a published release with no assets, adopted) whose upload
  then failed halfway — it is public with a subset of assets and every rerun is refused. Recover it
  by deleting the release object and rerunning the tag workflow: `gh release delete <tag> --yes`
  removes the page and leaves the tag alone, so the rerun creates a fresh draft and publishes it
  only after the complete set verifies. A published release with no assets is only adoptable when
  the tag's own tree carries that version. If `Cargo.toml` at the tag says another version, the
  release workflow refuses the tag in preflight, so no run and no assets can ever exist for it: the
  release stays empty and the number has to be reclaimed (delete the empty release and its tag,
  prepare that version, tag the new commit) or the next version prepared. Do not move an existing
  public tag.
- A published release whose channel flag disagrees with the tag (for example a stable tag marked
  prerelease) is refused and the error names both channels. Clear the flag on the release first,
  then rerun the publisher; do not move the tag.
- A tag whose commit carries another product version can never publish: `preflight` refuses it
  before any job runs (`release: tag v0.5.2 does not match v0.5.1`), so no candidate run exists for
  that tag and a release created at it stays empty. Prepare the version the tag will carry, merge
  it and tag that commit; creating the release from GitHub's UI tags whatever `main` is at that
  moment, which is how a tag and its tree drift apart.
- Inspect that decision without mutating anything: `node scripts/release/publish.mjs plan v0.2.0`
  (optionally with a candidate `DIST` so the asset set is compared) reports the action the publisher
  would take — create draft, complete draft, adopt, verify — or the exact refusal. The version a
  tag carries is read from that tag's own `Cargo.toml`, so a tag that can never publish is refused
  rather than reported as adoptable.
- If the release is public but the `notify-tap` job fails (`HOMEBREW_TAP_TOKEN is not set` or
  `tap dispatch failed`), add or repair the secret and rerun the job. It re-sends the same
  dispatch and never rebuilds; the tap's reconciler is idempotent. To notify by hand, run
  `gh api repos/LennardZuendorf/homebrew-tap/dispatches -f event_type=release -f client_payload[project]=LennardZuendorf/shards`
  with the tap token, or run the tap's publish workflow. A stuck tap PR is handled in the tap.
- Prefer a new corrected release for a bad version. A deliberate tap rollback must point at
  retained, verified artifacts and receive review. Do not replace release bytes in place.
- Application data downgrade compatibility belongs to the owning feature. Packaging does not
  roll back, migrate or delete a vault.

## Server handoff

The server is disabled in `release/config.json`. An explicit server selection fails before
building. `shards-host` is the local development HTTP transport and cannot substitute for it.
The server implementation must provide:

- A real `shards-server` Cargo workspace package and binary.
- `crates/shards-server/scripts/release-smoke.sh`, accepting `native EXECUTABLE` and
  `image IMAGE_TAG`; it owns disposable runtime configuration, health/readiness, auth/isolation,
  migration and persistence checks, and graceful shutdown.
- `packaging/server/Dockerfile`, whose runtime image is tested before packaging.
- Matching product version metadata and successful native/image evidence before enablement.

The prepared reusable workflow builds, tests and packages a Linux x86_64 server. Its archive
contains the native binary and `image.tar` exported from the already tested OCI image, so
distribution does not rebuild the image. Registry deployment and hosted infrastructure remain
server activation work. The existing CLI and desktop never depend on this server.
