import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { feature, configFixture, workspace, put } from './test-support.mjs';

test('a release that is not yet visible is read again before publication refuses', async () => {
  // GitHub's release API is read-after-write eventually consistent; v0.7.0-v0.7.2 each failed
  // their first read-back after `gh release create` and needed one manual rerun.
  const { releaseAppears } = await feature('publish');
  const draft = { tag_name: 'v0.7.3', draft: true, assets: [] };

  // Appears on the third read: two exponential sleeps, then the draft.
  let seen = 0;
  const sleeps = [];
  const third = (repo, tag) => (++seen === 3 ? draft : undefined);
  assert.deepEqual(releaseAppears('owner/repo', 'v0.7.3', third, { delayMs: 100, sleep: ms => sleeps.push(ms) }), draft);
  assert.deepEqual(sleeps, [100, 200]);

  // Visible immediately: no sleep at all.
  const immediate = () => draft;
  assert.deepEqual(releaseAppears('owner/repo', 'v0.7.3', immediate, { sleep: () => { throw new Error('must not sleep'); } }), draft);

  // Never appears: exactly `attempts` reads, `attempts - 1` sleeps, then undefined — the caller's
  // invariant names the failure instead of a rerun hiding it.
  let misses = 0;
  const never = () => { misses++; return undefined; };
  const sleeps2 = [];
  assert.equal(releaseAppears('owner/repo', 'v0.7.3', never, { attempts: 4, delayMs: 10, sleep: ms => sleeps2.push(ms) }), undefined);
  assert.equal(misses, 4);
  assert.equal(sleeps2.length, 3);
});

test('publication finds a draft on a later release page and retains its notes', async () => {
  const { releaseFor } = await feature('publish');
  const draft = { id: 42, tag_name: 'v0.1.0', draft: true, body: 'Prepared release notes', assets: [] };
  const calls = [];
  const runner = (command, args) => {
    calls.push([command, ...args]);
    if (args[1].endsWith('/tags/v0.1.0')) throw Object.assign(new Error('not found'), { stderr: 'HTTP 404' });
    if (args.includes('--paginate')) return JSON.stringify([[{ tag_name: 'v0.0.9' }], [draft]]);
    assert.equal(args[1], 'repos/owner/repo/releases/42');
    return JSON.stringify(draft);
  };
  assert.deepEqual(releaseFor('owner/repo', 'v0.1.0', runner), draft);
  assert.deepEqual(calls, [
    ['gh', 'api', 'repos/owner/repo/releases/tags/v0.1.0'],
    ['gh', 'api', '--paginate', '--slurp', 'repos/owner/repo/releases?per_page=100'],
    ['gh', 'api', 'repos/owner/repo/releases/42'],
  ]);
});

test('release discovery preserves lookup failures and refuses ambiguous drafts', async () => {
  const { releaseFor } = await feature('publish');
  for (const status of [401, 403, 500]) {
    let calls = 0;
    const error = Object.assign(new Error('lookup failed'), { stderr: `HTTP ${status}` });
    assert.throws(() => releaseFor('owner/repo', 'v0.1.0', () => { calls++; throw error; }), value => value === error);
    assert.equal(calls, 1);
  }
  const lookup = response => (_command, args) => {
    if (args[1].includes('/tags/')) throw Object.assign(new Error('not found'), { stderr: 'HTTP 404' });
    if (response instanceof Error) throw response;
    return response;
  };
  assert.equal(releaseFor('owner/repo', 'v0.1.0', lookup('[[{"tag_name":"v0.1.1"}]]')), null);
  assert.throws(() => releaseFor('owner/repo', 'v0.1.0', lookup('[[{"id":1,"tag_name":"v0.1.0"}],[{"id":2,"tag_name":"v0.1.0"}]]')), /multiple releases/);
  assert.throws(() => releaseFor('owner/repo', 'v0.1.0', lookup(new Error('listing failed'))), /listing failed/);
  assert.throws(() => releaseFor('owner/repo', 'v0.1.0', lookup('invalid JSON')), SyntaxError);
  assert.deepEqual(releaseFor('owner/repo', 'v0.1.0', () => '{"id":1,"draft":false}'), { id: 1, draft: false });
});

test('required failed or skipped checks never pass promotion', async () => {
  const { requireChecks } = await feature('publish');
  assert.doesNotThrow(() => requireChecks({ quality: 'success', build: 'success' }, ['quality', 'build']));
  for (const state of ['failure', 'cancelled', 'skipped', undefined])
    assert.throws(() => requireChecks({ quality: 'success', build: state }, ['quality', 'build']), /build/);
});
test('promotion binds tag, tested commit, successful trusted run and stable target completeness', async () => {
  const { validatePromotion } = await feature('publish');
  const c = configFixture();
  const artifacts = Object.entries(c.variants).filter(([,v]) => v.enabled).flatMap(([variant,v]) => v.targets.map(target => ({ variant, target })));
  const manifest = { version: '0.2.0', tag: 'v0.2.0', source_sha: 'a'.repeat(40), artifacts };
  const candidateRun = { conclusion: 'success', event: 'push', path: '.github/workflows/release.yml', head_sha: 'a'.repeat(40), repository: { full_name: c.release_repository } };
  const good = { config: c, manifest, candidateRun, expectedSha: 'a'.repeat(40), tagSha: 'a'.repeat(40) };
  assert.doesNotThrow(() => validatePromotion(good));
  for (const delta of [{ tagSha: 'b'.repeat(40) }, { expectedSha: 'b'.repeat(40) }, { candidateRun: { ...candidateRun, conclusion: 'failure' } }, { candidateRun: { ...candidateRun, repository: { full_name: 'foreign/repo' } } }, { manifest: { ...manifest, artifacts: [] } }])
    assert.throws(() => validatePromotion({ ...good, ...delta }));
});
test('same-name different-hash release assets refuse replacement', async () => {
  const { validateExistingAsset } = await feature('publish');
  const artifact = { filename: 'archive.tar.gz', sha256: 'a'.repeat(64), size: 42 };
  assert.equal(validateExistingAsset(artifact, { name: artifact.filename, digest: `sha256:${artifact.sha256}`, size: 42 }), true);
  assert.throws(() => validateExistingAsset(artifact, { name: artifact.filename, digest: `sha256:${'b'.repeat(64)}`, size: 42 }), /existing asset/);
});

test('an older stable tag or retry cannot move the latest release backwards', async () => {
  const { stableMayAdvance } = await feature('publish');
  assert.equal(typeof stableMayAdvance, 'function');
  assert.equal(stableMayAdvance('1.2.0', '1.10.0'), false);
  assert.equal(stableMayAdvance('1.10.0', '1.2.0'), true);
  assert.equal(stableMayAdvance('1.10.0', '1.10.0'), true);
  assert.equal(stableMayAdvance('1.11.0-rc.1', '1.10.0'), false);
  assert.equal(stableMayAdvance('1.0.0'), true);
});

const publicationPayloads = [{ filename: 'shards-cli-0.2.0-aarch64-apple-darwin.tar.gz' }, { filename: 'SHA256SUMS' }];
const stablePlan = { tag: 'v0.2.0', prerelease: false };

test('a published release with no assets is adopted and receives the payloads', async () => {
  const { publicationState } = await feature('publish');
  assert.equal(publicationState(null, { plan: stablePlan, payloads: publicationPayloads }), 'create');
  assert.equal(publicationState({ draft: true, prerelease: false, assets: [] }, { plan: stablePlan, payloads: publicationPayloads }), 'complete-draft');
  assert.equal(publicationState({ draft: false, prerelease: false, assets: [] }, { plan: stablePlan, payloads: publicationPayloads }), 'adopt');
});

test('a published release with any assets refuses mutation and names the asset', async () => {
  const { publicationState } = await feature('publish');
  for (const assets of [[{ name: 'intruder.zip' }], [{ name: publicationPayloads[0].filename }]])
    assert.throws(
      () => publicationState({ draft: false, prerelease: false, assets }, { plan: stablePlan, payloads: publicationPayloads }),
      error => /refusing mutation/.test(error.message) && error.message.includes(assets[0].name),
    );
  const complete = publicationPayloads.map(payload => ({ name: payload.filename }));
  assert.equal(publicationState({ draft: false, prerelease: false, assets: complete }, { plan: stablePlan, payloads: publicationPayloads }), 'verify');
});

test('a draft with unexpected assets still refuses mutation', async () => {
  const { publicationState } = await feature('publish');
  assert.throws(
    () => publicationState({ draft: true, prerelease: false, assets: [{ name: 'intruder.zip' }] }, { plan: stablePlan, payloads: publicationPayloads }),
    /unexpected asset.*intruder\.zip/,
  );
});

test('channel mismatch names both the release and the publisher channel', async () => {
  const { publicationState } = await feature('publish');
  assert.throws(
    () => publicationState({ draft: false, prerelease: true, assets: [] }, { plan: stablePlan, payloads: publicationPayloads }),
    error => /prerelease/.test(error.message) && /stable/.test(error.message),
  );
  assert.equal(publicationState({ draft: false, prerelease: true, assets: [] }, { plan: { tag: 'v0.2.0-rc.1', prerelease: true }, payloads: publicationPayloads }), 'adopt');
});

test('after upload the complete asset set is required', async () => {
  const { assertCompleteAssets } = await feature('publish');
  const assets = publicationPayloads.map(payload => ({ name: payload.filename }));
  assert.doesNotThrow(() => assertCompleteAssets({ assets }, publicationPayloads));
  assert.throws(() => assertCompleteAssets({ assets: assets.slice(1) }, publicationPayloads), /release asset set incomplete/);
});

// v0.5.2 and v0.6.0 shipped a published page with no assets: the page is born a draft now, and only
// the verified payload set may flip it. These four cases are the whole contract.
const verifiedPayloads = publicationPayloads.map((payload, index) => ({ ...payload, sha256: String(index + 1).repeat(64), size: 1024 + index }));
const attachAll = () => verifiedPayloads.map(payload => ({ name: payload.filename, size: payload.size, digest: `sha256:${payload.sha256}` }));
const flip = (release, assets, calls) => ({
  repo: 'owner/repo', tag: 'v0.2.0', release: { tag_name: 'v0.2.0', draft: true, ...release, assets },
  payloads: verifiedPayloads, advanceLatest: true, runner: (command, args) => { calls.push([command, ...args]); },
});

test('a draft is published only after the full digest-verified payload set is attached', async () => {
  const { flipDraft } = await feature('publish');
  const calls = [];
  assert.equal(flipDraft(flip({}, attachAll(), calls)), 'published');
  assert.deepEqual(calls, [['gh', 'release', 'edit', 'v0.2.0', '--repo', 'owner/repo', '--draft=false', '--latest=true']]);
});

test('a partial upload leaves the page a draft and names the missing asset', async () => {
  const { flipDraft } = await feature('publish');
  const calls = [];
  assert.throws(
    () => flipDraft(flip({}, attachAll().slice(1), calls)),
    error => /release asset set incomplete/.test(error.message) && error.message.includes(verifiedPayloads[0].filename),
  );
  assert.deepEqual(calls, [], 'a partial upload must never reach the publish edit');
});

test('an attached asset with different bytes leaves the page a draft', async () => {
  const { flipDraft } = await feature('publish');
  const calls = [], assets = attachAll();
  assets[0] = { ...assets[0], digest: `sha256:${'f'.repeat(64)}` };
  assert.throws(
    () => flipDraft(flip({}, assets, calls)),
    error => /existing asset differs/.test(error.message) && error.message.includes(verifiedPayloads[0].filename),
  );
  assert.deepEqual(calls, []);
});

test('an already published complete release is verified, never edited again', async () => {
  const { flipDraft } = await feature('publish');
  const calls = [];
  assert.equal(flipDraft(flip({ draft: false }, attachAll(), calls)), 'already-published');
  assert.deepEqual(calls, []);
});

test('no release tooling or cut procedure creates a published page', async () => {
  const root = fileURLToPath(new URL('../..', import.meta.url));
  const files = [...readdirSync(join(root, 'scripts/release')).filter(name => name.endsWith('.mjs') && !name.endsWith('.test.mjs')).map(name => join(root, 'scripts/release', name)), join(root, 'docs/releases.md')];
  for (const file of files) for (const line of readFileSync(file, 'utf8').split('\n')) {
    if (!/'release', 'create'|gh release create/.test(line)) continue;
    assert.ok(line.includes('--draft'), `${basename(file)} creates a release page without --draft: ${line.trim()}`);
  }
});

test('a new release page carries the written notes of its version', async t => {
  const { releaseNotes } = await feature('publish');
  const root = workspace(t);
  put(root, 'docs/release-notes/v1.2.3.md', 'What changed\n');
  assert.equal(releaseNotes({ version: '1.2.3' }, root), 'What changed\n');
  assert.match(releaseNotes({ version: '1.2.4', source_sha: 'abc' }, root), /built from abc/);
});

test('plan reports adoption or the exact refusal without mutating', async () => {
  const { planRelease } = await feature('publish');
  const lookup = release => () => release;
  const treeVersion = repo => () => '0.2.0';
  assert.deepEqual(
    planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: false, assets: [] }), treeVersion: treeVersion() }),
    { tag: 'v0.2.0', channel: 'stable', action: 'would adopt published empty release', assets: [] },
  );
  assert.equal(
    planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: () => null, treeVersion: () => null }).action,
    'would create draft',
  );
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: true, assets: [] }), treeVersion: treeVersion() });
  assert.equal(refused.tag, 'v0.2.0');
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /prerelease/);
  assert.match(refused.reason, /stable/);
});

test('a tag whose tree carries another version never promises an adoption it cannot perform', async () => {
  const { planRelease } = await feature('publish');
  const empty = () => ({ draft: false, prerelease: false, assets: [] });
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.5.2', prerelease: false, lookup: empty, treeVersion: () => '0.5.1' });
  assert.equal(refused.tag, 'v0.5.2');
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /v0\.5\.1/);
  assert.match(refused.reason, /no candidate run can exist/);
  assert.deepEqual(refused.assets, []);
});

test('the version at a tag is read from that tag tree, and a missing tag is not a version', async () => {
  const { versionAtTag } = await feature('publish');
  const cargo = `[package]\nname = "shards"\nversion = "0.5.2"\n`;
  const found = versionAtTag('owner/repo', 'v0.5.2', (command, args) => {
    assert.deepEqual([command, ...args.slice(0, 1)], ['gh', 'api']);
    assert.match(args[1], /contents\/Cargo\.toml\?ref=v0\.5\.2$/);
    return JSON.stringify({ content: Buffer.from(cargo).toString('base64') });
  });
  assert.equal(found, '0.5.2');
  const missing = versionAtTag('owner/repo', 'v9.9.9', () => { throw Object.assign(new Error('not found'), { stderr: 'gh: Not Found (HTTP 404)' }); });
  assert.equal(missing, null);
});
