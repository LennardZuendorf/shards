import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { detect, jobsFor, PARTS, partsFor } from './changes.ts';

const every = [...PARTS];

test('each kind of change runs its own checks and nothing else', () => {
  const table: [string[], string[]][] = [
    [['README.md', 'docs/concepts.md', 'docs/screenshots/a.png'], []],
    [['docs/spec/plan.md', 'docs/superpowers/plans/x.md'], ['spec']],
    [['AGENTS.md'], ['spec']],
    [['apps/desktop/src/app/App.tsx'], ['web']],
    [['scripts/bundle-size.ts'], ['web', 'release']],
    [['apps/desktop/src-tauri/src/lib.rs'], ['shell']],
    [['src/lib.rs', 'crates/shards-host/tests/open.rs'], ['rust']],
    [['plugins/shards/skills/shards/SKILL.md'], ['rust', 'release']],
    [['crates/shards-server/src/lib.rs'], ['rust', 'image']],
    [['crates/shards-server/Dockerfile'], ['rust', 'image']],
    [['.dockerignore'], ['image']],
    [['.railway/railway.ts', '.railway/package.json', '.railway/pnpm-lock.yaml'], ['image']],
    [['fly.toml'], ['image']],
    [['render.yaml'], ['image']],
    [['tests/fixtures/golden/a.md'], ['rust']],
    [['services/shards-remote/src/mcp.ts'], ['remote']],
    [['scripts/release/publish.mjs'], ['release']],
    [['docs/releases.md'], ['release']],
    [['docs/concepts.md', 'src/lib.rs'], ['rust']],
    [['.github/workflows/ci.yml'], every],
    [['scripts/changes.ts'], every],
    [['apps/desktop/pnpm-lock.yaml'], every],
    [['crates/shards-host/Cargo.toml'], every],
    [['Cargo.lock'], every],
    [['tests/common/mod.rs'], every],
    [['something/new.bin'], every],
    [[], every],
  ];
  for (const [files, parts] of table) assert.deepEqual(partsFor(files), parts, files.join(' '));
});

test('a web change never starts macOS and a docs change starts nothing', () => {
  assert.deepEqual(jobsFor(['web']), { spec: false, lint: true, test: true, macos: false, e2e: true });
  // The image is checked end to end only; `src/lib.rs` above leaves it to the native binary.
  assert.deepEqual(jobsFor(['image']), { spec: false, lint: false, test: false, macos: false, e2e: true });
  assert.deepEqual(jobsFor([]), { spec: false, lint: false, test: false, macos: false, e2e: false });
});

test('git comparisons include renames and local files, and fail open', t => {
  const root = mkdtempSync(join(tmpdir(), 'shards-changes-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (...args: string[]) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.com',
    '-c', 'commit.gpgsign=false', ...args], { cwd: root, encoding: 'utf8' }).trim();
  const put = (path: string) => { mkdirSync(join(root, path, '..'), { recursive: true }); writeFileSync(join(root, path), path); };
  git('init', '-q');
  put('src/a.rs'); git('add', '.'); git('commit', '-qm', 'one');
  const base = git('rev-parse', 'HEAD');
  mkdirSync(join(root, 'docs'));
  git('mv', 'src/a.rs', 'docs/a.md'); git('commit', '-qm', 'two');
  // Both sides of the rename: the source file keeps the Rust checks on.
  for (const EVENT of ['push', 'pull_request']) assert.deepEqual(detect({ EVENT, BASE: base }, undefined, root), ['rust']);
  assert.deepEqual(detect({}, base, root), ['rust']);
  put('apps/desktop/src/new.ts');
  assert.deepEqual(detect({}, 'HEAD', root), ['web'], 'untracked files count locally');
  for (const BASE of ['', '0'.repeat(40), 'f'.repeat(40)]) assert.deepEqual(detect({ EVENT: 'push', BASE }, undefined, root), every);
  assert.deepEqual(detect({ EVENT: 'schedule', BASE: base }, undefined, root), every);
  assert.deepEqual(detect({ EVENT: 'push', BASE: base, CHANGES_ALL: 'true' }, undefined, root), every);
});
