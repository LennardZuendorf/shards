import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

interface Payload { variant: string, target: string, sha256: string, evidence?: string[] }
interface Manifest { version: string, source_sha?: string, artifacts: Payload[] }
interface Peer { version: string, target: string, archiveSha256: string, sourceSha?: string }
interface Ui { version: string, target: string, sha256: string, appPid: number, oldPid: number, newPid: number,
  commonRead: boolean, commonWrite: boolean, reconnect: boolean }
interface Receipt {
  schema: number, kind: string, provenance: string, old: Peer, next: Peer, protocols: number[], daemonPids: number[],
  calls?: number, dropped?: number, desktop?: Ui, added?: string[], proofs?: Record<string, string[]>
}
export interface Predecessor { archiveSha256: string, version?: string, daemon: boolean }
export interface UpgradeCoverage { gaps: string[], notApplicable: string[] }
const categories = ['operation', 'input', 'result'];
const digest = /^[a-f0-9]{64}$/;
const noDaemonReason = 'no daemon package exists before 0.6.0';
function useful(r: Receipt): boolean {
  return r.schema === 1 && !!r.old && !!r.next && r.old.target === r.next.target
    && digest.test(r.old.archiveSha256) && digest.test(r.next.archiveSha256)
    && r.old.archiveSha256 !== r.next.archiveSha256
    && (r.old.version !== r.next.version || r.kind === 'protocol-mismatch' || r.kind === 'predecessor-mismatch')
    && Array.isArray(r.protocols) && r.protocols.length === 2 && r.protocols.every(p => Number.isInteger(p) && p > 0)
    && Array.isArray(r.daemonPids) && r.daemonPids.length === 2 && r.daemonPids.every(p => Number.isInteger(p) && p > 0)
    && r.daemonPids[0] !== r.daemonPids[1];
}
function majorChange(r: Receipt) { return r.old.version.split('.')[0] !== r.next.version.split('.')[0]; }
function protocolChange(r: Receipt) { return r.protocols[0] !== r.protocols[1]; }
function common(r: Receipt) {
  return r.kind === 'staged-tools-upgrade' && !majorChange(r) && !protocolChange(r)
    && r.calls === 2 && r.dropped === 1 && Array.isArray(r.added);
}
function refusal(r: Receipt) {
  return (r.kind === 'major-mismatch' && majorChange(r) && !protocolChange(r))
    || (r.kind === 'protocol-mismatch' && protocolChange(r) && !majorChange(r))
    || (r.kind === 'predecessor-mismatch' && (majorChange(r) || protocolChange(r)));
}

function predecessorFor(value: string | Predecessor | undefined): Predecessor | undefined {
  if (value === undefined) return undefined;
  return typeof value === 'string' ? { archiveSha256: value, daemon: true } : value;
}
function desktopProved(r: Receipt, desktop: Payload, manifest: Manifest, target: string) {
  const d = r.desktop;
  return d?.sha256 === desktop.sha256 && d.version === manifest.version && d.target === target
    && d.oldPid === r.daemonPids[0] && d.newPid === r.daemonPids[1] && Number.isInteger(d.appPid) && d.appPid > 0
    && d.commonRead === true && d.commonWrite === true && d.reconnect === true;
}
function predecessorLabel(predecessor: Predecessor) {
  return (predecessor.version ? 'v' + predecessor.version + ' (' : '')
    + predecessor.archiveSha256.slice(0, 12) + '…' + (predecessor.version ? ')' : '');
}

/**
 * Every unmet promotion requirement, in target order, instead of the first one. A release gate
 * that needs several manual acceptance runs must say which receipts are missing: the operator
 * otherwise reads a single terse line and reverse-engineers the rest of the matrix from here.
 *
 * A newest published predecessor whose manifest carries no daemon-package evidence is a
 * first-daemon family boundary: incompatible-peer and additive-skew receipts cannot exist
 * before any daemon package was published. That boundary derives from manifest evidence, so
 * publishing a daemon-bearing predecessor re-arms the full matrix without a flag or date.
 */
export function upgradeCoverage(manifest: Manifest, receipts: Receipt[],
  predecessors: Map<string, string | Predecessor>): UpgradeCoverage {
  const valid = receipts.filter(r => useful(r) && (!manifest.source_sha ||
    (/^[a-f0-9]{40}$/.test(r.old.sourceSha ?? '') && /^[a-f0-9]{40}$/.test(r.next.sourceSha ?? ''))));
  const archives = manifest.artifacts.filter(a => a.variant === 'cli');
  if (!archives.length) return { gaps: ['manifest has no CLI targets'], notApplicable: [] };
  const gaps: string[] = [], notApplicable: string[] = [];
  for (const archive of archives) {
    const target = archive.target;
    const history = valid.filter(r => r.next.target === target);
    const candidate = history.filter(r => r.next.version === manifest.version && r.next.archiveSha256 === archive.sha256 && (!manifest.source_sha || r.next.sourceSha === manifest.source_sha));
    const compatible = candidate.filter(common);
    const predecessor = predecessorFor(predecessors.get(target));
    const desktop = manifest.artifacts.find(a => a.variant === 'desktop' && a.target === target);
    if (predecessor && !predecessor.daemon) {
      const migrations = candidate.filter(r => r.kind === 'migration' && r.old.archiveSha256 === predecessor.archiveSha256);
      if (!migrations.length) {
        gaps.push(target + ': missing the migration receipt from the published daemonless predecessor '
          + predecessor.archiveSha256.slice(0, 12) + '… to the candidate daemon');
      }
      for (const scenario of ['major-mismatch', 'protocol-mismatch']) {
        notApplicable.push(target + ': NOT-APPLICABLE ' + scenario + ' — ' + noDaemonReason
          + ' (published predecessor ' + predecessorLabel(predecessor) + ' has no daemon package)');
      }
      for (const category of categories) {
        notApplicable.push(target + ': NOT-APPLICABLE ' + category + ' skew — ' + noDaemonReason
          + ' (published predecessor ' + predecessorLabel(predecessor) + ' has no daemon package)');
      }
      if (desktop && !migrations.some(r => desktopProved(r, desktop, manifest, target))) {
        gaps.push(target + ': missing the native desktop read/write/reconnect receipt for the candidate DMG ' + desktop.sha256.slice(0, 12) + '…');
      }
      continue;
    }
    if (predecessor) {
      if (!candidate.some(r => r.old.archiveSha256 === predecessor.archiveSha256 && (common(r) || refusal(r)))) {
        gaps.push(target + ': missing a compatible or refusal receipt against the published predecessor ' + predecessor.archiveSha256.slice(0, 12) + '…');
      }
    }
    const compatiblePredecessor = predecessor && compatible.some(r => r.old.archiveSha256 === predecessor.archiveSha256);
    const applicable = compatible.filter(r => compatiblePredecessor ? r.old.archiveSha256 === predecessor.archiveSha256 :
      // Crossing a major/protocol boundary may require a separately sourced compatible peer.
      predecessor || r.provenance === 'bootstrap');
    if (!applicable.length) {
      gaps.push(target + ': missing a compatible installed candidate receipt (or a first-family bootstrap one) for ' + archive.sha256.slice(0, 12) + '…');
    }
    for (const scenario of ['major-mismatch', 'protocol-mismatch']) {
      if (!candidate.some(r => r.kind === scenario && refusal(r))) {
        gaps.push(target + ': missing the installed recovery receipt for ' + scenario);
      }
    }
    for (const category of categories) {
      const current = applicable.some(r => r.added!.includes(category));
      const pairs = current ? applicable : history.filter(r => common(r) && applicable.some(c =>
        r.protocols[1] === c.protocols[1] && r.next.version.split('.')[0] === c.next.version.split('.')[0]));
      if (!pairs.some(r => r.proofs?.[category]?.some(id => typeof id === 'string' && id.length))) {
        gaps.push(target + ': missing a real ' + category + ' skew receipt' + (current ? ' against this candidate' : ' on a compatible pair'));
      }
    }
    if (desktop && !applicable.some(r => desktopProved(r, desktop, manifest, target))) {
      gaps.push(target + ': missing the native desktop read/write/reconnect receipt for the candidate DMG ' + desktop.sha256.slice(0, 12) + '…');
    }
  }
  return { gaps, notApplicable };
}

export function upgradeCoverageGaps(manifest: Manifest, receipts: Receipt[], predecessors: Map<string, string | Predecessor>): string[] {
  return upgradeCoverage(manifest, receipts, predecessors).gaps;
}

export function verifyUpgradeCoverage(manifest: Manifest, receipts: Receipt[], predecessors: Map<string, string | Predecessor>) {
  const coverage = upgradeCoverage(manifest, receipts, predecessors);
  for (const row of coverage.notApplicable) console.log(row);
  if (coverage.gaps.length) throw new Error('upgrade evidence is incomplete:\n' + coverage.gaps.map(gap => ' - ' + gap).join('\n'));
}

function gh(args: string[]) {
  return execFileSync('gh', args, { encoding: 'utf8', timeout: 90_000, maxBuffer: 32 * 1024 * 1024 });
}
function api(path: string) { return JSON.parse(gh(['api', path])); }
function pages(path: string): any[] { return JSON.parse(gh(['api', '--paginate', '--slurp', path])).flat(); }

function receiptsFromActions(repo: string, branch: string, targets: string[], directory: string) {
  const receipts: Receipt[] = [], trusted = new Map<number, boolean>();
  for (const target of targets) {
    for (const scenario of ['compatible', 'migration', 'major-mismatch', 'protocol-mismatch', 'predecessor-mismatch']) {
      const name = 'daemon-upgrade-' + target + '-' + scenario;
      const artifacts = pages('repos/' + repo + '/actions/artifacts?per_page=100&name=' + encodeURIComponent(name)).flatMap(p => p.artifacts);
      for (const artifact of artifacts) {
        if (artifact.expired || artifact.name !== name || !artifact.workflow_run?.id) continue;
        const id: number = artifact.workflow_run.id;
        if (!trusted.has(id)) {
          const run = api('repos/' + repo + '/actions/runs/' + id);
          let ok = run.path === '.github/workflows/daemon-upgrade.yml' && run.head_branch === branch
            && run.head_repository?.full_name === repo && run.event === 'workflow_dispatch' && run.conclusion === 'success';
          if (ok) {
            // Receipt producer code must still be reachable on the trusted default branch.
            try { execFileSync('git', ['merge-base', '--is-ancestor', run.head_sha, 'HEAD']); } catch { ok = false; }
          }
          trusted.set(id, ok);
        }
        if (!trusted.get(id)) continue;
        assert(artifact.size_in_bytes < 4 * 1024 * 1024, 'oversize daemon upgrade receipt');
        const zip = join(directory, 'receipt.zip');
        writeFileSync(zip, execFileSync('gh', ['api', 'repos/' + repo + '/actions/artifacts/' + artifact.id + '/zip'], { timeout: 60_000, maxBuffer: 4 * 1024 * 1024 }));
        const receipt: Receipt = JSON.parse(execFileSync('unzip', ['-p', zip, 'daemon-upgrade.json'], { encoding: 'utf8', maxBuffer: 512 * 1024 }));
        const reported = receipt.kind === 'staged-tools-upgrade' ? 'compatible' : receipt.kind;
        if (useful(receipt) && receipt.next.target === target && reported === scenario) receipts.push(receipt);
      }
    }
  }
  return receipts;
}

// Sort SemVer identifiers numerically where appropriate. Release refs are validated by the
// existing release tooling; a prerelease predecessor must be from the candidate's channel.
function compareVersions(left: string, right: string) {
  const [a, ...suffixA] = left.split('-'), [b, ...suffixB] = right.split('-');
  const cmp = (x: bigint, y: bigint) => x < y ? -1 : x > y ? 1 : 0;
  const core = a.split('.').map(BigInt), other = b.split('.').map(BigInt);
  for (const [i, x] of core.entries()) if (x !== other[i]) return cmp(x, other[i]);
  if (!suffixA.length || !suffixB.length) return Number(!suffixA.length) - Number(!suffixB.length);
  const x = suffixA.join('-').split('.'), y = suffixB.join('-').split('.');
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    if (x[i] === y[i]) continue;
    const nx = /^\d+$/.test(x[i]), ny = /^\d+$/.test(y[i]);
    if (nx && ny) return cmp(BigInt(x[i]), BigInt(y[i]));
    if (nx !== ny) return nx ? -1 : 1;
    return x[i] < y[i] ? -1 : 1;
  }
  return x.length - y.length;
}
// The newest published predecessor for each CLI target, regardless of whether its archive
// contained a daemon. Promotion derives the first-daemon family boundary from the published
// manifest's evidence: a daemon-bearing predecessor re-arms the full compatibility matrix.
function previousReleases(repo: string, manifest: Manifest, directory: string) {
  const required = new Set(manifest.artifacts.filter(a => a.variant === 'cli').map(a => a.target));
  const result = new Map<string, Predecessor>();
  const releases = pages('repos/' + repo + '/releases?per_page=100').filter(r =>
    !r.draft && r.prerelease === manifest.version.includes('-') && /^v\d+\.\d+\.\d+(?:-[\w.-]+)?$/.test(r.tag_name)
    && compareVersions(r.tag_name.slice(1), manifest.version) < 0
  ).sort((a, b) => compareVersions(b.tag_name.slice(1), a.tag_name.slice(1)));
  for (const release of releases) {
    if (!release.assets.some((a: {name: string}) => a.name === 'release-manifest.json')) continue;
    gh(['release', 'download', release.tag_name, '--repo', repo, '--pattern', 'release-manifest.json', '--dir', directory, '--clobber']);
    const old = JSON.parse(readFileSync(join(directory, 'release-manifest.json'), 'utf8'));
    assert.equal(old.tag, release.tag_name);
    for (const asset of old.artifacts as Payload[]) {
      if (asset.variant !== 'cli' || !required.has(asset.target) || result.has(asset.target)) continue;
      assert(digest.test(asset.sha256));
      result.set(asset.target, { archiveSha256: asset.sha256,
        version: release.tag_name.slice(1), daemon: asset.evidence?.includes('daemon-package') === true });
    }
    if (result.size === required.size) break;
  }
  return result;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const manifest: Manifest = JSON.parse(readFileSync(process.argv[2], 'utf8'));
  assert(/^[a-f0-9]{40}$/.test(manifest.source_sha ?? ''), 'candidate manifest must record its source commit');
  const repo = process.env.GITHUB_REPOSITORY;
  assert(repo && /^[\w.-]+\/[\w.-]+$/.test(repo), 'expected a GitHub repository');
  const directory = mkdtempSync(join(tmpdir(), 'shards-upgrade-proof-'));
  try {
    const branch = api('repos/' + repo).default_branch;
    const targets = manifest.artifacts.filter(a => a.variant === 'cli').map(a => a.target);
    const receipts = receiptsFromActions(repo, branch, targets, directory);
    const coverage = upgradeCoverage(manifest, receipts, previousReleases(repo, manifest, directory));
    for (const row of coverage.notApplicable) console.log(row);
    if (coverage.gaps.length) {
      const message = 'upgrade evidence is incomplete:\n' + coverage.gaps.map(gap => ' - ' + gap).join('\n');
      const hint = 'Dispatch Daemon upgrade acceptance (daemon-upgrade.yml) on ' + branch + ' once per missing line'
        + (process.env.GITHUB_RUN_ID ? ', with new_run=' + process.env.GITHUB_RUN_ID : '')
        + ', then re-run only the failed upgrade-proof job. See docs/releases.md, "Verify daemon upgrades".';
      console.error('Cannot promote ' + manifest.version + ': ' + message + '\n' + hint);
      if (process.env.GITHUB_STEP_SUMMARY) {
        const notApplicable = coverage.notApplicable.length
          ? '\n\nNot applicable at this first-daemon family boundary:\n\n'
            + coverage.notApplicable.map(row => '- ' + row).join('\n') : '';
        appendFileSync(process.env.GITHUB_STEP_SUMMARY,
          '## Upgrade evidence is incomplete for ' + manifest.version + '\n\n'
          + 'Nothing was published. The guard is missing these receipts:\n\n'
          + coverage.gaps.map(gap => '- ' + gap).join('\n')
          + notApplicable + '\n\n' + hint + '\n');
      }
      process.exitCode = 1;
    }
    if (!process.exitCode) console.log('Verified native upgrade receipts for ' + manifest.version);
  } finally { rmSync(directory, { recursive: true, force: true }); }
}
