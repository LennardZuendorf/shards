import assert from 'node:assert/strict';
import test from 'node:test';
import { upgradeCoverage, upgradeCoverageGaps, verifyUpgradeCoverage } from './daemon-upgrade-promotion.ts';

const target = 'aarch64-apple-darwin';
const digest = (k: string) => k.repeat(64);
const old = { target, version: '0.5.0', archiveSha256: digest('a') };
const next = { target, version: '0.6.0', archiveSha256: digest('b') };
const artifact = { variant: 'cli', target, sha256: next.archiveSha256 };
const desktop = { variant: 'desktop', target, sha256: digest('d') };
const manifest = { version: next.version, artifacts: [artifact, desktop] };
const ui = { target, sha256: desktop.sha256, version: next.version, oldPid: 41, newPid: 42, appPid: 43, commonRead: true, commonWrite: true, reconnect: true };
const common = { schema: 1, kind: 'staged-tools-upgrade', provenance: 'local', old, next,
  protocols: [2, 2], daemonPids: [41, 42], calls: 2, dropped: 1, desktop: ui,
  added: ['operation', 'input', 'result'], proofs: { operation: ['alpha'], input: ['beta'], result: ['gamma'] } };
const major = { ...common, kind: 'major-mismatch', old: { ...old, version: '1.0.0' } };
const protocol = { ...common, kind: 'protocol-mismatch', protocols: [1, 2] };
const predecessor = new Map([[target, old.archiveSha256]]);

test('promotion requires a complete native package pair, feature skew and both incompatibilities', () => {
  verifyUpgradeCoverage(manifest, [common, major, protocol], predecessor);
  for (const bad of [
    { ...common, kind: 'single-build-rehearsal' }, { ...common, dropped: 0 },
    { ...common, next: { ...next, archiveSha256: digest('c') } },
    { ...common, target: 'linux', next: { ...next, target: 'x86_64-unknown-linux-gnu' } },
    { ...common, desktop: undefined }, { ...common, desktop: { ...ui, sha256: digest('e') } },
    { ...common, proofs: { ...common.proofs, input: [] } },
  ]) assert.throws(() => verifyUpgradeCoverage(manifest, [bad, major, protocol], predecessor));
  assert.throws(() => verifyUpgradeCoverage(manifest, [common, major], predecessor));
  assert.throws(() => verifyUpgradeCoverage(manifest, [common, major, protocol], new Map([[target, digest('e')]])));
});

test('first-family bootstrap and separately proven historical features have distinct conditions', () => {
  const clean = { ...common, provenance: 'bootstrap', proofs: {}, added: [] };
  const history = { ...common, next: { ...next, version: '0.5.1', archiveSha256: digest('e') } };
  verifyUpgradeCoverage(manifest, [clean, major, protocol, history], new Map());
  assert.throws(() => verifyUpgradeCoverage(manifest, [{ ...clean, added: ['input'] }, major, protocol, history], new Map()));
  assert.throws(() => verifyUpgradeCoverage(manifest, [common, major, protocol], new Map()));
});

test('trusted promotion receipts bind source revision and archive bytes', () => {
  const sha = 'a'.repeat(40);
  const oldSha = 'b'.repeat(40);
  const signedManifest = { ...manifest, source_sha: sha };
  const receipts = [common, major, protocol].map(r => ({
    ...r, old: { ...r.old, sourceSha: oldSha }, next: { ...r.next, sourceSha: sha }
  }));
  verifyUpgradeCoverage(signedManifest, receipts, predecessor);
  assert.throws(() => verifyUpgradeCoverage({ ...signedManifest, source_sha: oldSha }, receipts, predecessor));
  assert.throws(() => verifyUpgradeCoverage(signedManifest, [common, major, protocol], predecessor));
});

test('both changed version axes require a real predecessor refusal and separate isolated controls', () => {
  const crossed = { ...common, kind: 'predecessor-mismatch', protocols: [1, 2],
    old: { ...old, version: '1.0.0', archiveSha256: digest('f') } };
  const required = new Map([[target, digest('f')]]);
  verifyUpgradeCoverage(manifest, [common, major, protocol, crossed], required);
  assert.throws(() => verifyUpgradeCoverage(manifest, [common, major, crossed], required));
});

test('the publication guard names every missing receipt, not only the first one', () => {
  const linux = 'x86_64-unknown-linux-gnu';
  const wide = { version: next.version, artifacts: [artifact, { variant: 'cli', target: linux, sha256: digest('7') }] };
  assert.deepEqual(upgradeCoverageGaps(manifest, [common, major, protocol], predecessor), []);
  const gaps = upgradeCoverageGaps(wide, [common, major, protocol], new Map());
  assert.ok(gaps.some(gap => gap.startsWith(target + ': missing a compatible installed candidate')), gaps.join('\n'));
  assert.ok(gaps.some(gap => gap.startsWith(linux + ': missing a compatible installed candidate')), gaps.join('\n'));
  assert.ok(gaps.some(gap => gap === linux + ': missing the installed recovery receipt for protocol-mismatch'), gaps.join('\n'));
  assert.ok(gaps.some(gap => gap === linux + ': missing the installed recovery receipt for major-mismatch'), gaps.join('\n'));
  assert.ok(gaps.filter(gap => gap.startsWith(linux + ': missing a real ')).length === 3, gaps.join('\n'));
  assert.throws(() => verifyUpgradeCoverage(wide, [common, major, protocol], new Map()),
    (error: unknown) => error instanceof Error && error.message.startsWith('upgrade evidence is incomplete:\n - ')
      && error.message.includes(linux + ': missing the installed recovery receipt for major-mismatch'));
});

test('a daemonless published predecessor needs only migration and desktop receipts', () => {
  const daemonless = new Map([[target, { archiveSha256: old.archiveSha256, version: old.version, daemon: false }]]);
  const migration = { schema: 1, kind: 'migration', provenance: 'published', old, next,
    protocols: [2, 2], daemonPids: [41, 42], desktop: ui };
  const coverage = upgradeCoverage(manifest, [migration], daemonless);
  assert.deepEqual(coverage.gaps, []);
  assert.equal(coverage.notApplicable.length, 5, coverage.notApplicable.join('\n'));
  for (const scenario of ['major-mismatch', 'protocol-mismatch']) {
    assert.ok(coverage.notApplicable.some(row =>
      row.includes(target + ': NOT-APPLICABLE ' + scenario)
      && row.includes('no daemon package exists before 0.6.0')), coverage.notApplicable.join('\n'));
  }
  for (const category of ['operation', 'input', 'result']) {
    assert.ok(coverage.notApplicable.some(row =>
      row.includes(target + ': NOT-APPLICABLE ' + category + ' skew')
      && row.includes('no daemon package exists before 0.6.0')), coverage.notApplicable.join('\n'));
  }
  verifyUpgradeCoverage(manifest, [migration], daemonless);
  assert.throws(() => verifyUpgradeCoverage(manifest, [common, major, protocol], daemonless),
    (error: unknown) => error instanceof Error && /missing the migration receipt/.test(error.message));
  assert.throws(() => verifyUpgradeCoverage(manifest, [migration], new Map([[target,
    { archiveSha256: digest('e'), version: old.version, daemon: false }]])),
    (error: unknown) => error instanceof Error && /missing the migration receipt/.test(error.message));
});

test('a daemon-bearing published predecessor re-arms the full acceptance matrix', () => {
  const daemonBearing = new Map([[target, { archiveSha256: old.archiveSha256, version: old.version, daemon: true }]]);
  verifyUpgradeCoverage(manifest, [common, major, protocol], daemonBearing);
  const migration = { schema: 1, kind: 'migration', provenance: 'published', old, next,
    protocols: [2, 2], daemonPids: [41, 42], desktop: ui };
  assert.throws(() => verifyUpgradeCoverage(manifest, [migration], daemonBearing),
    (error: unknown) => error instanceof Error && /missing a compatible installed candidate/.test(error.message));
});
