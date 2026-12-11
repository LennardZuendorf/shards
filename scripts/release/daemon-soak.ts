#!/usr/bin/env node
/** Run the installed daemon for 24 hours of real watch/idle cycles on a disposable vault. */
import assert from 'node:assert/strict';
import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { createHash } from 'node:crypto';
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';

const [binArg, logArg] = process.argv.slice(2);
if (!binArg || !logArg) {
  throw Error('usage: node scripts/release/daemon-soak.ts INSTALLED_BIN_DIR NEW_LOG.jsonl');
}
const bin = realpathSync(binArg);
const log = resolve(logArg);
const root = mkdtempSync(join(tmpdir(), 'shards-daemon-soak-'));
const vault = join(root, 'vault');
const home = join(root, 'home');
const config = join(root, 'config.toml');
mkdirSync(home, { mode: 0o700 });
mkdirSync(join(root, 'runtime'), { mode: 0o700 });
writeFileSync(log, '', { flag: 'wx', mode: 0o600 });

const env = {
  PATH: bin + ':/usr/bin:/bin',
  HOME: home,
  XDG_CONFIG_HOME: join(home, '.config'),
  XDG_RUNTIME_DIR: join(root, 'runtime'),
  SHARDS_CONFIG_PATH: config,
};
const started = performance.now();
const duration = 24 * 60 * 60 * 1000;
const binaries = ['shards', 'shards-daemon', 'shards-mcp'];
const digests = Object.fromEntries(binaries.map(name => [
  name, createHash('sha256').update(readFileSync(join(bin, name))).digest('hex'),
]));
let watch: ChildProcessWithoutNullStreams | undefined;
let cycle = 0;

function record(event: string, values: object = {}) {
  const row = { at: new Date().toISOString(), elapsed_s: (performance.now() - started) / 1000, cycle, event, ...values };
  appendFileSync(log, JSON.stringify(row) + '\n');
}

function command(binary: string, args: string[], input?: string): string {
  const result = spawnSync(join(bin, binary), args, { env, input, encoding: 'utf8', timeout: 15_000 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, 'failed ' + binary + ' ' + args.join(' ') + ': ' + result.stderr);
  return result.stdout.trim();
}

function status(): { running: boolean; pid: number | null } {
  const state = JSON.parse(command('shards', ['--json', 'daemon', 'status']));
  assert.equal(typeof state.running, 'boolean', 'missing daemon health status');
  return state;
}

function cleanup() {
  watch?.kill('SIGTERM');
  if (status().running) command('shards', ['daemon', 'stop']);
}

function interrupt(signal: 'SIGTERM' | 'SIGINT') {
  record('interrupted', { signal });
  try {
    cleanup();
  } finally {
    process.exit(signal === 'SIGTERM' ? 143 : 130);
  }
}
process.once('SIGTERM', () => interrupt('SIGTERM'));
process.once('SIGINT', () => interrupt('SIGINT'));

async function until(test: () => boolean, timeoutMs: number, message: string, interval = 100) {
  const deadline = performance.now() + timeoutMs;
  while (!test()) {
    if (performance.now() >= deadline) throw Error(message);
    await sleep(interval);
  }
}

function verifyCliWriteOverMcp(name: string) {
  const created = JSON.parse(command('shards', ['--json', 'note', 'new', name, '--body', 'Disposable release verification']));
  assert.equal(typeof created.id, 'string', 'CLI did not return the note id');

  const request = (id: number, method: string, params: object) => JSON.stringify({ jsonrpc: '2.0', id, method, params });
  const input = [
    request(1, 'initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'soak', version: '1' } }),
    request(2, 'tools/call', { name: 'shards_note_get', arguments: { id: created.id } }),
  ].join('\n') + '\n';

  const replies = command('shards-mcp', [], input).split('\n').map(line => JSON.parse(line));
  const read = replies.find(reply => reply.id === 2);
  assert.ok(read?.result && !read.result.isError && JSON.stringify(read.result).includes(name), 'MCP missing the CLI note');
}

async function observeCycle() {
  const name = 'soak-' + cycle;
  verifyCliWriteOverMcp(name);

  const marker = join(vault, 'notes', name + '-external.md');
  let watcherPid: number | undefined;
  let editSeen = false;
  let failure = '';
  const active = spawn(join(bin, 'shards'), ['--json', 'watch', '--no-index', '--no-reconcile', '--no-todoist'], { env });
  watch = active;
  active.stderr.on('data', chunk => { failure = (failure + chunk.toString()).slice(-2048); });
  active.on('error', error => { failure = error.message; });
  const exited = new Promise<void>(resolveExit => active.once('close', () => resolveExit()));
  const reader = createInterface({ input: active.stdout });
  reader.on('line', line => {
    try {
      const row = JSON.parse(line);
      if (row.event === 'start') watcherPid = row.pid;
      if (row.event === 'change' && row.path === marker) editSeen = true;
    } catch {
      failure = 'invalid watch output';
    }
  });

  function checkAlive() {
    assert.equal(active.exitCode, null, 'watch exited: ' + failure);
    assert.equal(active.signalCode, null, 'watch interrupted: ' + failure);
    assert.equal(failure, '');
  }
  try {
    await until(() => {
      checkAlive();
      return watcherPid !== undefined;
    }, 10_000, 'watch did not start');
    assert.equal(status().pid, watcherPid);
    assert.notEqual(active.pid, watcherPid, 'CLI performed maintenance in the foreground');
    record('watch_started', { daemon_pid: watcherPid, client_pid: active.pid });

    const quiet = performance.now();
    await sleep(305_000);
    checkAlive();
    writeFileSync(marker, '# Disposable external edit\n');
    await until(() => {
      checkAlive();
      return editSeen;
    }, 5_000, 'watch missed the post-idle edit');
    assert.equal(status().pid, watcherPid);
    record('quiet_watch_delivered_edit', { quiet_s: (performance.now() - quiet) / 1000, daemon_pid: watcherPid });
  } finally {
    active.kill('SIGINT');
    await exited;
    reader.close();
    watch = undefined;
  }

  const idle = performance.now();
  record('last_watch_released', { daemon_pid: watcherPid });
  await sleep(295_000);
  assert.equal(status().pid, watcherPid, 'default idle timer expired early');
  await until(() => !status().running, 20_000, 'daemon still serving after default idle deadline', 250);
  const elapsed = (performance.now() - idle) / 1000;
  assert.ok(elapsed >= 299.8, 'default idle exit observed too early: ' + elapsed);
  record('idle_exit_observed', { daemon_pid: watcherPid, idle_s: elapsed });
}

try {
  record('begin', { vault, bin, sha256: digests, tool_version: command('shards-daemon', ['--version']), duration_s: duration / 1000 });
  command('shards', ['init', '--path', vault, '--agent', 'soak', '--no-hybrid']);
  while (performance.now() - started < duration) {
    cycle++;
    await observeCycle();
  }
  record('passed');
} catch (error) {
  record('failed', { message: String(error) });
  process.exitCode = 1;
} finally {
  cleanup();
}
