import { appendFileSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { ROOT, invariant, main, repository, run, sha256, version } from './common.mjs';
import { loadConfig } from './config.mjs';
import { verifyManifest } from './manifest.mjs';
import { TAP_PACKAGES, renderTap } from './homebrew.mjs';

export function requireChecks(results, required) {
  for (const name of required) invariant((results[name]?.result ?? results[name]) === 'success', `required check ${name}: ${results[name]?.result ?? results[name] ?? 'missing'}`);
}
export function validatePromotion({ config, manifest, candidateRun, expectedSha, tagSha, checks, currentRun = false }) {
  if (checks) requireChecks(checks, ['quality', 'build', 'assemble', 'brew']);
  invariant(candidateRun.conclusion === 'success' || (currentRun && candidateRun.status === 'in_progress' && checks), 'candidate run is not successful');
  invariant(candidateRun.repository?.full_name.toLowerCase() === config.release_repository.toLowerCase(), 'foreign candidate repository');
  invariant(candidateRun.event === 'push' && candidateRun.path === '.github/workflows/release.yml', 'untrusted candidate workflow/event');
  invariant(manifest.source_sha === expectedSha && candidateRun.head_sha === expectedSha && tagSha === expectedSha, 'tag/candidate source SHA mismatch');
  invariant(manifest.tag === `v${manifest.version}`, 'tag version mismatch');
  for (const [variant, v] of Object.entries(config.variants)) if (v.enabled)
    for (const target of v.targets) invariant(manifest.artifacts.some(a => a.variant === variant && a.target === target), `missing required artifact: ${variant}/${target}`);
  return { prerelease: manifest.version.includes('-'), tag: manifest.tag };
}
export function validateExistingAsset(artifact, existing) {
  invariant(existing.name === artifact.filename && existing.size === artifact.size && existing.digest === `sha256:${artifact.sha256}`, `existing asset differs: ${artifact.filename}`);
  return true;
}
function channel(prerelease) { return prerelease ? 'prerelease' : 'stable'; }
export function publicationState(release, { plan, payloads }) {
  if (!release) return 'create';
  invariant(release.prerelease === plan.prerelease, `existing release channel mismatch: release is ${channel(release.prerelease)}, publisher requires ${channel(plan.prerelease)}`);
  const expected = new Set(payloads.map(payload => payload.filename)), assets = release.assets.map(asset => asset.name);
  if (!release.draft && assets.length === 0) return 'adopt';
  const unexpected = assets.filter(name => !expected.has(name));
  invariant(!unexpected.length, `existing release has unexpected asset${unexpected.length === 1 ? '' : 's'}: ${unexpected.join(', ')}; refusing mutation`);
  if (release.draft) return 'complete-draft';
  const missing = payloads.filter(payload => !assets.includes(payload.filename)).map(payload => payload.filename);
  invariant(!missing.length, `published release is incomplete; refusing mutation: release has [${assets.join(', ')}], publisher requires [${payloads.map(payload => payload.filename).join(', ')}]`);
  return 'verify';
}
export function assertCompleteAssets(release, payloads) {
  const missing = payloads.filter(payload => !release.assets.some(asset => asset.name === payload.filename)).map(payload => payload.filename);
  invariant(!missing.length && release.assets.length === payloads.length, `release asset set incomplete: ${missing.length ? `missing ${missing.join(', ')}` : 'unexpected extra assets'}`);
}
export function planRelease({ repo, tag, prerelease, payloads = [], lookup = releaseFor }) {
  const release = lookup(repo, tag), assets = release?.assets.map(asset => asset.name) ?? [];
  try {
    const state = publicationState(release, { plan: { tag, prerelease }, payloads });
    const action = { create: 'would create draft', 'complete-draft': 'would complete draft', adopt: 'would adopt published empty release', verify: 'already complete' }[state];
    return { tag, channel: channel(prerelease), action, assets };
  } catch (error) {
    return { tag, channel: channel(prerelease), action: 'refused', reason: error.message, assets };
  }
}
export function stableMayAdvance(candidate, current) {
  version(candidate);
  if (candidate.includes('-')) return false;
  if (current === undefined) return true;
  version(current); invariant(!current.includes('-'), 'stable baseline cannot be prerelease');
  const a = candidate.split('.').map(BigInt), b = current.split('.').map(BigInt);
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] > b[i];
  return true;
}
export function tapVersion(formula, cask) {
  if (formula === undefined && cask === undefined) return undefined;
  const explicit = formula?.match(/^\s*version "([^"]+)"\s*$/m)?.[1];
  const urls = [...(formula ?? '').matchAll(/^\s*url "[^"\r\n]*\/shards-cli-([^/"\r\n]+)-(aarch64|x86_64)-apple-darwin\.tar\.gz"\s*$/gm)];
  const current = cask?.match(/^\s*version "([^"]+)"\s*$/m)?.[1];
  const versions = [...(explicit ? [explicit] : []), ...urls.map(match => match[1])];
  invariant(current && versions.length && versions.every(value => value === current) &&
    (explicit || (urls.length === 2 && new Set(urls.map(match => match[2])).size === 2)),
  'existing tap versions disagree or are unreadable');
  version(current); return current;
}
function newestPublishedStable(repo) {
  const pages = JSON.parse(run('gh', ['api', '--paginate', '--slurp', `repos/${repo}/releases?per_page=100`]));
  let newest;
  for (const release of pages.flat()) if (!release.draft && !release.prerelease && /^v\d+\.\d+\.\d+$/.test(release.tag_name)) {
    const candidate = release.tag_name.slice(1);
    if (stableMayAdvance(candidate, newest)) newest = candidate;
  }
  return newest;
}
function api(path, runner = run) { return JSON.parse(runner('gh', ['api', path], { stdio: ['ignore', 'pipe', 'pipe'] })); }
export function releaseFor(repo, tag, runner = run) {
  try { return api(`repos/${repo}/releases/tags/${tag}`, runner); }
  catch (error) {
    if (!/\bHTTP 404\b/.test(String(error.stderr))) throw error;
    const pages = JSON.parse(runner('gh', ['api', '--paginate', '--slurp', `repos/${repo}/releases?per_page=100`], { stdio: ['ignore', 'pipe', 'pipe'] }));
    const matches = pages.flat().filter(release => release.tag_name === tag);
    invariant(matches.length <= 1, `multiple releases match tag: ${tag}`);
    if (!matches.length) return null;
    invariant(Number.isSafeInteger(matches[0].id) && matches[0].id > 0, 'invalid release ID');
    return api(`repos/${repo}/releases/${matches[0].id}`, runner);
  }
}
function assertAsset(repo, tag, artifact, existing) {
  if (!existing.digest) {
    const temp = mkdtempSync(join(tmpdir(), 'shards-remote-asset-'));
    run('gh', ['release', 'download', tag, '--repo', repo, '--pattern', artifact.filename, '--dir', temp]);
    existing = { ...existing, digest: `sha256:${sha256(join(temp, artifact.filename))}` };
  }
  return validateExistingAsset(artifact, existing);
}
export function validateCandidate({ directory, runId, expectedSha, manifestHash, checks }) {
  invariant(/^\d+$/.test(runId) && /^[a-f0-9]{40}$/.test(expectedSha) && /^[a-f0-9]{64}$/.test(manifestHash), 'invalid publication identity');
  const config = loadConfig(), manifest = verifyManifest(directory), repo = repository(config.release_repository);
  invariant(sha256(join(directory, 'release-manifest.json')) === manifestHash, 'candidate manifest identity mismatch');
  const candidateRun = api(`repos/${repo}/actions/runs/${runId}`);
  const tagSha = run('git', ['rev-parse', `${manifest.tag}^{commit}`]).trim();
  run('git', ['merge-base', '--is-ancestor', expectedSha, 'origin/main']);
  const plan = validatePromotion({ config, manifest, candidateRun, expectedSha, tagSha, checks, currentRun: runId === process.env.GITHUB_RUN_ID });
  return { plan, manifest, repo };
}
export function publishRelease(options) {
  const { directory, expectedSha } = options, { plan, manifest, repo } = validateCandidate(options);
  const payloads = [...manifest.artifacts, ...['release-manifest.json', 'SHA256SUMS'].map(filename => ({ filename, sha256: sha256(join(directory, filename)), size: lstatSync(join(directory, filename)).size }))];
  let release = releaseFor(repo, manifest.tag), state = publicationState(release, { plan, payloads });
  if (state === 'create') {
    const notes = join(mkdtempSync(join(tmpdir(), 'shards-notes-')), 'notes.md');
    writeFileSync(notes, `Shards ${manifest.version}\n\nCLI + MCP and desktop packages are built from ${manifest.source_sha}.\n\nMac packages are ad-hoc signed, without Developer ID or notarization. See the installation guide for the expected macOS security prompt.\n\nServer packaging is unavailable until the separate server implementation is enabled.\n`);
    run('gh', ['release', 'create', manifest.tag, '--repo', repo, '--verify-tag', '--target', expectedSha, '--draft', '--latest=false', '--title', `Shards ${manifest.version}`, '--notes-file', notes, ...(plan.prerelease ? ['--prerelease'] : [])]);
    release = releaseFor(repo, manifest.tag);
    state = publicationState(release, { plan, payloads });
    invariant(state === 'complete-draft', 'created release is not an empty draft');
  }
  for (const artifact of payloads) {
    const existing = release.assets.find(a => a.name === artifact.filename);
    if (existing) assertAsset(repo, manifest.tag, artifact, existing);
    else {
      invariant(state !== 'verify', 'published release is incomplete; refusing mutation');
      run('gh', ['release', 'upload', manifest.tag, join(resolve(directory), artifact.filename), '--repo', repo]);
    }
  }
  release = releaseFor(repo, manifest.tag);
  assertCompleteAssets(release, payloads);
  for (const artifact of payloads) assertAsset(repo, manifest.tag, artifact, release.assets.find(a => a.name === artifact.filename));
  const advanceLatest = stableMayAdvance(manifest.version, newestPublishedStable(repo));
  if (release.draft) run('gh', ['release', 'edit', manifest.tag, '--repo', repo, '--draft=false', `--latest=${advanceLatest}`]);
  return plan;
}
// The tap is shared, so a publisher may write only the packages it owns and the registry must
// list them for this project. Every attempt re-clones, so a rejected push is retried on the tap
// as it now stands rather than on stale files.
export function registeredFor(registry, project, tokens) {
  invariant(registry?.schema_version === 1 && Array.isArray(registry.packages), 'tap registry packages.json is unreadable');
  for (const token of tokens) {
    const pkg = registry.packages.find(entry => entry.token === token);
    invariant(pkg, `tap registry does not list ${token}; register it in packages.json first`);
    invariant(pkg.project.toLowerCase() === project.toLowerCase(), `tap package ${token} belongs to ${pkg.project}, not ${project}`);
  }
  return true;
}
export function publishTap(directory, { attempts = 3 } = {}) {
  const config = loadConfig(), manifest = verifyManifest(directory);
  invariant(!manifest.version.includes('-'), 'prerelease cannot update stable tap');
  const repo = repository(config.release_repository), tap = repository(config.tap_repository), release = releaseFor(repo, manifest.tag);
  invariant(release && !release.draft && !release.prerelease, 'tap requires published stable release');
  for (const artifact of manifest.artifacts) assertAsset(repo, manifest.tag, artifact, release.assets.find(a => a.name === artifact.filename));
  invariant(process.env.HOMEBREW_TAP_TOKEN, 'HOMEBREW_TAP_TOKEN is required for the tap repository');
  for (let attempt = 1; ; attempt++) {
    try { return publishTapAttempt({ manifest, repo, tap }); }
    catch (error) {
      if (!error.pushRejected || attempt >= attempts) throw error;
      console.error(`tap push rejected (attempt ${attempt} of ${attempts}); re-reading the tap`);
    }
  }
}
// A tap whose default branch accepts only pull requests cannot take an automation push, and no
// retry clears that rule. Publish the commit on a release branch and open the pull request the
// tap asks for. The tap is not current until a human squashes it, so say exactly that and stop.
export function protectedDefaultBranch(error) {
  const text = [error?.stderr, error?.stdout, error?.message].filter(Boolean).join('\n');
  return /GH013|repository rule violat/i.test(text) || /must be made through a pull request/i.test(text) || /protected branch/i.test(text);
}
export function tapReleaseBranch(version) { return `release/shards-${version}`; }
export function tapPullRequestBody({ version, branch, tap }) {
  return [
    `Writes the shards ${version} formula and cask from the published release, as \`scripts/release/publish.mjs tap\` renders them.`,
    '',
    `Pushed by the release workflow on \`${branch}\` because \`${tap}\` main accepts only pull requests.`,
    'Squash-merge to make the tap serve this version; a rerun of the publisher then reports the tap as current.',
  ].join('\n');
}
export function handOffTapPullRequest({ tap, version, branch, git, runner = run, auth = { ...process.env, GH_TOKEN: process.env.HOMEBREW_TAP_TOKEN } }) {
  git(['push', '--force', 'origin', `HEAD:refs/heads/${branch}`]);
  const gh = args => runner('gh', args, { env: auth, stdio: ['ignore', 'pipe', 'pipe'] });
  const open = JSON.parse(gh(['pr', 'list', '--repo', tap, '--head', branch, '--state', 'open', '--json', 'url']));
  let url = open?.[0]?.url;
  if (!url) {
    try {
      url = gh(['pr', 'create', '--repo', tap, '--base', 'main', '--head', branch, '--title', `chore: release shards ${version}`, '--body', tapPullRequestBody({ version, branch, tap })]).trim();
    } catch (error) {
      const line = String(error?.stderr ?? error?.message ?? error).trim().split('\n').pop();
      throw new Error(`${tap} main accepts only pull requests and the publisher could not open one (${line}); open it from https://github.com/${tap}/compare/main...${branch}?expand=1`);
    }
  }
  if (process.env.GITHUB_STEP_SUMMARY)
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `**The tap is not current.** \`${tap}\` main accepts only pull requests, so shards ${version} is published on \`${branch}\` and awaits a squash merge: ${url}\n`);
  throw new Error(`shards ${version} is published, but the tap is not current: squash-merge ${url} and re-run this job`);
}
// The main push must capture stderr: `run()` inherits it by default, so a ruleset rejection would
// arrive with `error.stderr === null` and be misread as a retryable race.
export function pushTapCommit({ git, tap, version, branch = tapReleaseBranch(version), runner }) {
  try { git(['push', 'origin', 'HEAD:main'], { stdio: ['ignore', 'pipe', 'pipe'] }); }
  catch (error) {
    if (!protectedDefaultBranch(error)) { error.pushRejected = true; throw error; }
    return handOffTapPullRequest({ tap, version, branch, git, runner });
  }
  return 'tap updated';
}
function publishTapAttempt({ manifest, repo, tap }) {
  const temp = mkdtempSync(join(tmpdir(), 'shards-tap-publish-'));
  const env = { ...process.env, GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'http.https://github.com/.extraheader', GIT_CONFIG_VALUE_0: `AUTHORIZATION: basic ${Buffer.from(`x-access-token:${process.env.HOMEBREW_TAP_TOKEN}`).toString('base64')}` };
  const checkout = join(temp, 'tap'), payload = join(temp, 'payload');
  run('git', ['clone', '--depth', '1', `https://github.com/${tap}.git`, checkout], { env });
  const readExisting = path => existsSync(join(checkout, path)) ? readFileSync(join(checkout, path), 'utf8') : undefined;
  registeredFor(JSON.parse(readExisting('packages.json') ?? 'null'), repo, TAP_PACKAGES.map(pkg => pkg.token));
  const current = tapVersion(readExisting('Formula/shards-cli.rb'), readExisting('Casks/shards.rb'));
  if (current === manifest.version) return `tap already at ${manifest.version}`;
  if (!stableMayAdvance(manifest.version, current) || !stableMayAdvance(manifest.version, newestPublishedStable(repo)))
    return 'newer stable version exists; tap unchanged';
  const { files } = renderTap({ manifest, releaseRepository: repo, tapRepository: tap, outputDir: payload, requireLinux: true });
  for (const file of files) {
    mkdirSync(join(checkout, file, '..'), { recursive: true });
    copyFileSync(join(payload, file), join(checkout, file));
  }
  const git = (args, options = {}) => run('git', args, { cwd: checkout, env, ...options });
  git(['add', '--', ...files]);
  if (!git(['diff', '--cached', '--name-only']).trim()) return 'tap already current';
  git(['-c', 'user.name=github-actions[bot]', '-c', 'user.email=41898282+github-actions[bot]@users.noreply.github.com', 'commit', '-m', `chore: release shards ${manifest.version}`]);
  return pushTapCommit({ git, tap, version: manifest.version });
}
main(import.meta.url, () => {
  const [command, directory, dist] = process.argv.slice(2);
  if (command === 'plan') {
    invariant(/^v\d+\.\d+\.\d+(-(?:[0-9A-Za-z-]+\.)*[0-9A-Za-z-]+)?$/.test(directory ?? ''), 'use publish.mjs plan TAG [DIST]');
    const payloads = dist ? verifyManifest(dist).artifacts : [];
    console.log(JSON.stringify(planRelease({ repo: repository(loadConfig().release_repository), tag: directory, prerelease: directory.includes('-'), payloads })));
    return;
  }
  invariant(['verify', 'release', 'tap'].includes(command) && directory, 'use publish.mjs verify|release|tap DIST');
  const options = { directory, runId: process.env.CANDIDATE_RUN_ID, expectedSha: process.env.CANDIDATE_SHA, manifestHash: process.env.CANDIDATE_MANIFEST_HASH, checks: JSON.parse(process.env.CANDIDATE_CHECKS ?? '{}') };
  if (command === 'verify') {
    const { manifest } = validateCandidate(options);
    const paths = [...manifest.artifacts.map(a => a.filename), 'release-manifest.json', 'SHA256SUMS'].map(name => join(resolve(directory), name)).join('\n');
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `subjects<<SHARDS_SUBJECTS\n${paths}\nSHARDS_SUBJECTS\n`);
    console.log(paths);
  } else console.log(JSON.stringify(command === 'tap' ? publishTap(directory) : publishRelease(options)));
});
