import test from 'node:test';
import assert from 'node:assert/strict';
import { feature, configFixture, workspace, put } from './test-support.mjs';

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

test('notify without a tap token fails the release step and names the secret', async () => {
  const { notifyTap } = await feature('publish');
  const errors = [], calls = [];
  await assert.rejects(() => notifyTap({ token: '', runner: (...c) => calls.push(c), log: line => errors.push(line) }), /HOMEBREW_TAP_TOKEN is not set/);
  assert.equal(calls.length, 0);
  assert.deepEqual(errors, ['::error::HOMEBREW_TAP_TOKEN is not set; the release is public but the tap was not notified. Add the secret and re-run this job.']);
});

test('notify reports a failed dispatch as a failed step', async () => {
  const { notifyTap } = await feature('publish');
  const errors = [];
  const runner = () => { throw Object.assign(new Error('Command failed: gh api'), { stderr: 'HTTP 403' }); };
  await assert.rejects(() => notifyTap({ token: 't0k', runner, log: line => errors.push(line) }), /tap dispatch failed/);
  assert.deepEqual(errors, ['::error::tap dispatch failed; the release is public but the tap was not notified. Re-run this job.']);
});

test('notify dispatches a release event and then waits for the tap to serve the version', async () => {
  const { notifyTap } = await feature('publish');
  const calls = [], probes = [];
  process.env.GITHUB_REF_NAME = 'v9.9.9';
  const result = await notifyTap({
    token: 't0k',
    runner: (command, args, options) => { calls.push({ command, args, options }); return ''; },
    serves: (repo, version) => { probes.push([repo, version]); return probes.length === 3; },
    sleep: async () => {},
    log: () => assert.fail('no error expected'),
  });
  delete process.env.GITHUB_REF_NAME;
  assert.equal(result, 'tap serves 9.9.9');
  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0].args, ['api', 'repos/LennardZuendorf/homebrew-tap/dispatches', '-f', 'event_type=release', '-f', 'client_payload[project]=LennardZuendorf/shards']);
  assert.equal(calls[0].options.env.GH_TOKEN, 't0k');
  assert.deepEqual(probes, [['LennardZuendorf/homebrew-tap', '9.9.9'], ['LennardZuendorf/homebrew-tap', '9.9.9'], ['LennardZuendorf/homebrew-tap', '9.9.9']]);
});

test('a tap that never serves the version fails the step instead of claiming success', async () => {
  const { waitForTap } = await feature('publish');
  await assert.rejects(
    () => waitForTap({ repo: 'o/tap', version: '9.9.9', attempts: 3, delayMs: 1, serves: () => false, sleep: async () => {} }),
    /the tap does not serve 9\.9\.9 yet/);
  const served = await waitForTap({ repo: 'o/tap', version: '9.9.9', attempts: 3, delayMs: 1, serves: () => true, sleep: async () => {} });
  assert.equal(served, 'tap serves 9.9.9');
});

test('the tap probe reads the cask version through the API, not the working tree', async () => {
  const { tapServes } = await feature('publish');
  const calls = [];
  const runner = (command, args, options) => { calls.push({ command, args, options }); return 'cask "shards" do\n  version "9.9.9"\nend\n'; };
  assert.equal(tapServes('o/tap', '9.9.9', { runner, token: 't0k' }), true);
  assert.equal(tapServes('o/tap', '9.9.8', { runner, token: 't0k' }), false);
  assert.deepEqual(calls[0].args, ['api', 'repos/o/tap/contents/Casks/shards.rb', '-H', 'Accept: application/vnd.github.raw']);
});
