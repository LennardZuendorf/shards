// The built binaries, driven the way an install uses them. Expects
// `cargo build --release -p shards -p shards-host`.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { accessSync, constants, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const root = resolve(import.meta.dirname, '..');
const bin = (name: string) => join(root, 'target/release', name);
const work = mkdtempSync(join(tmpdir(), 'shards-e2e-binaries-'));
const tokenFile = join(work, 'host.token');
const env = { ...process.env, SHARDS_BIN: bin('shards'), SHARDS_HOST_TOKEN_FILE: tokenFile };
const out = (file: string, args: string[], input?: string) =>
  execFileSync(file, args, { encoding: 'utf8', env, input, timeout: 30_000 });

const version = out(bin('shards'), ['--version']).trim();
assert.equal(out(bin('shards-daemon'), ['--version']).trim(), version);
out(bin('shards'), ['--help']);
out(bin('shards'), ['completions', 'bash']);
out(bin('shards-host'), ['--help']);
// Existence only: shards-mcp boots the stdio server and blocks on stdin.
accessSync(bin('shards-mcp'), constants.X_OK);

const demo = join(work, 'demo');
const config = join(demo, 'config.toml');
let host: ReturnType<typeof spawn> | undefined;
try {
  out(join(root, 'scripts/demo-vault.sh'), [demo]);
  const initialize = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n';
  assert.match(out(bin('shards'), ['--config', config, 'mcp'], initialize).split('\n')[0], /"serverInfo"/);
  out(bin('shards'), ['--config', config, 'daemon', 'stop']);

  const reservation = createServer().listen(0, '127.0.0.1');
  await new Promise(done => reservation.once('listening', done));
  const address = reservation.address();
  assert.ok(address && typeof address === 'object');
  reservation.close();
  const url = `http://127.0.0.1:${address.port}`;

  host = spawn(bin('shards-host'), ['--config', config, '--port', String(address.port)], { stdio: 'inherit', env });
  let healthy = false;
  for (let attempt = 0; attempt < 50 && !healthy; attempt++) {
    healthy = await fetch(`${url}/api/health`).then(reply => reply.ok, () => false);
    if (!healthy) await delay(200);
  }
  assert.ok(healthy, 'shards-host never answered /api/health');
  const token = readFileSync(tokenFile, 'utf8').trim();
  const headers = { 'x-shards-client': '1', 'x-shards-token': token };
  const status = await (await fetch(`${url}/api/daemon/status`, { headers })).json() as { protocol: number; vault: string };
  const call = (extra: Record<string, string>) => fetch(`${url}/api/call/shards_task_list`, {
    method: 'POST', body: '{}',
    headers: { 'content-type': 'application/json', 'x-shards-client': '1', 'x-shards-protocol': String(status.protocol),
      'x-shards-vault': status.vault, 'x-shards-version': version, ...extra },
  });
  assert.equal((await call({})).status, 401, 'a call without the launch token must be refused');
  const answered = await call({ 'x-shards-token': token });
  const body = await answered.text();
  assert.equal(answered.status, 200, body);
  assert.match(body, /"id"/);
  console.log('binaries: ok');
} finally {
  host?.kill();
  try { out(bin('shards'), ['--config', config, 'daemon', 'stop']); } catch { /* nothing was serving */ }
  rmSync(work, { recursive: true, force: true });
}
