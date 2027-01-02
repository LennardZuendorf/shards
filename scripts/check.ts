// The checks CI and `task` run. Node 24.
//
//   node scripts/check.ts                       what a PR would run for your changes (`task check`)
//   node scripts/check.ts --all                 everything
//   node scripts/check.ts lint|test|e2e|macos|spec
//
// CI passes PARTS (from scripts/changes.ts) to narrow a job; without it a named check runs whole.
// DESKTOP=false skips the desktop app, for a release that ships only the CLI.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { detect, jobsFor, PARTS, type Part } from './changes.ts';

process.chdir(resolve(import.meta.dirname, '..'));

const args = process.argv.slice(2);
const command = args.find(arg => !arg.startsWith('--')) ?? 'check';
const CI = Boolean(process.env.CI);
const desktop = process.env.DESKTOP !== 'false';
const parts: Part[] = process.env.PARTS !== undefined
  ? (process.env.PARTS.split(',').filter(Boolean) as Part[])
  : command === 'check' && !args.includes('--all') ? detect({}) : [...PARTS];
const has = (...names: Part[]) => names.some(name => parts.includes(name));

function run(program: string, argv: string[], env: NodeJS.ProcessEnv = {}) {
  console.log(`$ ${program} ${argv.join(' ')}`);
  const done = spawnSync(program, argv, { stdio: 'inherit', env: { ...process.env, ...env } });
  if (done.status !== 0) {
    console.error(`check failed: ${program} ${argv.join(' ')} (${done.error?.message ?? done.signal ?? done.status})`);
    process.exit(1);
  }
}
const found = (program: string) => !spawnSync(program, ['--version'], { stdio: 'ignore' }).error;
const pnpm = (dir: string, ...argv: string[]) => run('pnpm', ['-C', dir, ...argv]);
const install = (dir: string) => pnpm(dir, 'install', '--frozen-lockfile');
const APP = 'apps/desktop';
const REMOTE = 'services/shards-remote';
// The end-to-end test of the hub server, run against the binary or the image.
const HUB = 'crates/shards-server/e2e';

function spec() {
  const vibe = found('vibe') ? ['vibe', 'spec'] : ['vibe-spec'];
  run(vibe[0], [...vibe.slice(1), 'validate', '--strict']);
}

// The CLI's cold-start budget depends on the core linking no async runtime and no UI
// (docs/spec/tech.md). The MCP SDK and SQLite belong to shards-server only.
function coreDependencyGuard() {
  const tree = execFileSync('cargo', ['tree', '-p', 'shards', '-e', 'normal', '--prefix', 'none', '--locked'], { encoding: 'utf8' });
  const banned = tree.split('\n').filter(line => /^(tokio|axum|tauri|rmcp|rusqlite) /.test(line));
  if (banned.length) {
    console.error(`check failed: the shards core links an async, UI, MCP SDK or database crate:\n${banned.join('\n')}`);
    process.exit(1);
  }
}

// The first path segment of each item in the `super::{…}` group that opens at `open`. Nested groups
// are left out: what they name is reached through the item before them.
function groupItems(text: string, open: number): string[] {
  let depth = 0;
  let top = '';
  for (let i = open; i < text.length; i++) {
    if (text[i] === '{') depth++;
    else if (text[i] === '}') {
      if (--depth === 0) break;
    } else if (depth === 1) top += text[i];
  }
  return top.replace(/\/\/.*$/gm, '').split(',').map(item => item.trim().split(/\W/)[0]);
}

// shards-server's three layers reach the server through `crate::hub` only: never each other or `db`.
function serverLayeringGuard() {
  const src = 'crates/shards-server/src';
  // In `<layer>/mod.rs` one `super::` is the crate root, so every root module but `hub` is banned.
  const roots = new Set(['db', 'mcp', 'sync', 'todoist', ...readdirSync(src).map(name => name.replace(/\.rs$/, ''))]);
  for (const name of ['lib', 'main', 'hub']) roots.delete(name);
  const names = [...roots].join('|');
  roots.add('super');
  const broken: string[] = [];
  for (const layer of ['mcp', 'sync', 'todoist']) {
    const dir = `${src}/${layer}`;
    if (!existsSync(dir)) continue;
    const banned = new RegExp(
      String.raw`\bcrate::(?!(?:hub|${layer})\b)|\bsuper::(?:super\b|(?:${names})\b|\{)`, 'g');
    for (const file of readdirSync(dir, { recursive: true, encoding: 'utf8' }).filter(name => name.endsWith('.rs'))) {
      const path = join(dir, file);
      const text = readFileSync(path, 'utf8');
      for (const match of text.matchAll(banned)) {
        if (match[0].endsWith('{') && !groupItems(text, match.index + match[0].length - 1).some(item => roots.has(item))) continue;
        const line = text.slice(0, match.index).split('\n').length;
        broken.push(`${path}:${line}: ${text.split('\n')[line - 1].trim()}`);
      }
    }
  }
  if (broken.length) {
    console.error(`check failed: shards-server layering (use crate::hub, the layer's own folder or the core):\n${broken.join('\n')}`);
    process.exit(1);
  }
}

function lint() {
  if (has('rust', 'shell')) run('cargo', ['fmt', '--all', '--', '--check']);
  if (has('rust')) {
    run('cargo', ['clippy', '--workspace', '--exclude', 'shards-desktop', '--all-targets', '--locked', '--', '-D', 'warnings']);
    coreDependencyGuard();
    serverLayeringGuard();
  }
  if (has('web', 'release')) install(APP);
  if (has('web')) {
    pnpm(APP, 'exec', 'tsc', '-b');
    pnpm(APP, 'lint');
  }
  if (has('remote')) {
    install(REMOTE);
    pnpm(REMOTE, 'lint');
  }
  if (has('rust')) {
    install(HUB);
    pnpm(HUB, 'lint');
  }
  if (has('release')) {
    run('node', ['scripts/release/version.mjs', 'check']);
    // Explicit files from apps/desktop, which holds the compiler and the Node types.
    pnpm(APP, 'exec', 'tsc', '--ignoreConfig', '--noEmit', '--strict', '--target', 'esnext', '--module', 'preserve',
      '--moduleResolution', 'bundler', '--allowImportingTsExtensions', '--types', 'node', '--typeRoots', './node_modules/@types',
      ...['package-agent-plugin.ts', 'package-agent-plugin.test.ts', 'changes.ts', 'changes.test.ts', 'check.ts',
        'e2e-binaries.ts', 'bundle-size.ts', 'release/daemon-soak.ts', 'release/daemon-upgrade.ts',
        'release/daemon-upgrade-desktop.test.ts'].map(file => `../../scripts/${file}`));
  }
  if (has('all')) {
    if (found('actionlint') || CI) run('actionlint', []);
    else console.log('skipped: actionlint is not installed');
  }
}

// One instrumented build runs every Rust test. The floor is measured after the core's own tests,
// so host and gateway tests cannot raise it. 80 % lines: it ratchets up, never down.
const COVERAGE = `set -euo pipefail
source <(cargo llvm-cov show-env --sh)
cargo llvm-cov clean --workspace
cargo build --locked -p shards-host --bins
cargo test --locked -p shards
cargo llvm-cov report --package shards --fail-under-lines 80
cargo test --locked --workspace --exclude shards-desktop --exclude shards
`;
// The remote service's end-to-end test drives the real Rust gateway.
const REMOTE_TESTS = 'SHARDS_GATEWAY_BIN="$PWD/target/debug/shards-gateway" pnpm -C services/shards-remote test\n';

function test() {
  if (has('rust', 'remote')) {
    install(REMOTE);
    const build = has('rust') ? COVERAGE : 'set -euo pipefail\ncargo build --locked -p shards-host --bins -p shards-gateway\n';
    run('bash', ['-c', build + REMOTE_TESTS]);
  }
  if (has('web')) {
    install(APP);
    pnpm(APP, 'test');
  }
  if (has('release')) {
    run('bash', ['-c', 'node --test scripts/release/*.test.mjs scripts/release/*.test.ts scripts/package-agent-plugin.test.ts scripts/changes.test.ts']);
  }
}

// macOS only: the platform's `cfg` paths and the Tauri shell, which needs a system webview.
function macos(testedAlready = false) {
  const shell = desktop && has('rust', 'shell', 'release');
  if (shell) {
    // Tauri's generate_context! needs apps/desktop/dist before any cargo command on the crate.
    install(APP);
    pnpm(APP, 'build');
    run('node', ['scripts/release/desktop.mjs', 'stage']);
  }
  if (shell && has('release') && process.env.RUNNER_ENVIRONMENT === 'github-hosted') {
    run('node', ['--test', 'scripts/release/preview.test.mjs']);
  }
  const scope = shell ? (has('rust') ? ['--workspace'] : ['-p', 'shards-desktop']) : ['--workspace', '--exclude', 'shards-desktop'];
  if (!shell && !has('rust')) return;
  run('cargo', ['clippy', ...scope, '--all-targets', '--locked', '--', '-D', 'warnings']);
  if (testedAlready) {
    if (shell) run('cargo', ['test', '-p', 'shards-desktop', '--locked']);
    return;
  }
  if (has('rust')) run('cargo', ['build', '--locked', '-p', 'shards-host', '--bins']);
  // The subprocess-race tests already launch many clients inside a single case.
  run('cargo', ['test', ...scope, '--locked'], { RUST_TEST_THREADS: '3' });
}

// Two laptops on the release CLI and daemon against one hub server, which `hub` names.
function hubE2e(hub: NodeJS.ProcessEnv) {
  run('node', ['--test', `${HUB}/e2e.test.ts`], { SHARDS_BIN_DIR: resolve('target/release'), ...hub });
}

// The harness puts the container on the host's network, which reaches loopback on Linux only.
function imageE2e() {
  if (process.platform !== 'linux' || spawnSync('docker', ['info'], { stdio: 'ignore' }).status !== 0) {
    const why = 'the hub image check needs Linux and a running Docker';
    if (CI) {
      console.error(`check failed: ${why}`);
      process.exit(1);
    }
    console.log(`skipped: ${why}`);
    return;
  }
  run('cargo', ['build', '--release', '--locked', '-p', 'shards', '-p', 'shards-host']);
  run('docker', ['build', '-f', 'crates/shards-server/Dockerfile', '-t', 'shards-server:e2e', '.']);
  // An empty binary name, so that the harness can only use the image.
  hubE2e({ SHARDS_HUB_IMAGE: 'shards-server:e2e', SHARDS_HUB_BIN: '' });
}

function e2e() {
  if (has('rust', 'web')) {
    run('cargo', ['build', '--release', '--locked', '-p', 'shards', '-p', 'shards-host']);
    if (desktop) {
      install(APP);
      pnpm(APP, 'build');
      run('node', ['scripts/bundle-size.ts']);
      pnpm(APP, 'e2e');
      run('cargo', ['build', '--release', '--locked', '-p', 'shards-server']);
      run('pnpm', ['-C', APP, 'e2e:daemon'], { SHARDS_E2E_BIN_DIR: resolve('target/release') });
      run('node', ['apps/desktop/a11y/run.mjs']);
    }
  }
  if (has('rust', 'image')) install(HUB);
  if (has('rust')) {
    run('node', ['scripts/e2e-binaries.ts']);
    // The host and hub call budgets hold for a release build, so they run here and not in `test`.
    run('cargo', ['test', '--release', '--locked', '-p', 'shards-host', '--test', 'timing', '--', '--nocapture']);
    run('cargo', ['test', '--release', '--locked', '-p', 'shards-server', '--test', 'timing', '--', '--nocapture']);
    // Built apart from the CLI, so that the server's features never reach the core's release binaries.
    if (!desktop) run('cargo', ['build', '--release', '--locked', '-p', 'shards-server']);
    hubE2e({ SHARDS_HUB_BIN: resolve('target/release/shards-server'), SHARDS_HUB_IMAGE: '' });
  }
  if (has('image')) imageE2e();
}

const checks: Record<string, () => void> = { spec, lint, test, macos: () => macos(), e2e };

if (command === 'check') {
  const jobs = jobsFor(parts);
  console.log(`changed parts: ${parts.join(', ') || 'none'}`);
  if (jobs.spec) spec();
  if (jobs.lint) lint();
  if (jobs.test) test();
  if (jobs.macos) {
    if (process.platform === 'darwin') macos(jobs.test && has('rust'));
    else console.log('skipped: test (macos) needs macOS');
  }
  if (jobs.e2e) e2e();
  console.log('check passed');
} else if (checks[command]) {
  checks[command]();
} else {
  console.error(`unknown check: ${command} (spec, lint, test, macos, e2e)`);
  process.exit(2);
}
