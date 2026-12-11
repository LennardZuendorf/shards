import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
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
const categories = ['operation', 'input', 'result'];
const digest = /^[a-f0-9]{64}$/;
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

export function verifyUpgradeCoverage(manifest: Manifest, receipts: Receipt[], predecessors: Map<string, string>) {
  const valid = receipts.filter(r => useful(r) && (!manifest.source_sha ||
    (/^[a-f0-9]{40}$/.test(r.old.sourceSha ?? '') && /^[a-f0-9]{40}$/.test(r.next.sourceSha ?? ''))));
  const archives = manifest.artifacts.filter(a => a.variant === 'cli');
  assert(archives.length > 0, 'manifest has no CLI targets');
  for (const archive of archives) {
    const target = archive.target;
    const history = valid.filter(r => r.next.target === target);
    const candidate = history.filter(r => r.next.version === manifest.version && r.next.archiveSha256 === archive.sha256 && (!manifest.source_sha || r.next.sourceSha === manifest.source_sha));
    const compatible = candidate.filter(common);
    const predecessor = predecessors.get(target);
    if (predecessor) {
      assert(candidate.some(r => r.old.archiveSha256 === predecessor && (common(r) || refusal(r))),
        target + ': missing check against the published predecessor');
    }
    const compatiblePredecessor = predecessor && compatible.some(r => r.old.archiveSha256 === predecessor);
    const applicable = compatible.filter(r => compatiblePredecessor ? r.old.archiveSha256 === predecessor :
      // Crossing a major/protocol boundary may require a separately sourced compatible peer.
      predecessor || r.provenance === 'bootstrap');
    assert(applicable.length, target + ': missing compatible installed candidate or first-family bootstrap');
    for (const scenario of ['major-mismatch', 'protocol-mismatch']) {
      assert(candidate.some(r => r.kind === scenario && refusal(r)), target + ': missing installed recovery for ' + scenario);
    }
    for (const category of categories) {
      const current = applicable.some(r => r.added!.includes(category));
      const pairs = current ? applicable : history.filter(r => common(r) && applicable.some(c =>
        r.protocols[1] === c.protocols[1] && r.next.version.split('.')[0] === c.next.version.split('.')[0]));
      assert(pairs.some(r => r.proofs?.[category]?.some(id => typeof id === 'string' && id.length)),
        target + ': missing real ' + category + ' skew' + (current ? ' against this candidate' : ''));
    }
    const desktop = manifest.artifacts.find(a => a.variant === 'desktop' && a.target === target);
    if (desktop) {
      assert(applicable.some(r => {
        const d = r.desktop;
        return d?.sha256 === desktop.sha256 && d.version === manifest.version && d.target === target
          && d.oldPid === r.daemonPids[0] && d.newPid === r.daemonPids[1] && Number.isInteger(d.appPid) && d.appPid > 0
          && d.commonRead === true && d.commonWrite === true && d.reconnect === true;
      }), target + ': missing native desktop read/write/reconnect for the candidate DMG');
    }
  }
}

function gh(args: string[]) {
  return execFileSync('gh', args, { encoding: 'utf8', timeout: 90_000, maxBuffer: 32 * 1024 * 1024 });
}
function api(path: string) { return JSON.parse(gh(['api', path])); }
function pages(path: string): any[] { return JSON.parse(gh(['api', '--paginate', '--slurp', path])).flat(); }

function receiptsFromActions(repo: string, branch: string, targets: string[], directory: string) {
  const receipts: Receipt[] = [], trusted = new Map<number, boolean>();
  for (const target of targets) {
    for (const scenario of ['compatible', 'major-mismatch', 'protocol-mismatch', 'predecessor-mismatch']) {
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
function previousArchives(repo: string, manifest: Manifest, directory: string) {
  const required = new Set(manifest.artifacts.filter(a => a.variant === 'cli').map(a => a.target));
  const result = new Map<string, string>();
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
      if (asset.variant !== 'cli' || !required.has(asset.target) || result.has(asset.target) || !asset.evidence?.includes('daemon-package')) continue;
      assert(digest.test(asset.sha256));
      result.set(asset.target, asset.sha256);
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
    verifyUpgradeCoverage(manifest, receipts, previousArchives(repo, manifest, directory));
    console.log('Verified native upgrade receipts for ' + manifest.version);
  } finally { rmSync(directory, { recursive: true, force: true }); }
}
