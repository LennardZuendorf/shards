import test from 'node:test';
import assert from 'node:assert/strict';
import { feature, workspace, put, configFixture } from './test-support.mjs';

test('enabled variants exclude absent server and desktop requires cli', async t => {
  const { loadConfig, selectVariants } = await feature('config');
  const config = loadConfig(put(workspace(t), 'config.json', JSON.stringify(configFixture())));
  assert.deepEqual(selectVariants(config), ['cli', 'desktop']);
  assert.deepEqual(selectVariants(config, ['desktop']), ['cli', 'desktop']);
  assert.deepEqual(selectVariants(config, ['cli']), ['cli']);
  assert.throws(() => selectVariants(config, ['server']), /server_not_implemented/);
  assert.throws(() => selectVariants(config, ['typo']), /unknown variant/);
});
test('config rejects unknown keys, malformed variant types and unsafe targets', async t => {
  const { loadConfig } = await feature('config');
  for (const mutate of [c => { c.extra = 1; }, c => { c.variants.cli.enabled = 'true'; }, c => { c.variants.cli.targets = ['../../evil']; }]) {
    const c = configFixture(); mutate(c);
    assert.throws(() => loadConfig(put(workspace(t), 'config.json', JSON.stringify(c))));
  }
});

test('the daemon-upgrade workflow can name every target the gate asks about', async () => {
  // The acceptance gate demands a receipt per CLI target, but the workflow that produces them is
  // dispatched by hand from a choice menu. A target missing from that menu cannot be exercised at
  // all — which is how aarch64-unknown-linux-gnu ended up with six unsatisfiable rows while the
  // menu still listed three targets. Same defect class as a hand-written target allow-list.
  const { TARGETS } = await feature('config');
  const wf = (await import('node:fs/promises')).readFile(new URL('../../.github/workflows/daemon-upgrade.yml', import.meta.url), 'utf8');
  const text = await wf;
  const menu = text.match(/^\s*options: \[([^\]]+)\]/m);
  assert.ok(menu, 'daemon-upgrade.yml has a target choice menu');
  const targets = menu[1].split(',').map(s => s.trim());
  for (const target of TARGETS) assert.ok(targets.includes(target), `${target} is dispatchable`);
  assert.match(text, /aarch64-unknown-linux-gnu'\s*&&\s*'ubuntu-24\.04-arm'/, 'arm Linux has a runner');
});
