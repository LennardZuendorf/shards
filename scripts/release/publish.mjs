import { appendFileSync, lstatSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { ROOT, invariant, main, repository, run, sha256, version } from './common.mjs';
import { loadConfig } from './config.mjs';
import { verifyManifest } from './manifest.mjs';
import { packageVersion } from './version.mjs';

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
export function versionAtTag(repo, tag, { runner = run } = {}) {
  let raw;
  try {
    raw = runner('gh', ['api', `repos/${repo}/contents/Cargo.toml?ref=${tag}`, '-H', 'Accept: application/vnd.github.raw'], { stdio: ['ignore', 'pipe', 'pipe'] });
  } catch (error) {
    // The root Cargo.toml exists at every commit in this repo, so a 404 on this path can only mean the ref is absent.
    if (/\bHTTP 404\b/.test(String(error.stderr))) return null;
    throw error;
  }
  const version = packageVersion(raw);
  invariant(version !== undefined, `Cargo.toml at ${tag} carries no [package] version`);
  return version;
}
export function planRelease({ repo, tag, prerelease, payloads = [], lookup = releaseFor, tagVersion = versionAtTag }) {
  let assets = [];
  try {
    const versionAt = tagVersion(repo, tag);
    if (versionAt !== null && `v${versionAt}` !== tag)
      throw new Error(`tag ${tag} carries v${versionAt} (Cargo.toml [package].version at that tag); the release workflow refuses this tag in preflight, so no candidate run can exist and nothing can be published for it`);
    const release = lookup(repo, tag);
    assets = release?.assets.map(asset => asset.name) ?? [];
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
// The shared tap is protected: only its own reconciler writes it. Once the release is public, tell
// the tap which project released; it renders and merges the formula itself. A failed notification
// fails the step, because the release would otherwise be public with a stale tap.
export async function notifyTap({ token = process.env.HOMEBREW_TAP_TOKEN, runner = run, log = line => console.log(line), serves = tapServes, sleep = ms => new Promise(resolve => setTimeout(resolve, ms)) } = {}) {
  if (!token) {
    log('::error::HOMEBREW_TAP_TOKEN is not set; the release is public but the tap was not notified. Add the secret and re-run this job.');
    throw new Error('HOMEBREW_TAP_TOKEN is not set');
  }
  // Both repositories come from release/config.json: naming them here as well meant a rename would
  // have to be found in two places, and the dispatch would quietly target the wrong tap.
  const config = loadConfig();
  try {
    runner('gh', ['api', `repos/${config.tap_repository}/dispatches`, '-f', 'event_type=release', '-f', `client_payload[project]=${config.release_repository}`], { env: { ...process.env, GH_TOKEN: token } });
  } catch {
    log('::error::tap dispatch failed; the release is public but the tap was not notified. Re-run this job.');
    throw new Error('tap dispatch failed');
  }
  // A dispatch being accepted is not the tap serving the version: the reconciler still has to
  // render, open its auto-merging PR and merge it. Without this wait the step goes green while
  // `brew install` keeps handing out the previous release — the same "current" claim this pipeline
  // spent three releases learning not to make.
  const version = process.env.GITHUB_REF_NAME?.replace(/^v/, '');
  invariant(version, 'notify needs GITHUB_REF_NAME to know which version to expect');
  await waitForTap({ repo: config.tap_repository, version, serves, sleep, log });
  return `tap serves ${version}`;
}
// The tap's reconciler opens an auto-merging PR; give it time to land, then fail loudly rather
// than claim a tap update nobody confirmed.
export async function waitForTap({ repo, version, attempts = 20, delayMs = 30000, serves: probe, sleep }) {
  for (let attempt = 1; attempt <= attempts; attempt++) {
    if (probe(repo, version)) return `tap serves ${version}`;
    if (attempt < attempts) await sleep(delayMs);
  }
  throw new Error(`the tap does not serve ${version} yet; the release is public and the reconciler run in ${repo} needs looking at`);
}
export function tapServes(repo, version, { runner = run, token = process.env.HOMEBREW_TAP_TOKEN } = {}) {
  const raw = runner('gh', ['api', `repos/${repo}/contents/Casks/shards.rb`, '-H', 'Accept: application/vnd.github.raw'], { env: { ...process.env, GH_TOKEN: token }, stdio: ['ignore', 'pipe', 'inherit'] });
  return new RegExp(`^\\s*version "${version.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}"\\s*$`, 'm').test(raw);
}
main(import.meta.url, async () => {
  const [command, directory, dist] = process.argv.slice(2);
  if (command === 'plan') {
    invariant(/^v\d+\.\d+\.\d+(-(?:[0-9A-Za-z-]+\.)*[0-9A-Za-z-]+)?$/.test(directory ?? ''), 'use publish.mjs plan TAG [DIST]');
    const payloads = dist ? verifyManifest(dist).artifacts : [];
    console.log(JSON.stringify(planRelease({ repo: repository(loadConfig().release_repository), tag: directory, prerelease: directory.includes('-'), payloads })));
    return;
  }
  if (command === 'notify') { console.log(await notifyTap()); return; }
  invariant(['verify', 'release'].includes(command) && directory, 'use publish.mjs verify|release DIST, or notify');
  const options = { directory, runId: process.env.CANDIDATE_RUN_ID, expectedSha: process.env.CANDIDATE_SHA, manifestHash: process.env.CANDIDATE_MANIFEST_HASH, checks: JSON.parse(process.env.CANDIDATE_CHECKS ?? '{}') };
  if (command === 'verify') {
    const { manifest } = validateCandidate(options);
    const paths = [...manifest.artifacts.map(a => a.filename), 'release-manifest.json', 'SHA256SUMS'].map(name => join(resolve(directory), name)).join('\n');
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `subjects<<SHARDS_SUBJECTS\n${paths}\nSHARDS_SUBJECTS\n`);
    console.log(paths);
  } else console.log(JSON.stringify(publishRelease(options)));
});
