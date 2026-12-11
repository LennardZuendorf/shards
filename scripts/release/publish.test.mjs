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

test('older stable tag or retry cannot move the latest release or tap backwards', async () => {
  const { stableMayAdvance, tapVersion } = await feature('publish');
  assert.equal(typeof stableMayAdvance, 'function');
  assert.equal(stableMayAdvance('1.2.0', '1.10.0'), false);
  assert.equal(stableMayAdvance('1.10.0', '1.2.0'), true);
  assert.equal(stableMayAdvance('1.10.0', '1.10.0'), true);
  assert.equal(stableMayAdvance('1.11.0-rc.1', '1.10.0'), false);
  assert.equal(stableMayAdvance('1.0.0'), true);
  assert.equal(tapVersion('  version "1.10.0"\n', '  version "1.10.0"\n'), '1.10.0');
  assert.throws(() => tapVersion('  version "1.10.0"\n', '  version "1.2.0"\n'), /disagree/);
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
    planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: false, assets: [] }) }),
    { tag: 'v0.2.0', channel: 'stable', action: 'would adopt published empty release', assets: [] },
  );
  const refused = planRelease({ repo: 'owner/repo', tag: 'v0.2.0', prerelease: false, payloads: [], lookup: lookup({ draft: false, prerelease: true, assets: [] }) });
  assert.equal(refused.tag, 'v0.2.0');
  assert.equal(refused.action, 'refused');
  assert.match(refused.reason, /prerelease/);
  assert.match(refused.reason, /stable/);
});

test('tap publication writes only packages the registry lists for this project', async () => {
  const { registeredFor } = await feature('publish');
  const registry = { schema_version: 1, tap: 'LennardZuendorf/tap', packages: [
    { token: 'shards-cli', type: 'formula', project: 'LennardZuendorf/shards', platforms: ['macos'] },
    { token: 'shards', type: 'cask', project: 'LennardZuendorf/shards', platforms: ['macos'], app: 'Shards.app' },
    { token: 'vibe-kit', type: 'formula', project: 'LennardZuendorf/vibe', platforms: ['macos'] },
  ] };
  assert.equal(registeredFor(registry, 'LennardZuendorf/shards', ['shards-cli', 'shards']), true);
  assert.throws(() => registeredFor(registry, 'LennardZuendorf/shards', ['vibe-kit']), /belongs to LennardZuendorf\/vibe/);
  assert.throws(() => registeredFor({ ...registry, packages: registry.packages.slice(1) }, 'LennardZuendorf/shards', ['shards-cli']), /does not list shards-cli/);
  assert.throws(() => registeredFor(undefined, 'LennardZuendorf/shards', ['shards-cli']), /unreadable/);
});

test('only a rule-protected default branch is handed off; a race is still retried', async () => {
  const { protectedDefaultBranch, tapReleaseBranch } = await feature('publish');
  const rejection = stderr => Object.assign(new Error('Command failed: git push origin HEAD:main'), { stderr });
  assert.equal(protectedDefaultBranch(rejection('remote: error: GH013: Repository rule violations found for refs/heads/main.\nremote: - Changes must be made through a pull request.')), true);
  assert.equal(protectedDefaultBranch(rejection('remote: error: GH006: Protected branch update failed for refs/heads/main.')), true);
  assert.equal(protectedDefaultBranch(rejection(' ! [rejected] HEAD -> main (non-fast-forward)')), false);
  assert.equal(protectedDefaultBranch(rejection('remote: Permission to LennardZuendorf/homebrew-tap.git denied')), false);
  assert.equal(protectedDefaultBranch(new Error('spawn git EAGAIN')), false);
  assert.equal(tapReleaseBranch('0.5.2'), 'release/shards-0.5.2');
});

test('a pull-request-only tap publishes one branch and one pull request, never a silent green', async () => {
  const { handOffTapPullRequest } = await feature('publish');
  const pushed = [], calls = [];
  const git = args => { pushed.push(args); return ''; };
  const runner = (command, args) => {
    calls.push([command, ...args]);
    if (args[1] === 'list') return '[]';
    assert.equal(args[1], 'create');
    return 'https://github.com/o/tap/pull/9\n';
  };
  assert.throws(
    () => handOffTapPullRequest({ tap: 'o/tap', version: '0.5.2', branch: 'release/shards-0.5.2', git, runner }),
    error => /tap is not current/.test(error.message) && /merge https:\/\/github\.com\/o\/tap\/pull\/9/.test(error.message),
  );
  assert.deepEqual(pushed, [['push', '--force', 'origin', 'HEAD:refs/heads/release/shards-0.5.2']]);
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1].slice(0, 7), ['gh', 'pr', 'create', '--repo', 'o/tap', '--base', 'main']);
  assert.ok(calls[1].includes('--head') && calls[1].includes('release/shards-0.5.2'));
});

test('a rerun reuses the tap pull request that is already open', async () => {
  const { handOffTapPullRequest } = await feature('publish');
  const calls = [];
  const runner = (command, args) => {
    calls.push([command, ...args]);
    if (args[1] === 'list') return JSON.stringify([{ url: 'https://github.com/o/tap/pull/9' }]);
    assert.fail('an open pull request must not be created twice');
  };
  assert.throws(
    () => handOffTapPullRequest({ tap: 'o/tap', version: '0.5.2', branch: 'release/shards-0.5.2', git: () => '', runner }),
    /pull\/9/,
  );
  assert.equal(calls.length, 1);
});

test('a token that cannot open the pull request names the compare URL instead of hiding it', async () => {
  const { handOffTapPullRequest } = await feature('publish');
  const runner = (_command, args) => {
    if (args[1] === 'list') return '[]';
    throw Object.assign(new Error('Command failed: gh pr create'), { stderr: 'gh: Resource not accessible by personal access token (HTTP 403)' });
  };
  assert.throws(
    () => handOffTapPullRequest({ tap: 'o/tap', version: '0.5.2', branch: 'release/shards-0.5.2', git: () => '', runner }),
    error => /HTTP 403/.test(error.message) && /compare\/main\.\.\.release\/shards-0\.5\.2/.test(error.message),
  );
});

test('the rule rejection is read from the real push subprocess, not from a synthetic error', async t => {
  const { pushTapCommit } = await feature('publish');
  const { run } = await import('./common.mjs');
  const { chmodSync } = await import('node:fs');
  const { join } = await import('node:path');
  const root = workspace(t), tapGit = join(root, 'tap.git'), seed = join(root, 'seed'), work = join(root, 'work');
  run('git', ['init', '--bare', '-q', tapGit]);
  run('git', ['clone', '-q', tapGit, seed]);
  run('git', ['-c', 'user.name=a', '-c', 'user.email=a@b', 'commit', '-q', '--allow-empty', '-m', 'chore: base'], { cwd: seed });
  // Seed main before the ruleset hook exists. A tap that rejects direct pushes cannot take its
  // first commit either, so installing the hook first would break the fixture, not the code.
  run('git', ['push', '-q', 'origin', 'HEAD:main'], { cwd: seed });
  run('git', ['--git-dir', tapGit, 'symbolic-ref', 'HEAD', 'refs/heads/main']);
  put(tapGit, 'hooks/pre-receive', '#!/bin/sh\nwhile read old new ref; do\n  if [ "$ref" = "refs/heads/main" ]; then\n    echo "remote: error: GH013: Repository rule violations found for refs/heads/main." >&2\n    echo "remote: - Changes must be made through a pull request." >&2\n    exit 1\n  fi\ndone\n');
  chmodSync(join(tapGit, 'hooks/pre-receive'), 0o755);
  // A global core.hooksPath shadows the receiving repo's own hook, so pin the bare repo's hooks
  // directory: without it this test passes on an account that sets one and proves nothing.
  run('git', ['--git-dir', tapGit, 'config', 'core.hooksPath', join(tapGit, 'hooks')]);
  run('git', ['clone', '-q', tapGit, work]);
  put(work, 'Casks/shards.rb', 'cask "shards" do\n  version "0.5.2"\nend\n');
  run('git', ['-c', 'user.name=a', '-c', 'user.email=a@b', 'add', 'Casks/shards.rb'], { cwd: work });
  run('git', ['-c', 'user.name=a', '-c', 'user.email=a@b', 'commit', '-q', '-m', 'chore: release shards 0.5.2'], { cwd: work });
  // The production push inherits stderr; this must still classify, so pushTapCommit captures it.
  const git = (args, options = {}) => run('git', args, { cwd: work, ...options });
  // Prove the fixture blocks the direct push before testing that the code notices it.
  assert.throws(() => run('git', ['push', '-q', 'origin', 'HEAD:main'], { cwd: work }), /git push/);
  const runner = (_command, args) => (args[1] === 'list' ? '[]' : 'https://github.com/o/tap/pull/7\n');
  assert.throws(() => pushTapCommit({ git, tap: 'o/tap', version: '0.5.2', runner }), /squash-merge https:\/\/github\.com\/o\/tap\/pull\/7/);
  assert.deepEqual(run('git', ['--git-dir', tapGit, 'for-each-ref', '--format=%(refname)', 'refs/heads']).trim().split('\n'), ['refs/heads/main', 'refs/heads/release/shards-0.5.2']);
  assert.equal(run('git', ['--git-dir', tapGit, 'log', '--format=%s', 'main']).trim(), 'chore: base');
  assert.match(run('git', ['--git-dir', tapGit, 'show', '--format=%s', '--name-only', 'refs/heads/release/shards-0.5.2']), /Casks\/shards\.rb/);
});
