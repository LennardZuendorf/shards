import { chmodSync, copyFileSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { ROOT, invariant, main, output, run, version as validateVersion } from './common.mjs';
import { TARGETS } from './config.mjs';
import { checkVersions } from './version.mjs';
import { LOCAL_BINARIES, executable, extractArchive, verifyCli } from './verify.mjs';
import { recordArtifact } from './manifest.mjs';

export function packageCli({ root = ROOT, binaryDir, staging, outDir, version, target }) {
  validateVersion(version); invariant(TARGETS.includes(target), 'unsupported target');
  for (const name of LOCAL_BINARIES) executable(join(binaryDir, name));
  output(join(staging, 'bin')); output(join(staging, 'completions')); output(outDir);
  for (const name of LOCAL_BINARIES) { copyFileSync(join(binaryDir, name), join(staging, 'bin', name)); chmodSync(join(staging, 'bin', name), 0o755); }
  for (const [shell, name] of [['bash', 'shards.bash'], ['zsh', '_shards'], ['fish', 'shards.fish']])
    writeFileSync(join(staging, 'completions', name), run(join(binaryDir, 'shards'), ['completions', shell]));
  for (const name of ['LICENSE', 'README.md']) copyFileSync(join(root, name), join(staging, name));
  const archive = join(resolve(outDir), `shards-cli-${version}-${target}.tar.gz`);
  run('tar', ['-czf', archive, '-C', resolve(staging), 'bin', 'completions', 'LICENSE', 'README.md']);
  return archive;
}
export const CLI_BUILD_TIMEOUT_MS = 45 * 60_000;
// A cold `cargo build --release` of the whole workspace (shards + shards-host + the daemon and MCP
// binaries) does not fit the 10 minute default on a macOS runner: 0.5.0, 0.5.1 and 0.6.0 each lost
// a build job to that cap while it was still compiling, and the tag published nothing. This is the
// same build-sized cap desktop.mjs already gives `tauri build`, and it stays inside the 60 minute
// job so a genuinely hung cargo still fails instead of burning the runner.
export function runCliBuild(target, execute = run) {
  return execute('cargo', ['build', '--release', '--locked', '-p', 'shards', '-p', 'shards-host', '--bin', 'shards', '--bin', 'shards-mcp', '--bin', 'shards-daemon', '--target', target], { env: { ...process.env, MACOSX_DEPLOYMENT_TARGET: '13.3' }, stdio: 'inherit', timeout: CLI_BUILD_TIMEOUT_MS });
}
export function buildCli({ target, version, outDir }) {
  invariant(TARGETS.includes(target), 'unsupported target');
  runCliBuild(target);
  const work = mkdtempSync(join(tmpdir(), 'shards-cli-build-'));
  const archive = packageCli({ binaryDir: join(ROOT, 'target', target, 'release'), staging: join(work, 'payload'), outDir, version, target });
  const evidence = verifyCli({ directory: extractArchive(archive, join(work, 'verify')), version, target });
  const artifact = recordArtifact(outDir, { filename: archive.split('/').at(-1), variant: 'cli', target, signing: 'none', evidence });
  writeFileSync(join(outDir, `${artifact.filename}.json`), `${JSON.stringify(artifact, null, 2)}\n`);
  return artifact;
}
main(import.meta.url, () => console.log(JSON.stringify(buildCli({ target: process.argv[2], version: checkVersions().version, outDir: output(process.argv[3] ?? join(ROOT, 'dist/release')) }))));
