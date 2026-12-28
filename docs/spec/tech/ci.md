---
type: tech
updated: 2026-12-28
applies: ".github/workflows/**"
---

# CI

`ci.yml` runs on pull requests and `main`. `release.yml` calls it and runs everything.
`weekly.yml` holds `indexed` conformance and the daemon clock test.

| Job | Command | Holds |
|---|---|---|
| `changes` | `scripts/changes.ts` | which jobs run, and which parts inside them |
| `spec` | `task spec` | the spec tree |
| `lint` | `task lint` | format, clippy, types, workflows |
| `test` | `task test` | Rust with the coverage floor, frontend, remote service, release tools |
| `test (macos)` | `node scripts/check.ts macos` | Rust and the desktop shell |
| `e2e` | `task e2e` | release binaries, desktop workflows, accessibility, performance budgets, hub end-to-end and image |

## Hub checks

- A Rust change runs the hub timing test, then the end-to-end test: two laptops on the release CLI
  and daemon against a release `shards-server`.
- A change under `crates/shards-server/` or to `.dockerignore`, and any run that selects
  everything, also builds the Docker image and runs the same end-to-end test against it. This needs
  Linux and a running Docker: CI fails without them, a local run skips the check.

## Rules

- A pull request runs one workflow. `ci` is the only check a ruleset requires; it fails unless
  every check succeeded or was skipped on purpose.
- The change rules name what may be skipped. No rule, an empty or failed comparison and a manual
  run select everything, so a forgotten path costs time, never safety.
- Check names and `task` commands are the same in all of the owner's repositories.
- A newer push cancels the pull request's older run. Runs on `main` are never cancelled.
- `scripts/changes.ts` holds the rules for CI and `task check`; `scripts/check.ts` holds the
  commands. A release keeps the `quality` job key, which publication requires.

## Tests

- One integration file per verb family in `tests/`, crate tests in `crates/<crate>/tests/`,
  frontend tests next to the component, browser workflows in `apps/desktop/e2e/`.
- A test covers product behaviour. Docs wording, source text and the shape of CI are not tested;
  the change rules are, because a wrong rule skips a real check.
