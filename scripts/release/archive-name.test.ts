import assert from 'node:assert/strict';
import test from 'node:test';
import { archiveNamePattern, escapeTarget, parseArchiveName } from './archive-name.ts';

// The list that shipped by hand was three targets long, so the arm64 Linux archive — built for the
// first time in 0.6.0 — was rejected after the tag was cut. Every target config.TARGETS carries
// must parse from its own archive name.
const targets = ['aarch64-apple-darwin', 'x86_64-apple-darwin', 'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu'];

test('every release target parses out of its own archive name', () => {
  for (const target of targets) {
    const name = `shards-cli-0.6.0-${target}.tar.gz`;
    const parsed = parseArchiveName(name, targets);
    assert.equal(parsed.version, '0.6.0');
    assert.equal(parsed.target, target);
  }
});

test('the version is separated from a hyphenated target', () => {
  assert.deepEqual(
    parseArchiveName('shards-cli-0.6.0-rc.1-aarch64-unknown-linux-gnu.tar.gz', targets),
    { version: '0.6.0-rc.1', target: 'aarch64-unknown-linux-gnu' },
  );
});

test('an unknown or malformed archive name names the file it refused', () => {
  assert.throws(() => parseArchiveName('shards-cli-0.6.0-wasm32-unknown-unknown.tar.gz', targets),
    /unrecognized release archive name: shards-cli-0\.6\.0-wasm32-unknown-unknown\.tar\.gz/);
  assert.throws(() => parseArchiveName('shards-0.6.0-aarch64-apple-darwin.zip', targets), /unrecognized/);
});

test('targets are matched literally, not as a pattern', () => {
  assert.equal(escapeTarget('a.b'), 'a\\.b');
  assert.equal(archiveNamePattern(['a.b']).test('shards-cli-1.0.0-axb.tar.gz'), false);
  assert.equal(archiveNamePattern(['a.b']).test('shards-cli-1.0.0-a.b.tar.gz'), true);
  assert.throws(() => archiveNamePattern([]), /at least one target/);
});
