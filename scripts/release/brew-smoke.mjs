import { execFileSync } from 'node:child_process';
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { invariant, main, run, sha256 } from './common.mjs';
import { verifyManifest } from './manifest.mjs';
import { renderTap } from './homebrew.mjs';

export function homebrewEnvironment(env, root) {
  const clean = Object.fromEntries(Object.entries(env).filter(([name]) => !/^(SHARDS_|MESH_)/.test(name)));
  Object.assign(clean, { HOMEBREW_NO_AUTO_UPDATE: '1', HOMEBREW_NO_INSTALL_CLEANUP: '1', HOMEBREW_DEVELOPER: '1', HOMEBREW_CACHE: join(root, 'cache'), HOMEBREW_TEMP: join(root, 'tmp'), XDG_CONFIG_HOME: join(root, 'xdg'), SHARDS_CONFIG_PATH: join(root, 'config.toml') });
  for (const path of [clean.HOMEBREW_TEMP, clean.HOMEBREW_CACHE]) mkdirSync(path, { recursive: true });
  return clean;
}
export function runBrew(args, execute, log = console.log) {
  log(`brew ${args.join(' ')}`);
  try { return execute('brew', args); }
  catch (error) {
    if (error.stdout?.length) log(error.stdout.toString().trimEnd());
    throw error;
  }
}
export function caskArgs(action, appdir, cask) {
  invariant(['install', 'reinstall', 'upgrade', 'uninstall'].includes(action), 'unsupported cask operation');
  return [action, '--cask', ...(action === 'uninstall' ? [] : [`--appdir=${appdir}`]), cask];
}
export function createConflictArchive(root, execute = run) {
  const fixture = join(root, 'conflict'); mkdirSync(join(fixture, 'bin'), { recursive: true });
  writeFileSync(join(fixture, 'bin/shards'), '#!/bin/sh\necho crystal-conflict-fixture\n'); chmodSync(join(fixture, 'bin/shards'), 0o755);
  writeFileSync(join(fixture, 'README.md'), 'Disposable executable conflict fixture, not the Crystal application.\n');
  const archive = join(root, 'crystal-conflict.tar.gz'); execute('tar', ['-czf', archive, '-C', fixture, 'bin', 'README.md']);
  return archive;
}
export function packagePresent(path) {
  try { lstatSync(path); return true; } catch (error) { if (error.code === 'ENOENT') return false; throw error; }
}
// Homebrew removes a cask's dependency formula together with the cask, so a keg that
// `brew --prefix` listed a second earlier can already be gone by teardown. Uninstall only
// a package the runner still has, and swallow nothing but that race: every other failure
// is a real teardown problem and must stay visible.
export function removeInstalled({ brew, prefix, packages, log = () => {} }) {
  const removed = [];
  for (const { path, args } of packages) {
    invariant(resolve(path).startsWith(`${resolve(prefix)}/`), `refusing to uninstall outside the Homebrew prefix: ${path}`);
    if (!packagePresent(path)) continue;
    try { brew(...args); removed.push(args.at(-1)); }
    catch (error) {
      const detail = `${error.stdout ?? ''}${error.stderr ?? ''}${error.message ?? ''}`;
      if (!/no such keg|is not installed/i.test(detail)) throw error;
      log(`already removed by an earlier step: ${args.join(' ')}`);
    }
  }
  return removed;
}
export function verifyPublicBinaries(prefix, installed, includesDaemon = true) {
  for (const name of includesDaemon ? ['shards', 'shards-mcp', 'shards-daemon'] : ['shards', 'shards-mcp']) {
    const publicPath = join(prefix, 'bin', name);
    invariant(lstatSync(publicPath).isSymbolicLink() && realpathSync(publicPath) === realpathSync(join(installed, 'bin', name)), `public command does not resolve to the installed formula: ${name}`);
  }
}

// This command mutates Homebrew itself. Run only on a disposable native CI runner.
// HOME stays unchanged: Homebrew's macOS sandbox cannot use an invented home path.
export async function smokeHomebrew({ dist, target, previousDist, env = process.env }) {
  invariant(env.SHARDS_BREW_SMOKE_DISPOSABLE === '1', 'requires SHARDS_BREW_SMOKE_DISPOSABLE=1 on a disposable macOS runner');
  invariant(process.platform === 'darwin', 'Homebrew native smoke requires macOS');
  invariant(target === `${process.arch === 'arm64' ? 'aarch64' : 'x86_64'}-apple-darwin`, 'Homebrew smoke target must match native runner');
  const manifest = verifyManifest(resolve(dist));
  const { verifyCli, assertCliVersion } = await import('./verify.mjs');
  const { verifyDesktop } = await import('./desktop.mjs');
  const root = mkdtempSync(join(tmpdir(), 'shards-brew-smoke-'));
  const cleanEnv = homebrewEnvironment(env, root);
  const execute = (command, args, extra = {}) => execFileSync(command, args, { env: cleanEnv, encoding: 'utf8', timeout: 600_000, ...extra });
  const brew = (...args) => runBrew(args, execute);
  const prefix = brew('--prefix').trim();
  const repository = brew('--repository').trim();
  const tap = 'LennardZuendorf/tap', formula = `${tap}/shards-cli`, cask = `${tap}/shards`;
  const tapPath = join(repository, 'Library/Taps/lennardzuendorf/homebrew-tap');
  const bin = join(prefix, 'bin/shards');
  const present = packagePresent;
  for (const path of [tapPath, bin, join(prefix, 'bin/shards-mcp'), join(prefix, 'bin/shards-daemon'), join(prefix, 'Cellar/shards-cli'), join(prefix, 'Cellar/crystal'), join(prefix, 'Caskroom/shards')]) {
    invariant(!present(path), `disposable runner must not contain ${path}`);
  }
  mkdirSync(join(root, 'apps')); mkdirSync(join(root, 'vault'));
  writeFileSync(join(root, 'vault/preserve.md'), 'preserve user data\n');
  writeFileSync(cleanEnv.SHARDS_CONFIG_PATH, `[core]\nvault_path = ${JSON.stringify(join(root, 'vault'))}\n`);
  const configBefore = readFileSync(cleanEnv.SHARDS_CONFIG_PATH, 'utf8');
  const appdir = join(root, 'apps');
  const manageCask = action => brew(...caskArgs(action, appdir, cask));
  // One teardown primitive for every removal: Homebrew removes a cask's dependency formula
  // with the cask, so the keg named by a preceding `brew --prefix` may already be gone.
  const installed = {
    cask: { path: join(prefix, 'Caskroom/shards'), args: caskArgs('uninstall', appdir, cask) },
    formula: { path: join(prefix, 'Cellar/shards-cli'), args: ['uninstall', '--formula', formula] },
    crystal: { path: join(prefix, 'Cellar/crystal'), args: ['uninstall', '--formula', `${tap}/crystal`] },
  };
  const teardown = names => removeInstalled({ brew, prefix, packages: names.map(name => installed[name]), log: console.log });
  const generated = join(root, 'tap');
  const render = (m, directory, previousWithoutDaemon = false) => renderTap({ previousWithoutDaemon, manifest: m, releaseRepository: 'LennardZuendorf/shards', tapRepository: 'LennardZuendorf/homebrew-tap', outputDir: generated, mode: 'candidate-local', baseUrl: pathToFileURL(resolve(directory)).href });
  const assertData = () => {
    invariant(readFileSync(join(root, 'vault/preserve.md'), 'utf8') === 'preserve user data\n', 'Homebrew changed vault data');
    invariant(readFileSync(cleanEnv.SHARDS_CONFIG_PATH, 'utf8') === configBefore, 'Homebrew changed configuration');
  };
  const verifyTools = (version, includesDaemon = true) => {
    const installed = brew('--prefix', formula).trim();
    verifyPublicBinaries(prefix, installed, includesDaemon);
    assertCliVersion(execute(join(prefix, 'bin/shards'), ['--version']), version);
    verifyCli({ directory: installed, version, target, includesDaemon });
  };
  const verifyApp = (version, includesDaemon = true) => verifyDesktop({ includesDaemon, appPath: join(root, 'apps/Shards.app'), version, target });
  const refuse = args => {
    let rejected;
    try { brew(...args); } catch (error) { rejected = `${error.stdout ?? ''}\n${error.stderr ?? ''}`; }
    invariant(rejected && /conflict|already|linked|overwrite/i.test(rejected), 'Homebrew did not refuse executable conflict for the expected reason');
    console.log(`Expected Homebrew refusal: ${rejected.trim()}`);
  };
  let linked = false, sentinel = false;
  try {
    render(manifest, dist);
    mkdirSync(join(tapPath, '..'), { recursive: true }); symlinkSync(generated, tapPath, 'dir'); linked = true;
    if (brew('commands', '--quiet').split(/\s+/).includes('trust')) brew('trust', '--tap', tap);
    for (const path of ['Formula/shards-cli.rb', 'Casks/shards.rb']) console.log(execute('ruby', ['-c', join(generated, path)]).trim());
    brew('style', join(generated, 'Formula/shards-cli.rb'), join(generated, 'Casks/shards.rb'));
    // Keep the conflict definition available even while it is uninstalled:
    // Homebrew developer mode rejects conflicts naming an unavailable formula.
    const archive = createConflictArchive(root, execute);
    writeFileSync(join(generated, 'Formula/crystal.rb'), `class Crystal < Formula\n  desc "Disposable Crystal executable conflict fixture"\n  homepage "https://github.com/crystal-lang/shards"\n  url "${pathToFileURL(archive).href}"\n  version "1.0.0"\n  sha256 "${sha256(archive)}"\n  license "MIT"\n  def install\n    bin.install "bin/shards"\n  end\nend\n`);
    // Existing unmanaged executable: a failed link must preserve its exact bytes.
    writeFileSync(bin, '#!/bin/sh\necho unrelated-command\n', { flag: 'wx' }); sentinel = true; chmodSync(bin, 0o755);
    const before = readFileSync(bin, 'utf8');
    refuse(['install', '--formula', formula]);
    invariant(lstatSync(bin).isFile() && readFileSync(bin, 'utf8') === before, 'Homebrew overwrote unrelated executable');
    if (existsSync(join(prefix, 'Cellar/shards-cli'))) teardown(['formula']);
    rmSync(bin); sentinel = false;
    // A fixture named crystal exercises the declared Crystal package conflict.
    // It is never described as the actual Crystal package or its runtime.
    brew('install', '--formula', `${tap}/crystal`);
    refuse(['install', '--formula', formula]);
    invariant(execute(bin, []).trim() === 'crystal-conflict-fixture', 'Crystal conflict fixture was overwritten');
    teardown(['formula', 'crystal']);
    // Tools first; desktop removal leaves both public executables usable.
    brew('install', '--formula', formula); brew('test', formula); verifyTools(manifest.version);
    manageCask('install');
    invariant(existsSync(join(root, 'apps/Shards.app')), 'desktop app was not installed in disposable appdir');
    verifyApp(manifest.version);
    verifyTools(manifest.version); manageCask('uninstall'); verifyTools(manifest.version); assertData();
    teardown(['formula']);
    // Desktop first must install the tools dependency; reinstall preserves data.
    manageCask('install'); verifyTools(manifest.version);
    verifyApp(manifest.version);
    manageCask('reinstall'); verifyTools(manifest.version); verifyApp(manifest.version); assertData();
    // The cask uninstall takes its dependency formula with it, so never assume the keg.
    manageCask('uninstall'); teardown(['formula']);
    if (previousDist) {
      const previous = verifyManifest(resolve(previousDist));
      invariant(previous.version !== manifest.version, 'upgrade fixture must use a different version');
      const previousHasDaemon = previous.artifacts.find(a => a.variant === 'cli' && a.target === target)?.evidence.includes('daemon-package') === true;
      render(previous, previousDist, !previousHasDaemon); brew('install', '--formula', formula); verifyTools(previous.version, previousHasDaemon);
      manageCask('install');
      verifyApp(previous.version, previousHasDaemon);
      render(manifest, dist); brew('upgrade', '--formula', formula); manageCask('upgrade');
      verifyTools(manifest.version); verifyApp(manifest.version); assertData();
    }
    return { evidence: ['homebrew-native-install', 'homebrew-conflict-refusal', ...(previousDist ? ['homebrew-upgrade'] : [])], target, version: manifest.version, upgrade: previousDist ? 'tested' : 'not-tested-no-previous-candidate' };
  } finally {
    if (linked) {
      // Only clean packages this guarded disposable test could have installed.
      try { teardown(['cask', 'formula', 'crystal']); } catch { /* never mask the test failure */ }
      rmSync(tapPath);
    }
    if (sentinel && existsSync(bin) && lstatSync(bin).isFile() && readFileSync(bin, 'utf8') === '#!/bin/sh\necho unrelated-command\n') rmSync(bin);
    rmSync(root, { recursive: true, force: true });
  }
}
main(import.meta.url, async () => {
  const [dist, target, flag, previousDist] = process.argv.slice(2);
  invariant(dist && target && (!flag || flag === '--previous') && (!flag || previousDist), 'usage: brew-smoke.mjs DIST TARGET [--previous PREVIOUS_DIST]');
  console.log(JSON.stringify(await smokeHomebrew({ dist, target, previousDist })));
});
