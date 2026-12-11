import { copyFileSync, chmodSync, existsSync, renameSync, rmSync, symlinkSync, writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { spawn } from 'node:child_process';
import { ROOT, invariant, main, output, run } from './common.mjs';
import { checkVersions } from './version.mjs';
import { LOCAL_BINARIES, executable, isolatedEnv, verifyArchitecture, verifyCli } from './verify.mjs';
import { recordArtifact } from './manifest.mjs';

const tauriDir = join(ROOT, 'apps/desktop/src-tauri');
export const DESKTOP_BUILD_TIMEOUT_MS = 45 * 60_000;
export function desktopBuildEnv(target, env = process.env) {
  return { ...env, SHARDS_RELEASE_TARGET: target, MACOSX_DEPLOYMENT_TARGET: '13.3', CI: 'true', TAURI_BUNDLER_DMG_IGNORE_CI: 'false' };
}
// A cold `tauri build --bundles app` (frontend build + the whole Rust workspace) does not
// fit the 10 minute default on an Intel mac runner, so the bundle build gets its own build-sized cap.
// It stays bounded so a genuinely hung pnpm still fails instead of burning the 60 minute job.
export function runDesktopBuild(target, execute = run) {
  return execute('pnpm', ['-C', 'apps/desktop', 'exec', 'tauri', 'build', '--target', target, '--bundles', 'app', '--', '--locked'], { env: desktopBuildEnv(target), stdio: 'inherit', timeout: DESKTOP_BUILD_TIMEOUT_MS });
}
export function createDesktopDmg({ appPath, filename }, execute = run) {
  output(dirname(filename));
  const staging = mkdtempSync(join(dirname(filename), '.shards-dmg-stage-'));
  const volume = output(join(staging, 'volume')), image = join(staging, 'Shards.dmg');
  try {
    execute('ditto', ['--rsrc', '--extattr', '--acl', appPath, join(volume, 'Shards.app')], { stdio: 'inherit' });
    symlinkSync('/Applications', join(volume, 'Applications'));
    execute('hdiutil', ['create', '-volname', 'Shards', '-srcfolder', volume, '-format', 'UDZO', '-fs', 'HFS+', image], { stdio: 'inherit' });
    renameSync(image, filename);
  } finally { rmSync(staging, { recursive: true, force: true }); }
}
export function stageSidecars({ target, binaryDir, tauriDir: destination = tauriDir }) {
  invariant(['aarch64-apple-darwin', 'x86_64-apple-darwin', 'x86_64-unknown-linux-gnu'].includes(target), 'unsupported target');
  output(join(destination, 'binaries'));
  return LOCAL_BINARIES.map(name => {
    const source = executable(join(binaryDir, name)), dest = join(destination, 'binaries', `${name}-${target}`);
    copyFileSync(source, dest); chmodSync(dest, 0o755); return dest;
  });
}
export function prepareSidecars(target = process.env.SHARDS_RELEASE_TARGET ?? process.env.TAURI_ENV_TARGET_TRIPLE ?? process.env.CARGO_BUILD_TARGET ?? run('rustc', ['--print', 'host-tuple']).trim()) {
  run('cargo', ['build', '--release', '--locked', '-p', 'shards', '-p', 'shards-host', '--bin', 'shards', '--bin', 'shards-mcp', '--bin', 'shards-daemon', '--target', target], { env: { ...process.env, MACOSX_DEPLOYMENT_TARGET: '13.3' }, stdio: 'inherit' });
  return stageSidecars({ target, binaryDir: join(ROOT, 'target', target, 'release') });
}
export function verifyDesktop({ appPath, version, target, includesDaemon = true }) {
  const macos = join(appPath, 'Contents/MacOS');
  const actualVersion = run('/usr/libexec/PlistBuddy', ['-c', 'Print :CFBundleShortVersionString', join(appPath, 'Contents/Info.plist')]).trim();
  invariant(actualVersion === version, 'desktop version mismatch');
  invariant(!existsSync(join(macos, 'shards-host')), 'development host must not be shipped');
  verifyArchitecture(join(macos, 'shards-desktop'), target);
  run('codesign', ['--verify', '--deep', '--strict', appPath]);
  const temporary = mkdtempSync(join(tmpdir(), 'shards-app-tools-'));
  output(join(temporary, 'bin'));
  try {
    for (const name of includesDaemon ? LOCAL_BINARIES : ['shards', 'shards-mcp'])
      copyFileSync(executable(join(macos, name)), join(temporary, 'bin', name));
    return ['desktop-bundle', ...verifyCli({ directory: temporary, version, target, includesDaemon })];
  } finally { rmSync(temporary, { recursive: true, force: true }); }
}
export async function launchDesktop(appPath) {
  const home = mkdtempSync(join(tmpdir(), 'shards-native-launch-')), env = isolatedEnv(home);
  env.SHARDS_CONFIG_PATH = join(home, 'config.toml');
  run(join(appPath, 'Contents/MacOS/shards'), ['init', '--path', join(home, 'vault'), '--agent', 'release', '--no-hybrid'], { env });
  const child = spawn(join(appPath, 'Contents/MacOS/shards-desktop'), [], { env, stdio: 'ignore' });
  let error; child.on('error', e => { error = e; });
  await new Promise(resolve => setTimeout(resolve, 4000));
  invariant(!error && child.exitCode === null, `native app failed to stay running: ${error?.message ?? child.exitCode}`);
  child.kill('SIGTERM');
  await new Promise(resolve => { child.once('exit', resolve); setTimeout(() => { child.kill('SIGKILL'); resolve(); }, 5000).unref(); });
  return 'native-process-launch';
}
export async function buildDesktop({ target, version, outDir }) {
  invariant(['aarch64-apple-darwin', 'x86_64-apple-darwin'].includes(target), 'desktop requires macOS target');
  prepareSidecars(target);
  runDesktopBuild(target);
  const bundle = join(ROOT, 'target', target, 'release/bundle');
  const filename = `Shards-${version}-${target}.dmg`; output(outDir);
  createDesktopDmg({ appPath: join(bundle, 'macos/Shards.app'), filename: join(outDir, filename) });
  const mount = mkdtempSync(join(tmpdir(), 'shards-dmg-'));
  run('hdiutil', ['attach', '-readonly', '-nobrowse', '-mountpoint', mount, join(outDir, filename)]);
  let evidence;
  try { const app = join(mount, 'Shards.app'); evidence = [...verifyDesktop({ appPath: app, version, target }), await launchDesktop(app)]; }
  finally { run('hdiutil', ['detach', mount]); }
  const artifact = recordArtifact(outDir, { filename, variant: 'desktop', target, signing: 'ad-hoc', evidence });
  writeFileSync(join(outDir, `${filename}.json`), `${JSON.stringify(artifact, null, 2)}\n`);
  return artifact;
}
main(import.meta.url, async () => {
  const [command = 'stage', target, dir] = process.argv.slice(2);
  invariant(['stage', 'build'].includes(command), 'use desktop.mjs stage [TARGET] | build TARGET [OUT]');
  console.log(JSON.stringify(command === 'stage' ? prepareSidecars(target) : await buildDesktop({ target, version: checkVersions().version, outDir: resolve(dir ?? join(ROOT, 'dist/release')) })));
});
