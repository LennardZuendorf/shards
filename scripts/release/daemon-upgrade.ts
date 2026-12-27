// Run with Node 24+: node scripts/release/daemon-upgrade.ts OLD_BIN NEW_BIN
// Alternatively pass tools archives with SHARDS_UPGRADE_OLD_SHA256 and
// SHARDS_UPGRADE_NEW_SHA256 set to independently recorded digests. Optional arguments:
// compatible|migration|single-build-rehearsal|major-mismatch|protocol-mismatch|predecessor-mismatch,
// feature-fixture.json.
// This runner stages the tools installation; native desktop acceptance runs separately.
import assert from 'node:assert/strict';
import { parseArchiveName } from './archive-name.ts';
import { checkFeatureSkew, featureFixture } from './daemon-upgrade-features.ts';
import { startDesktopUpgrade } from './daemon-upgrade-desktop.ts';
import { execFile, spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { chmod, copyFile, lstat, mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile } from 'node:fs/promises';
import { createServer, request } from 'node:http';
import type { AddressInfo } from 'node:net';
import { userInfo } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const config = await import(new URL('./config.mjs', import.meta.url).href) as { TARGETS: readonly string[] };
const tools = ['shards', 'shards-mcp', 'shards-daemon'] as const;
type Env = NodeJS.ProcessEnv;

type Input = { bin: string, archive?: string, archiveSha256?: string, target?: string, expectedVersion?: string, sourceSha?: string, sourceRef?: string };

async function hashFile(path: string) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest('hex');
}

async function installation(path: string, destination: string, expectedHash?: string,
  options: { allowDaemonless?: boolean } = {}): Promise<Input> {
  const absolute = await realpath(path);
  if ((await lstat(absolute)).isDirectory()) return { bin: absolute };
  assert.match(expectedHash ?? '', /^[0-9a-f]{64}$/, 'supply a trusted archive SHA-256 for each archive');
  const hash = await hashFile(absolute);
  assert.equal(hash, expectedHash, 'archive digest does not match');
  // Name parsed against config.TARGETS, not a hand-written list: the list here named three
  // targets and left out aarch64-unknown-linux-gnu, so the first arm64 Linux release archive
  // was rejected as "unrecognized" after the tag had already been cut.
  const { version: expectedVersion, target } = parseArchiveName(basename(absolute), config.TARGETS);
  const verifier = await import(new URL('./verify.mjs', import.meta.url).href) as {
    assertNativeTarget(target: string): void;
    extractArchive(archive: string, destination: string): string;
    verifyArchitecture(path: string, target: string): void;
  };
  verifier.assertNativeTarget(target);
  const bin = join(verifier.extractArchive(absolute, destination), 'bin');
  const present: string[] = [];
  for (const name of tools) {
    try { await lstat(join(bin, name)); present.push(name); }
    catch (error) { if ((error as { code?: string }).code !== 'ENOENT') throw error; }
  }
  assert(present.includes('shards'), 'archive is missing bin/shards');
  if (!options.allowDaemonless) {
    for (const name of tools) assert(present.includes(name), 'archive is missing bin/' + name);
  } else {
    assert(!present.includes('shards-daemon'), 'migration predecessor must be a daemonless package');
  }
  for (const name of present) verifier.verifyArchitecture(join(bin, name), target);
  return { bin, archive: absolute, archiveSha256: hash, target, expectedVersion };
}

async function identify(input: Input) {
  const { bin } = input;
  const version = (await exec(join(bin, 'shards'), ['--version'], { env: { PATH: '/usr/bin:/bin' }, timeout: 5000 })).stdout.trim();
  assert.match(version, /^\d+\.\d+\.\d+(?:[-+][\w.-]+)?$/);
  if (input.expectedVersion) assert.equal(version, input.expectedVersion);
  const binaries: Record<string, string> = {};
  for (const name of tools) {
    try { binaries[name] = await hashFile(join(bin, name)); }
    catch (error) { if ((error as { code?: string }).code !== 'ENOENT') throw error; }
  }
  return { ...input, version, binaries };
}

async function install(source: string, dest: string) {
  // Replace directory entries rather than truncating a mapped executable.
  for (const tool of tools) {
    const path = join(dest, tool);
    await copyFile(join(source, tool), path + '.new');
    await chmod(path + '.new', 0o755);
    await rename(path + '.new', path);
  }
}

async function until<T>(probe: () => Promise<T | undefined>, description: string) {
  const deadline = Date.now() + 8_000;
  do {
    const result = await probe();
    if (result !== undefined) return result;
    await delay(25);
  } while (Date.now() < deadline);
  throw new Error('Timed out waiting for ' + description);
}

// Keep the JSON-RPC connection open across the on-disk executable replacement.
class Mcp {
  private child: ChildProcessWithoutNullStreams;
  private nextId = 0;
  private lines: AsyncIterableIterator<string>;
  constructor(bin: string, env: Env) {
    this.child = spawn(join(bin, 'shards-mcp'), [], { env, stdio: 'pipe' });
    this.child.stderr.resume();
    this.lines = createInterface({ input: this.child.stdout })[Symbol.asyncIterator]();
  }
  async call(method: string, params: object) {
    const id = ++this.nextId;
    this.child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    const timer = setTimeout(() => this.child.kill(), 12_000);
    try {
      for (;;) {
        const { done, value } = await this.lines.next();
        assert(!done, 'MCP connection closed before reply');
        const reply = JSON.parse(value);
        if (!('id' in reply)) continue;
        assert.equal(reply.id, id, 'unexpected duplicate or out-of-order MCP reply');
        return reply;
      }
    } finally { clearTimeout(timer); }
  }
  async init() {
    const reply = await this.call('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'upgrade-test', version: '1' } });
    assert(reply.result?.protocolVersion, 'MCP initialize: ' + JSON.stringify(reply.error));
    this.child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
  }
  tool(name: string, args: object) {
    return this.call('tools/call', { name, arguments: args });
  }
  close() {
    this.child.stdin.end();
    this.child.kill();
  }
}

async function restricted(bin: string, env: Env) {
  const mcp = new Mcp(bin, { ...env, SHARDS_MCP_TOOLS: 'memory' });
  try {
    await mcp.init();
    const tools = (await mcp.call('tools/list', {})).result.tools as { name: string }[];
    assert(tools.length > 0 && !tools.some(t => t.name === 'shards_note_new'));
    const direct = await mcp.tool('shards_note_new', { title: 'forbidden-marker' });
    assert(direct.error || direct.result?.isError, 'excluded operation was admitted');
  } finally { mcp.close(); }
}

// This localhost relay only forwards to the disposable daemon's authenticated loopback
// listener. Preserve its guard headers and tokens. Drop the selected response AFTER
// upstream completion so this is a committed lost reply, rather than a simulated error.
async function relay(origin: URL) {
  assert.equal(origin.hostname, '127.0.0.1');
  let drop = false;
  let calls = 0;
  let dropped = 0;
  let capture = false;
  let readInvocation: Record<string, unknown> | undefined;
  const server = createServer((incoming, outgoing) => {
    const path = incoming.url ?? '/';
    const isAppend = incoming.method === 'POST' && path.split('?')[0] === '/api/call/shards_note_append';
    if (isAppend) calls++;
    if (capture && incoming.method === 'POST' && path.split('?')[0] === '/api/call/cli.v1') {
      capture = false;
      assert(Number(incoming.headers['content-length']) < 16_384, 'expected a small read descriptor');
      const chunks: Buffer[] = [];
      incoming.on('data', chunk => chunks.push(chunk));
      incoming.on('end', () => { readInvocation = JSON.parse(Buffer.concat(chunks).toString()); });
    }
    const upstream = request({
      hostname: '127.0.0.1', port: origin.port, path,
      method: incoming.method, headers: incoming.headers, timeout: path === '/api/lease' ? 0 : 10_000,
    }, response => {
      if (isAppend && drop && response.statusCode === 200) {
        drop = false;
        response.on('end', () => { dropped++; outgoing.destroy(); });
        response.resume();
        return;
      }
      outgoing.writeHead(response.statusCode ?? 500, response.headers);
      outgoing.flushHeaders();
      response.pipe(outgoing);
    });
    outgoing.on('close', () => upstream.destroy());
    upstream.on('timeout', () => upstream.destroy());
    upstream.on('error', () => outgoing.destroy());
    incoming.pipe(upstream);
  });
  await new Promise<void>((ok, fail) => {
    server.once('error', fail);
    server.listen(0, '127.0.0.1', ok);
  });
  return {
    url: 'http://127.0.0.1:' + (server.address() as AddressInfo).port,
    loseNextReply() { drop = true; },
    captureRead() { capture = true; },
    getRead() { assert(readInvocation); return readInvocation; },
    counts() { return { calls, dropped }; },
    close() { server.closeAllConnections(); server.close(); },
  };
}

type Mode = 'compatible' | 'migration' | 'single-build-rehearsal' | 'protocol-mismatch' | 'major-mismatch' | 'predecessor-mismatch';

// Send the previous client's captured read descriptor to the verified owner. Requesting the
// additive response explicitly lets the test inspect the actual field as well as CLI output.
interface Owner { dir: string, pid: number, socket?: string, listener?: string, protocol: number }
async function apiFor(owner: Owner, vault: string, version: string) {
  const digest = createHash('sha256').update(await realpath(vault)).digest('hex').slice(0, 12);
  async function send(path: string, body?: object): Promise<Record<string, any>> {
    const encoded = body ? Buffer.from(JSON.stringify(body)) : undefined;
    const endpoint = owner.socket ? { socketPath: owner.socket } : { hostname: '127.0.0.1', port: new URL(owner.listener!).port };
    const headers: Record<string, string> = {
      host: 'localhost', 'x-shards-protocol': String(owner.protocol), 'x-shards-vault': digest,
      'x-shards-client': owner.socket ? version : '1', 'x-shards-version': version, 'x-shards-client-version': version,
      'x-shards-surface': 'cli', 'connection': 'close',
    };
    if (!owner.socket) headers['x-shards-token'] = (await readFile(join(owner.dir, 'core.http-token'), 'utf8')).trim();
    if (encoded) {
      headers['content-type'] = 'application/json';
      headers['content-length'] = String(encoded.length);
    }
    return new Promise((ok, fail) => {
      const http = request({ ...endpoint, path, headers, method: encoded ? 'POST' : 'GET', timeout: 5000 }, response => {
        const chunks: Buffer[] = [];
        response.on('data', chunk => chunks.push(chunk));
        response.on('error', fail);
        response.on('end', () => {
          try {
            assert.equal(response.statusCode, 200);
            ok(JSON.parse(Buffer.concat(chunks).toString()));
          } catch (error) { fail(error); }
        });
      });
      http.on('timeout', () => http.destroy(new Error('presentation check timed out')));
      http.on('error', fail);
      http.end(encoded);
    });
  }
  assert.equal((await send('/api/health')).pid, owner.pid);
  return send;
}

async function presentation(owner: Owner, vault: string, version: string, original: Record<string, unknown>, upgraded: boolean) {
  const send = await apiFor(owner, vault, version);
  const capabilities = (await send('/api/capabilities')).capabilities;
  assert.equal(capabilities.includes('cli.v1.output.presentation'), upgraded);
  const legacy = await send('/api/call/cli.v1?shape=cli', original);
  assert.match(legacy.stdout, /upgrade-marker/);
  assert(!legacy.value?.presentation);
  if (upgraded) {
    const answer = await send('/api/call/cli.v1?shape=cli', { ...original, structured: true });
    assert(Array.isArray(answer.value.presentation) && answer.value.presentation.length > 0);
  }
}

type DesktopProbe = Awaited<ReturnType<typeof startDesktopUpgrade>>;
async function desktopProbe(env: Env, next: Input & {version: string}, owner: {pid: number, version: string}) {
  const dmg = process.env.SHARDS_UPGRADE_DESKTOP_DMG;
  if (!dmg) return;
  const sha256 = process.env.SHARDS_UPGRADE_DESKTOP_SHA256;
  assert.equal(process.platform, 'darwin');
  assert(next.target && sha256 && /^[a-f0-9]{64}$/.test(sha256));
  assert.equal(await hashFile(dmg), sha256);
  return startDesktopUpgrade({ dmg, sha256, target: next.target, version: next.version, env, oldPid: owner.pid, oldVersion: owner.version });
}

async function acceptance(previous: Input, candidate: Input, mode: Mode, featurePath?: string) {
  const provenance = process.env.SHARDS_UPGRADE_PROVENANCE ?? 'local';
  assert(['local', 'bootstrap', 'published'].includes(provenance), 'unknown artifact provenance');
  if (provenance === 'published') assert(previous.archiveSha256 && candidate.archiveSha256, 'published evidence requires verified archives');
  const fixture = featurePath ? await featureFixture(featurePath) : undefined;
  assert(!fixture || mode === 'compatible', 'feature checks require a genuine compatible release pair');
  const [old, next] = await Promise.all([identify(previous), identify(candidate)]);
  if (mode === 'single-build-rehearsal') assert.deepEqual(old.binaries, next.binaries, 'single-build rehearsal requires the same binaries');
  else if (mode === 'protocol-mismatch' || mode === 'predecessor-mismatch' || mode === 'migration') assert.notDeepEqual(old.binaries, next.binaries);
  else assert.notEqual(old.version, next.version, 'two independently versioned installations required');
  if (mode === 'migration') assert.equal(old.binaries['shards-daemon'], undefined, 'migration requires a daemonless predecessor package');
  if (mode !== 'predecessor-mismatch' && mode !== 'migration') assert.equal(old.version.split('.')[0] !== next.version.split('.')[0], mode === 'major-mismatch',
    'the release majors must match the selected control');
  const root = await mkdtemp('/tmp/shards-up-');
  const stage = join(root, 'bin'), vault = join(root, 'vault'), runtime = join(root, 'runtime');
  const config = join(root, 'config.toml');
  const env: Env = { HOME: root, XDG_RUNTIME_DIR: runtime, PATH: '/usr/bin:/bin',
    XDG_DATA_HOME: join(root, 'data'), SHARDS_CONFIG_PATH: config, SHARDS_KEYCHAIN: 'none', SHARDS_AGENT: 'upgrade-agent' };
  const cli = async (bin: string, args: string[], extra: Env = {}) =>
    (await exec(join(bin, 'shards'), args, { env: { ...env, ...extra }, timeout: 12_000 })).stdout.trim();
  let child: ReturnType<typeof spawn> | undefined;
  let native: DesktopProbe | undefined;
  let activeMcp: Mcp | undefined, proxy: Awaited<ReturnType<typeof relay>> | undefined;
  try {
    for (const dir of [stage, runtime]) await mkdir(dir);
    let stateDirs: string[] = [];
    async function manifest() {
      for (const dir of stateDirs) {
        let content: string;
        try { content = await readFile(join(dir, 'core.json'), 'utf8'); }
        catch (error) { if ((error as NodeJS.ErrnoException).code === 'ENOENT') continue; throw error; }
        return { ...JSON.parse(content), dir };
      }
    }
    if (mode === 'migration') {
      // The published predecessor shipped no daemon package. Drive its CLI through the legacy
      // linked branch (SHARDS_CORE=off) on a new vault, then hand the same vault to the
      // candidate daemon. The branch step proves both sides share one on-disk vault.
      const legacy = (args: string[], extra: Env = {}) =>
        cli(old.bin, ['--config', config, ...args], { SHARDS_CORE: 'off', ...extra });
      await legacy(['init', '--path', vault, '--agent', 'upgrade-agent', '--no-hybrid']);
      const pre = JSON.parse(await legacy(['--json', 'note', 'new', 'predecessor migration marker', '--body', 'pre-migration-body']));
      assert.match(pre.id, /^n-[\w-]+$/);
      const preRead = JSON.parse(await legacy(['--json', 'note', 'get', pre.id]));
      assert.match(preRead.body, /pre-migration-body/, 'predecessor CLI read-after-write failed');
      const key = createHash('sha256').update(await realpath(vault)).digest('hex').slice(0, 16);
      stateDirs = [join(runtime, 'shards', key), join(userInfo().homedir, '.shards/run', key), join(root, '.shards/run', key)];
      await install(next.bin, stage);
      child = spawn(join(stage, 'shards-daemon'), ['--port', '0'], { env, stdio: ['ignore', 'ignore', 'inherit'] });
      const first = await until(async () => {
        assert(child?.exitCode == null, 'candidate daemon exited before readiness');
        const current = await manifest();
        return current?.listener && current.pid === child?.pid && current.version === next.version ? current : undefined;
      }, 'candidate daemon discovery');
      // The candidate daemon reads what the daemonless predecessor wrote.
      const migrated = JSON.parse(await cli(stage, ['--json', 'note', 'get', pre.id]));
      assert.match(migrated.body, /pre-migration-body/, 'candidate daemon could not read predecessor data');
      // Legacy linked branch writes while the daemon serves; the daemon reads it back.
      const legacyWrite = JSON.parse(await legacy(['--json', 'note', 'new', 'legacy branch marker', '--body', 'legacy-branch-body']));
      assert.match(await cli(stage, ['--json', 'note', 'get', legacyWrite.id]), /legacy-branch-body/);
      // Daemon branch writes; the predecessor CLI reads it after write.
      const daemonWrite = JSON.parse(await cli(stage, ['--json', 'note', 'new', 'candidate daemon marker', '--body', 'candidate-daemon-body']));
      assert.match(await legacy(['--json', 'note', 'get', daemonWrite.id]), /candidate-daemon-body/);
      native = await desktopProbe(env, next, first);
      await cli(stage, ['daemon', 'stop']);
      await until(async () => child?.exitCode !== null || child?.signalCode !== null ? true : undefined, 'candidate daemon exit');
      await cli(stage, ['daemon', 'start']);
      const second = await until(async () => {
        const current = await manifest();
        return current?.version === next.version && current.pid !== first.pid ? current : undefined;
      }, 'candidate daemon reconnect');
      assert.notEqual(second.pid, first.pid);
      assert.equal(second.vault, first.vault);
      assert.equal(second.protocol, first.protocol);
      assert.match(JSON.parse(await cli(stage, ['--json', 'note', 'get', pre.id])).body, /pre-migration-body/);
      assert.match(await legacy(['--json', 'note', 'get', daemonWrite.id]), /candidate-daemon-body/);
      await restricted(next.bin, env);
      const desktop = await native?.afterRestart(second.pid);
      console.log(JSON.stringify({ schema: 1, kind: 'migration', provenance, platform: process.platform, arch: process.arch,
        old, next, vault: first.vault, protocols: [first.protocol, second.protocol],
        daemonPids: [first.pid, second.pid], desktop }));
      return;
    }
    await mkdir(vault);
    await writeFile(config, '[core]\nvault_path = ' + JSON.stringify(vault) + '\nme = "upgrade-agent"\n[tasks]\ncollections = []\n');
    const key = createHash('sha256').update(await realpath(vault)).digest('hex').slice(0, 16);
    stateDirs = [join(runtime, 'shards', key), join(userInfo().homedir, '.shards/run', key), join(root, '.shards/run', key)];
    await install(old.bin, stage);
    child = spawn(join(stage, 'shards-daemon'), ['--port', '0'], { env, stdio: ['ignore', 'ignore', 'inherit'] });
    const first = await until(async () => {
      assert(child?.exitCode == null, 'old daemon exited before readiness');
      const current = await manifest();
      return current?.listener && current.pid === child?.pid ? current : undefined;
    }, 'previous daemon discovery');
    assert.equal(first.version, old.version);
    proxy = await relay(new URL(first.listener));
    const pinned: Env = { ...env, SHARDS_HOST_URL: proxy.url, SHARDS_CORE_TOKEN_FILE: join(first.dir, 'core.http-token') };
    if (mode === 'major-mismatch' || mode === 'protocol-mismatch' || mode === 'predecessor-mismatch') {
      // The upgraded operator tooling must recover without reaching into our old bin directory.
      const seeded = JSON.parse(await cli(stage, ['--json', 'note', 'new', 'controlled upgrade', '--body', 'control'], pinned));
      const id: string = seeded.id;
      assert.match(id, /^n-[\w-]+$/);
      activeMcp = new Mcp(stage, pinned);
      await activeMcp.init();
      const lock = join(vault, 'notes/.locks', id + '.lock');
      await writeFile(lock, process.pid + '\n', { flag: 'wx' });
      const work = activeMcp.tool('shards_note_append', { target: id, text: 'finish-before-stop' });
      void work.catch(() => {});
      try {
        await until(async () => proxy?.counts().calls === 1 && (await manifest())?.in_flight > 0 ? true : undefined, 'old write admission');
        await install(next.bin, stage);
        await assert.rejects(cli(stage, ['--json', 'note', 'append', id, 'incompatible-write'], pinned),
          error => {
            const result = error as { stdout: string, stderr: string };
            const text = (result.stdout || result.stderr).trim();
            const failure = JSON.parse(text);
            const envelope = failure.error ?? failure;
            return envelope.kind === (envelope.client_protocol === first.protocol ? 'core_version_mismatch' : 'protocol_mismatch')
              && envelope.core_version === old.version && envelope.client_version === next.version
              && envelope.core_protocol === first.protocol && Number.isInteger(envelope.client_protocol)
              && (mode === 'predecessor-mismatch' || (envelope.client_protocol !== first.protocol) === (mode === 'protocol-mismatch'))
              && /shards daemon stop/.test(envelope.next_action);
          }, 'incompatible client must report the mismatch and an actionable recovery');
        assert.equal((await manifest())?.pid, first.pid);
        await assert.rejects(cli(stage, ['daemon', 'stop']), /busy|in.flight|HTTP 503/i);
        const busy = await manifest();
        assert.equal(busy?.pid, first.pid);
        assert(busy.in_flight > 0, 'busy stop must leave the admitted operation running');
      } finally { await rm(lock); }
      assert.equal((await work).result.structuredContent.id, id);
      activeMcp.close(); activeMcp = undefined;
      await cli(stage, ['daemon', 'stop']);
      await until(async () => child?.exitCode !== null || child?.signalCode !== null ? true : undefined, 'previous process exit');
      await cli(stage, ['daemon', 'start']);
      const current = await until(async () => {
        const owner = await manifest();
        return owner?.version === next.version ? owner : undefined;
      }, 'replacement owner');
      assert.notEqual(current.pid, first.pid);
      assert.equal(current.vault, first.vault);
      if (mode === 'predecessor-mismatch') assert(current.protocol !== first.protocol || old.version.split('.')[0] !== next.version.split('.')[0]);
      else assert.equal(current.protocol !== first.protocol, mode === 'protocol-mismatch');
      const observed = JSON.parse(await cli(stage, ['--json', 'note', 'get', id]));
      assert.equal(observed.body.split('finish-before-stop').length - 1, 1);
      assert(!observed.body.includes('incompatible-write'));
      await restricted(stage, env);
      console.log(JSON.stringify({ schema: 1, kind: mode, provenance, old, next, vault: first.vault,
        protocols: [first.protocol, current.protocol], daemonPids: [first.pid, current.pid] }));
      return;
    }
    native = await desktopProbe(env, next, first);
    const oldApi = await apiFor(first, vault, old.version);
    const oldCaps = new Set<string>((await oldApi('/api/capabilities')).capabilities);
    await restricted(next.bin, pinned);
    const newerMcp = new Mcp(next.bin, pinned);
    let id: string;
    try {
      await newerMcp.init();
      const made = await newerMcp.tool('shards_note_new', { title: 'upgrade-marker' });
      id = made.result.structuredContent.id;
      assert.match(id, /^n-[\w-]+$/);
      assert.equal((await newerMcp.tool('shards_note_get', { id })).result.structuredContent.title, 'upgrade-marker');
      if (fixture) await checkFeatureSkew(fixture, false, newerMcp, id,
        (args, extra) => cli(next.bin, args, { ...pinned, ...extra }), args => cli(old.bin, args, pinned), root);
    } finally { newerMcp.close(); }
    if (fixture?.cliPresentation) {
      proxy.captureRead();
      assert.match(await cli(old.bin, ['note', 'get', id], pinned), /upgrade-marker/);
      await presentation(first, vault, old.version, proxy.getRead(), false);
    }
    assert.match(await cli(next.bin, ['note', 'get', id], pinned), /upgrade-marker/);
    const baseline = JSON.parse(await cli(next.bin, ['--json', 'note', 'get', id], pinned));
    activeMcp = new Mcp(stage, pinned);
    await activeMcp.init();
    const lock = join(vault, 'notes/.locks', id + '.lock');
    await writeFile(lock, process.pid + '\n', { flag: 'wx' });
    const pending = activeMcp.tool('shards_note_append', { target: id, text: 'during-replacement' });
    // Attach a rejection handler immediately, including when another assertion fails first.
    void pending.catch(() => {});
    try {
      await until(async () => proxy?.counts().calls === 1 && (await manifest())?.in_flight > 0 ? true : undefined, 'mutation admission');
      await install(next.bin, stage);
      assert.equal((await manifest())?.pid, first.pid);
    } finally { await rm(lock); }
    assert.equal((await pending).result.structuredContent.id, id);
    proxy.loseNextReply();
    const lost = await activeMcp.tool('shards_note_append', { target: id, text: 'reply-lost' });
    assert.match(JSON.stringify(lost.error ?? lost.result), /outcome_unknown/);
    activeMcp.close();
    activeMcp = new Mcp(stage, pinned);
    await activeMcp.init();
    const observed = (await activeMcp.tool('shards_note_get', { id })).result.structuredContent;
    for (const marker of ['during-replacement', 'reply-lost']) assert.equal(observed.body.split(marker).length - 1, 1);
    assert.deepEqual(proxy.counts(), { calls: 2, dropped: 1 });
    activeMcp.close(); activeMcp = undefined;
    await cli(stage, ['daemon', 'stop']);
    await until(async () => child?.exitCode !== null || child?.signalCode !== null ? true : undefined, 'old owner exit');
    await cli(stage, ['daemon', 'start']);
    const second = await until(async () => {
      const current = await manifest();
      return current?.version === next.version ? current : undefined;
    }, 'candidate daemon readiness');
    assert.notEqual(second.pid, first.pid);
    assert.equal(second.vault, first.vault);
    assert.equal(second.protocol, first.protocol);
    if (fixture?.cliPresentation) await presentation(second, vault, next.version, proxy.getRead(), true);
    const after = JSON.parse(await cli(old.bin, ['--json', 'note', 'get', id]));
    assert.equal(after.id, baseline.id);
    assert.equal(after.owner, baseline.owner);
    assert.match(after.body, /reply-lost/);
    // A predecessor that predates job polling must still receive its ordinary final result.
    const search = JSON.parse(await cli(old.bin, ['--json', 'search', 'reply-lost', '--engine', 'substring']));
    assert(JSON.stringify(search).includes(id), 'previous CLI could not read the completed search result');
    await cli(old.bin, ['note', 'new', 'previous-human', '--body', 'old client marker']);
    const written = JSON.parse(await cli(old.bin, ['--json', 'note', 'new', 'previous-json', '--body', 'old client marker']));
    assert.match(await cli(old.bin, ['note', 'get', written.id]), /previous-json/);
    // A linked fallback could produce identical output while the daemon is idle.
    // Observe the actual candidate owner waiting on the entity lock in BOTH CLI modes.
    for (const flags of [[], ['--json']]) {
      const marker = flags.length ? 'previous-json-append' : 'previous-human-append';
      await writeFile(lock, process.pid + '\n', { flag: 'wx' });
      const writing = cli(old.bin, [...flags, 'note', 'append', id, marker]);
      void writing.catch(() => {});
      try {
        await until(async () => {
          const owner = await manifest();
          return owner?.pid === second.pid && owner.in_flight > 0 ? true : undefined;
        }, 'previous CLI admission in candidate daemon');
      } finally { await rm(lock); }
      await writing;
      const reread = JSON.parse(await cli(stage, ['--json', 'note', 'get', id]));
      assert.equal(reread.body.split(marker).length - 1, 1);
    }
    if (fixture) {
      const upgraded = new Mcp(stage, env);
      try {
        await upgraded.init();
        await checkFeatureSkew(fixture, true, upgraded, id, (args, extra) => cli(stage, args, extra), args => cli(old.bin, args), root);
      } finally { upgraded.close(); }
    }
    await restricted(next.bin, env);
    assert.equal((await manifest())?.pid, second.pid);
    const newApi = await apiFor(second, vault, next.version);
    const newCaps: string[] = (await newApi('/api/capabilities')).capabilities;
    const added = new Set(newCaps.filter(cap => !oldCaps.has(cap)).map(cap =>
      cap.includes('.input.') ? 'input' : cap.includes('.output.') ? 'result' : 'operation'));
    const proofs: Record<string, string[]> = { operation: [], input: [], result: [] };
    if (fixture?.operation) proofs.operation.push(fixture.operation.name);
    if (fixture?.input) proofs.input.push(fixture.input.tool + '.input.' + fixture.input.name);
    if (fixture?.result) proofs.result.push('shards_note_get.output.' + fixture.result.field);
    if (fixture?.cliTextFrame) proofs.operation.push('cli.v1.text-frame');
    if (fixture?.cliTrashPolicy) proofs.input.push('cli.v1.input.trash_policy');
    if (fixture?.cliPresentation) proofs.result.push('cli.v1.output.presentation');
    const desktop = await native?.afterRestart(second.pid);
    console.log(JSON.stringify({
      schema: 1, kind: mode === 'single-build-rehearsal' ? mode : 'staged-tools-upgrade',
      provenance, platform: process.platform, arch: process.arch, old, next, vault: first.vault,
      protocols: [first.protocol, second.protocol], daemonPids: [first.pid, second.pid],
      added: [...added], proofs, desktop, ...proxy.counts(),
    }));
  } finally {
    await native?.close();
    activeMcp?.close();
    proxy?.close();
    try { await cli(stage, ['daemon', 'stop']); } catch { /* Startup may have failed. */ }
    if (child && child.exitCode === null && child.signalCode === null) child.kill();
    await rm(root, { recursive: true, force: true });
  }
}

const [previous, candidate] = process.argv.slice(2);
assert(previous && candidate, 'usage: node scripts/release/daemon-upgrade.ts OLD_BIN NEW_BIN');
const mode = process.argv[4]?.replace(/^--/, '') ?? 'compatible';
assert(mode === 'compatible' || mode === 'migration' || mode === 'single-build-rehearsal' || mode === 'protocol-mismatch' || mode === 'major-mismatch' || mode === 'predecessor-mismatch',
  'available modes: compatible, migration, single-build-rehearsal, protocol-mismatch, major-mismatch, predecessor-mismatch');
const extraction = await mkdtemp('/tmp/shards-up-inputs-');
try {
  const old = await installation(resolve(previous), join(extraction, 'old'), process.env.SHARDS_UPGRADE_OLD_SHA256,
    { allowDaemonless: mode === 'migration' });
  const next = await installation(resolve(candidate), join(extraction, 'new'), process.env.SHARDS_UPGRADE_NEW_SHA256);
  old.sourceSha = process.env.SHARDS_UPGRADE_OLD_SOURCE_SHA;
  old.sourceRef = process.env.SHARDS_UPGRADE_OLD_SOURCE_REF;
  next.sourceSha = process.env.SHARDS_UPGRADE_NEW_SOURCE_SHA;
  next.sourceRef = process.env.SHARDS_UPGRADE_NEW_SOURCE_REF;
  await acceptance(old, next, mode, process.argv[5]);
} finally { await rm(extraction, { recursive: true, force: true }); }
