// Decides which checks a change needs. CI's `changes` job and `task check` both use it.
//
//   node scripts/changes.ts [BASE]        BASE defaults to origin/main outside CI
//
// The rules name what may be skipped. A path no rule matches runs everything, and so does a
// comparison that cannot be made.
import { execFileSync } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const PARTS = ['spec', 'rust', 'shell', 'web', 'remote', 'release', 'image', 'all'] as const;
export type Part = (typeof PARTS)[number];

const RULES: [RegExp, Part[]][] = [
  // Provider configs run the same hub image. Railway tooling dependencies stay in .railway/.
  [/^\.railway\/|^fly\.toml$|^render\.yaml$/, ['image']],
  // The workflow, the rules, build config, lockfiles and shared test helpers: everything.
  [/^\.github\/|^Taskfile\.yml$|^scripts\/(changes(\.test)?|check|e2e-binaries)\.ts$|^\.cargo\//, ['all']],
  [/(^|\/)(Cargo\.toml|Cargo\.lock|package\.json|pnpm-lock\.yaml|pnpm-workspace\.yaml)$/, ['all']],
  [/^(rust-toolchain|rustfmt|clippy)\.toml$/, ['all']],
  [/^tests\/common\/|^crates\/[^/]+\/tests\/support\/|^scripts\/release\/test-support\.mjs$/, ['all']],
  // The spec tree and the guide the validator reads.
  [/^docs\/(spec|superpowers)\/|^(AGENTS|CLAUDE)\.md$|^\.vibe\//, ['spec']],
  // scripts/release/publish.test.mjs reads the release runbook.
  [/^docs\/releases\.md$/, ['release']],
  // Prose and local tooling nothing builds or tests. Markdown that ships is not listed.
  [/^docs\/|^(README\.md|LICENSE|skills-lock\.json|\.gitignore|\.pre-commit-config\.yaml)$/, []],
  [/^(queries|\.agents|\.claude)\/|^(apps\/desktop|services\/shards-remote)\/README\.md$/, []],
  // Shipped with the product: compiled in, bundle-tested and packaged.
  [/^(plugins|\.claude-plugin|hooks)\//, ['rust', 'release']],
  [/^apps\/desktop\/src-tauri\/tauri\.conf\.json$/, ['shell', 'release']],
  [/^apps\/desktop\/src-tauri\//, ['shell']],
  [/^apps\/desktop\/|^scripts\/demo-vault\.sh$/, ['web']],
  // The startup size gate of the `e2e` job; `release` type-checks it.
  [/^scripts\/bundle-size\.ts$/, ['web', 'release']],
  [/^services\/shards-remote\//, ['remote']],
  [/^(scripts\/release|release|packaging)\/|^scripts\/package-agent-plugin(\.test)?\.ts$/, ['release']],
  // The hub server is also shipped as a container image. The context file decides only what enters it.
  [/^crates\/shards-server\//, ['rust', 'image']],
  [/^\.dockerignore$/, ['image']],
  [/^(src|crates|tests)\/|^config\.example\.toml$/, ['rust']],
];

/** The parts to check for a list of changed paths. An empty list means the comparison failed. */
export function partsFor(files: string[]): Part[] {
  const found = new Set<Part>();
  for (const file of files) {
    const rule = RULES.find(([pattern]) => pattern.test(file));
    for (const part of rule ? rule[1] : (['all'] as Part[])) found.add(part);
  }
  if (!files.length || found.has('all')) return [...PARTS];
  return PARTS.filter(part => found.has(part));
}

export function jobsFor(parts: Part[]) {
  const any = (...names: Part[]) => names.some(name => parts.includes(name));
  return {
    spec: any('spec'),
    lint: any('rust', 'shell', 'web', 'remote', 'release'),
    test: any('rust', 'web', 'remote', 'release'),
    macos: any('rust', 'shell', 'release'),
    e2e: any('rust', 'web', 'image'),
  };
}

const git = (cwd: string, ...args: string[]) =>
  execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
// --no-renames lists a rename as a delete and an add, so both sides are classified.
const names = (cwd: string, ...range: string[]) =>
  git(cwd, 'diff', '--name-only', '--no-renames', '-z', ...range).split('\0').filter(Boolean);

/** `[]` (run everything) for a missing or all-zero base and for any git failure. */
export function changedFiles(mode: 'pull_request' | 'push' | 'local', base: string, cwd = process.cwd()): string[] {
  if (!base || /^0+$/.test(base)) return [];
  try {
    if (mode === 'push') return names(cwd, base, 'HEAD', '--');
    if (mode === 'pull_request') return names(cwd, `${base}...HEAD`, '--');
    const fork = git(cwd, 'merge-base', base, 'HEAD').trim();
    const untracked = git(cwd, 'ls-files', '--others', '--exclude-standard', '-z').split('\0').filter(Boolean);
    return [...names(cwd, fork, '--'), ...untracked];
  } catch {
    return [];
  }
}

export function detect(env: NodeJS.ProcessEnv, base?: string, cwd?: string): Part[] {
  const event = env.EVENT;
  if (env.CHANGES_ALL === 'true') return [...PARTS];
  if (!event) return partsFor(changedFiles('local', base ?? 'origin/main', cwd));
  if (event !== 'pull_request' && event !== 'push') return [...PARTS];
  return partsFor(changedFiles(event, env.BASE ?? '', cwd));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const parts = detect(process.env, process.argv[2]);
  const lines = [`parts=${parts.join(',')}`, ...Object.entries(jobsFor(parts)).map(([job, run]) => `${job}=${run}`)];
  console.log(lines.join('\n'));
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${lines.join('\n')}\n`);
}
