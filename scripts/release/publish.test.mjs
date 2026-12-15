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
  assert.deepEqual(
    planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: false, assets: [] }), tagVersion: () => '0.2.0' }),
    { tag: 'v0.2.0', channel: 'stable', action: 'would adopt published empty release', assets: [] },
  );
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: true, assets: [] }), tagVersion: () => '0.2.0' });
  assert.equal(refused.tag, 'v0.2.0');
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /prerelease/);
  assert.match(refused.reason, /stable/);
});

test('versionAtTag reads the tag tree version and classifies read failures', async () => {
  const { versionAtTag } = await feature('publish');
  const calls = [];
  const runner = (command, args, options) => {
    calls.push({ command, args, options });
    return '[workspace]\nversion = "9.9.9"\n\n[package]\nname = "shards"\nversion = "0.5.9"\n';
  };
  assert.equal(versionAtTag('owner/repo', 'v0.5.2', { runner }), '0.5.9');
  assert.deepEqual(calls, [{
    command: 'gh',
    args: ['api', 'repos/owner/repo/contents/Cargo.toml?ref=v0.5.2', '-H', 'Accept: application/vnd.github.raw'],
    options: { stdio: ['ignore', 'pipe', 'pipe'] },
  }]);
  assert.equal(versionAtTag('owner/repo', 'v0.5.2', { runner: () => { throw Object.assign(new Error('not found'), { stderr: 'HTTP 404' }); } }), null);
  for (const status of [401, 403, 500])
    assert.throws(() => versionAtTag('owner/repo', 'v0.5.2', { runner: () => { throw Object.assign(new Error('read failed'), { stderr: `HTTP ${status}` }); } }), /read failed/);
  assert.throws(() => versionAtTag('owner/repo', 'v0.5.2', { runner: () => '[workspace]\nversion = "9.9.9"\n' }), /Cargo\.toml at v0\.5\.2 carries no \[package\] version/);
});

test('an empty published release at a tag carrying another version is refused, not adopted', async () => {
  const { planRelease } = await feature('publish');
  const lookup = release => () => release;
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.5.2', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: false, assets: [] }), tagVersion: () => '0.5.1' });
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /v0\.5\.1/);
  assert.match(refused.reason, /v0\.5\.2/);
  assert.ok(!/adopt/.test(refused.reason));
});

test('a tag carrying another version refuses even with no release object at all', async () => {
  const { planRelease } = await feature('publish');
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.5.2', prerelease: false, payloads: [], lookup: () => null, tagVersion: () => '0.5.1' });
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /v0\.5\.1/);
});

test('a tag that does not exist yet still plans as a draft', async () => {
  const { planRelease } = await feature('publish');
  assert.deepEqual(
    planRelease({ repo: 'owner/repo', tag: 'v9.9.9', prerelease: false, payloads: [], lookup: () => null, tagVersion: () => null }),
    { tag: 'v9.9.9', channel: 'stable', action: 'would create draft', assets: [] },
  );
});

test('an empty published release whose tag matches its own version still adopts', async () => {
  const { planRelease } = await feature('publish');
  assert.deepEqual(
    planRelease({ repo: 'owner/repo', tag: 'v0.5.2', prerelease: false, payloads: [], lookup: () => ({ draft: false, prerelease: false, assets: [] }), tagVersion: () => '0.5.2' }),
    { tag: 'v0.5.2', channel: 'stable', action: 'would adopt published empty release', assets: [] },
  );
});

test('a tagVersion that throws refuses with its message', async () => {
  const { planRelease } = await feature('publish');
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.5.2', prerelease: false, payloads: [], lookup: () => null, tagVersion: () => { throw new Error('HTTP 403 forbidden'); } });
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /HTTP 403/);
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
