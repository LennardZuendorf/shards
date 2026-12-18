import test from 'node:test';
import assert from 'node:assert/strict';
import { chmodSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { feature, workspace, put } from './test-support.mjs';

test('packaged archive includes the clients and daemon and rejects absent or non-executable shim', async t => {
  const { packageCli } = await feature('cli');
  const { extractArchive } = await feature('verify');
  const root = workspace(t), binaries = join(root, 'binaries'), staging = join(root, 'staging'), out = join(root, 'out');
  for (const name of ['shards', 'shards-mcp', 'shards-daemon']) chmodSync(put(binaries, name, '#!/bin/sh\necho shards 0.2.0\n'), 0o755);
  put(root, 'LICENSE', 'license'); put(root, 'README.md', 'readme');
  const result = packageCli({ root, binaryDir: binaries, staging, outDir: out, version: '0.2.0', target: 'aarch64-apple-darwin', generateCompletions: false });
  const extracted = extractArchive(result, join(root, 'extracted'));
  assert.ok(existsSync(join(extracted, 'bin/shards-mcp')));
  assert.ok(existsSync(join(extracted, 'bin/shards-daemon')));
  chmodSync(join(binaries, 'shards-mcp'), 0o644);
  assert.throws(() => packageCli({ root, binaryDir: binaries, staging: join(root, 'bad'), outDir: out, version: '0.2.0', target: 'aarch64-apple-darwin' }), /executable/);
});

test('native CLI builds allow cold compilation within the CI job budget', async () => {
  const { runCliBuild, CLI_BUILD_TIMEOUT_MS } = await feature('cli');
  const { DEFAULT_TIMEOUT_MS } = await feature('common');
  assert.equal(typeof runCliBuild, 'function');
  assert.ok(CLI_BUILD_TIMEOUT_MS > DEFAULT_TIMEOUT_MS);
  for (const target of ['aarch64-apple-darwin', 'x86_64-apple-darwin', 'aarch64-unknown-linux-gnu']) {
    const result = runCliBuild(target, (command, args, options) => {
      assert.equal(command, 'cargo');
      assert.deepEqual(args, ['build', '--release', '--locked', '-p', 'shards', '-p', 'shards-host', '--bin', 'shards', '--bin', 'shards-mcp', '--bin', 'shards-daemon', '--target', target]);
      assert.equal(options.timeout, 45 * 60_000);
      assert.equal(options.timeout, CLI_BUILD_TIMEOUT_MS);
      assert.ok(options.timeout < 60 * 60_000);
      assert.equal(options.stdio, 'inherit');
      assert.equal(options.env.MACOSX_DEPLOYMENT_TARGET, '13.3');
      return 'built';
    });
    assert.equal(result, 'built');
  }
});
