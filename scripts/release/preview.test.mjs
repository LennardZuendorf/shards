import test from 'node:test';
import assert from 'node:assert/strict';
import { chmodSync, cpSync, existsSync, readFileSync, renameSync, symlinkSync } from 'node:fs';
import { join } from 'node:path';
import { feature, workspace, put } from './test-support.mjs';

const id = 'app.shards.preview';
const app = 'Shards Preview.app';

test('preview builds for the native target with stable window settings and its own identity', async () => {
  const { buildPreview } = await feature('preview');
  const calls = [];
  const target = 'aarch64-apple-darwin';
  const built = buildPreview(target, (cmd, args, options) => calls.push({ cmd, args, options }));
  assert.ok(built.endsWith('/' + target + '/release/bundle/macos/' + app));
  const [install, build, adapter] = calls;
  assert.equal(adapter.cmd, 'cargo');
  assert.deepEqual(adapter.args.slice(-2), ['--example', 'ollama_acp']);
  assert.ok(install.args.includes('--frozen-lockfile'));
  assert.equal(build.cmd, 'pnpm');
  assert.equal(build.options.env.SHARDS_RELEASE_TARGET, target);
  assert.deepEqual(build.args.slice(-2), ['--', '--locked']);
  const overlay = JSON.parse(build.args[build.args.indexOf('--config') + 1]);
  const stable = JSON.parse(readFileSync(new URL('../../apps/desktop/src-tauri/tauri.conf.json', import.meta.url)));
  assert.equal(overlay.identifier, id);
  assert.equal(overlay.productName, 'Shards Preview');
  assert.deepEqual(overlay.app.windows, [{ ...stable.app.windows[0], title: overlay.productName }]);
  assert.ok(overlay.bundle.icon.some(icon => icon.endsWith('preview/icon.icns')));
  for (const icon of overlay.bundle.icon) assert.ok(existsSync('apps/desktop/src-tauri/' + icon));
  assert.equal(stable.identifier, 'app.shards.desktop');
});

function fixture(t) {
  const home = workspace(t);
  const source = join(home, 'build', app);
  const installed = join(home, 'Applications', app);
  const stable = put(home, 'Applications/Shards.app/marker', 'stable');
  const config = put(home, '.shards-preview/config.toml', 'preview');
  for (const name of ['shards', 'shards-mcp', 'shards-daemon', 'shards-desktop'])
    chmodSync(put(source, 'Contents/MacOS/' + name, ''), 0o755);
  put(source, 'marker', 'new');
  const calls = [];
  let launched = false;
  const execute = (cmd, args, options) => {
    calls.push({ cmd, args, options });
    if (cmd === 'ditto') cpSync(args.at(-2), args.at(-1), { recursive: true });
    if (cmd.endsWith('PlistBuddy')) return id;
    if (cmd === 'osascript') return JSON.stringify(launched ? [{ path: installed, pid: 123 }] : []);
    if (cmd === 'open') {
      assert.equal(readFileSync(join(installed, 'marker'), 'utf8'), 'new');
      launched = true;
    }
    return '';
  };
  return { home, source, installed, stable, execute, calls, config, quit: () => { launched = false; } };
}

test('install and update launch only Preview and refresh only the Preview-configured daemon', async t => {
  const { installPreview } = await feature('preview');
  const { home, source, installed, stable, execute, calls, config, quit } = fixture(t);
  installPreview(() => source, home, execute);
  quit();
  installPreview(() => source, home, execute);
  assert.equal(calls.filter(c => c.cmd === 'open').length, 2);
  assert.deepEqual(calls.find(c => c.cmd === 'open').args, ['-n', installed]);
  assert.equal(readFileSync(stable, 'utf8'), 'stable');
  const stop = calls.find(c => c.cmd.endsWith('/shards'));
  assert.deepEqual(stop.args, ['--config', config, 'daemon', 'stop']);
  assert.ok(!Object.keys(stop.options.env).some(k => /^(SHARDS|MESH)_/.test(k)));
});

test('the exclusive install directory also protects the shared build output', async t => {
  const { installPreview } = await feature('preview');
  const { home, source, execute } = fixture(t);
  installPreview(() => {
    assert.throws(() => installPreview(() => assert.fail('overlapping build'), home, execute), { code: 'EEXIST' });
    return source;
  }, home, execute);
});

for (const failure of ['running', 'reopened', 'wrong app', 'signature', 'busy daemon', 'launch', 'early exit', 'linked config']) {
  test('preserves the existing Preview on ' + failure, async t => {
    const { installPreview } = await feature('preview');
    const { home, source, installed, stable, execute, config } = fixture(t);
    const old = put(installed, 'marker', 'old');
    if (failure === 'linked config') {
      renameSync(config, config + '.old');
      symlinkSync(config + '.old', config);
    }
    let refreshed = false, sightings = 0;
    assert.throws(() => installPreview(() => source, home, (cmd, args, options) => {
      if (cmd.endsWith('/shards')) refreshed = true;
      if (failure === 'reopened' && refreshed && cmd === 'osascript') return JSON.stringify([{ path: installed, pid: 123 }]);
      if (failure === 'running' && cmd === 'osascript') return JSON.stringify([installed]);
      if (failure === 'early exit' && cmd === 'osascript' && refreshed && ++sightings > 2) return '[]';
      if (failure === 'wrong app' && cmd.endsWith('PlistBuddy') && args.at(-1).startsWith(installed)) return 'app.shards.desktop';
      if ((failure === 'signature' && cmd === 'codesign') ||
          (failure === 'busy daemon' && cmd.endsWith('/shards')) ||
          (failure === 'launch' && cmd === 'open')) throw Error(failure);
      return execute(cmd, args, options);
    }));
    assert.equal(readFileSync(old, 'utf8'), 'old');
    assert.equal(readFileSync(stable, 'utf8'), 'stable');
  });
}

// Use the dist and sidecars already staged by the hosted macOS check. Never launch
// an app on a developer's desktop as part of the local test suite.
test('macOS can bundle, verify and open the installed Preview', {
  skip: process.platform !== 'darwin' || process.env.RUNNER_ENVIRONMENT !== 'github-hosted',
}, async t => {
  const { previewOverlay, installPreview } = await feature('preview');
  const { ROOT, run } = await feature('common');
  const home = workspace(t);
  const overlay = { ...previewOverlay(), build: { beforeBuildCommand: null } };
  run('pnpm', ['-C', 'apps/desktop', 'exec', 'tauri', 'build', '--debug', '--bundles', 'app',
    '--config', JSON.stringify(overlay), '--', '--locked'], { stdio: 'inherit', timeout: 15 * 60_000 });
  const pid = installPreview(() => join(ROOT, 'target/debug/bundle/macos', app), home);
  assert.ok(Number.isInteger(pid) && pid > 1);
  process.kill(pid, 'SIGTERM');
});
