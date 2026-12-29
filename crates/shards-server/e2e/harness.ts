import assert from 'node:assert/strict';
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { open, readdir, readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { Client, StreamableHTTPClientTransport } from '@modelcontextprotocol/client';

export const ADMIN = 'test-admin-secret-test-admin-secret';

/** Kills for the servers still running, run even if a test is cut off. */
const servers = new Set<() => void>();
process.on('exit', () => servers.forEach((kill) => kill()));

/** The files of the volume, read from disk. Lock files and what the hub does not keep are left out. */
async function volume(root: string, folder = '', found: Record<string, string> = {}): Promise<Record<string, string>> {
  const gone = (error: NodeJS.ErrnoException) => {
    if (error.code !== 'ENOENT') throw error;
    return null;
  };
  for (const entry of (await readdir(`${root}/${folder}`, { withFileTypes: true }).catch(gone)) ?? []) {
    const path = folder ? `${folder}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      if (entry.name !== '.locks' && path !== '.shards/trash') await volume(root, path, found);
    } else if (!(path.startsWith('.shards/') && entry.name.endsWith('.lock')) && !entry.name.startsWith('.shards-hub-write-')) {
      const text = await readFile(`${root}/${path}`, 'utf8').catch(gone);
      if (text !== null) found[path] = text;
    }
  }
  return found;
}

/** A started `shards-server`: the process to signal and read, and how to kill it for good. */
interface Server {
  child: ChildProcess;
  kill(): void;
}

function nativeServer(binary: string, data: string, vars: Record<string, string>): Server {
  // Built from nothing, so that no real secret, proxy or data folder is in reach.
  const child = spawn(binary, ['serve'], { env: { ...vars, SHARDS_DATA_DIR: data }, stdio: ['ignore', 'pipe', 'inherit'] });
  return { child, kill: () => child.kill('SIGKILL') };
}

let containers = 0;

/**
 * The image, on the host's network so that the fake Todoist stays on loopback (Linux only), and as
 * this user so that the test can read the volume. `docker run` passes SIGTERM on and exits with the
 * container's status; killing that client would leave the container, so `kill` removes it.
 */
function imageServer(image: string, data: string, vars: Record<string, string>): Server {
  const name = `shards-hub-e2e-${process.pid}-${++containers}`;
  // Docker would make a missing folder itself, owned by root.
  mkdirSync(data, { recursive: true });
  const env = Object.entries(vars).flatMap(([key, value]) => ['--env', `${key}=${value}`]);
  const user = `${process.getuid!()}:${process.getgid!()}`;
  const args = ['run', '--rm', '--pull', 'never', '--name', name, '--network', 'host', '--user', user, '--volume', `${data}:/data`, ...env, image];
  const child = spawn('docker', args, { stdio: ['ignore', 'pipe', 'inherit'] });
  return { child, kill: () => void spawnSync('docker', ['rm', '--force', name], { stdio: 'ignore' }) };
}

function serverHub(launch: (vars: Record<string, string>) => Server, data: string) {
  let server: Server | null = null;
  let url: URL;

  // One commit puts its files on the volume one at a time, the status file among the first, all
  // under the vault lock. An admin call takes that lock, so it returns once the commit is there.
  const settled = async () => {
    if (!server) return;
    const response = await fetch(new URL('/admin/tokens', url), { headers: { authorization: `Bearer ${ADMIN}` } });
    await response.arrayBuffer();
    assert.equal(response.status, 200, 'cannot wait for the vault');
  };

  return {
    async start(vars: Record<string, string>) {
      const started = launch({ ADMIN_SECRET: ADMIN, PORT: '0', ...vars });
      const { child, kill } = started;
      servers.add(kill);
      child.once('exit', () => servers.delete(kill));
      server = started;
      const port = await new Promise<string>((resolve, reject) => {
        createInterface({ input: child.stdout! }).on('line', (line) => {
          const [, at] = line.match(/^shards-server listening on .*:(\d+)$/) ?? [];
          if (at) resolve(at);
        });
        child.once('error', reject);
        child.once('exit', (code, signal) => reject(new Error(`shards-server stopped before it listened: ${signal ?? code}`)));
      });
      url = new URL(`http://127.0.0.1:${port}`);
      return url;
    },
    async stop() {
      const running = server;
      server = null;
      if (!running || running.child.exitCode !== null || running.child.signalCode !== null) return;
      const exited = new Promise<number | null>((resolve) => running.child.once('exit', resolve));
      const killer = setTimeout(running.kill, 10_000);
      running.child.kill('SIGTERM');
      const code = await exited;
      clearTimeout(killer);
      assert.equal(code, 0, 'shards-server did not stop cleanly on SIGTERM');
    },
    async files() {
      await settled();
      return volume(`${data}/vault`);
    },
    // The status file is replaced whole, so its time tells apart two runs that end within the same
    // second. A run in progress is waited out.
    async runs() {
      for (const deadline = Date.now() + 30_000; ; await new Promise((done) => setTimeout(done, 20))) {
        const file = await open(`${data}/vault/.shards/todoist/status.json`).catch((error: NodeJS.ErrnoException) => {
          if (error.code !== 'ENOENT') throw error;
          return null;
        });
        if (!file) return '';
        let ended: string | null = null;
        try {
          const { state, last_started } = JSON.parse(await file.readFile('utf8'));
          if (state !== 'running') ended = `${last_started} ${(await file.stat({ bigint: true })).mtimeNs}`;
        } finally {
          await file.close();
        }
        if (ended !== null) {
          await settled();
          return ended;
        }
        assert.ok(Date.now() < deadline, 'a Todoist run does not end');
      }
    },
  };
}

/**
 * One local hub with its own storage, and the ways into it: the image `SHARDS_HUB_IMAGE` names, else
 * the `shards-server` binary `SHARDS_HUB_BIN` names, else the one in `SHARDS_BIN_DIR` or `target/debug`.
 */
export function hub(storage: string) {
  const persist = `${import.meta.dirname}/${storage}`;
  rmSync(persist, { recursive: true, force: true });
  const { SHARDS_HUB_IMAGE: image, SHARDS_HUB_BIN, SHARDS_BIN_DIR } = process.env;
  const binary = SHARDS_HUB_BIN || resolve(SHARDS_BIN_DIR || `${import.meta.dirname}/../../../target/debug`, 'shards-server');
  const backend = serverHub(image ? (vars) => imageServer(image, persist, vars) : (vars) => nativeServer(binary, persist, vars), persist);
  let url: URL;

  const start = async (vars: Record<string, string> = {}) => {
    url = await backend.start(vars);
  };
  const request = (method: string, path: string, secret: string, body?: unknown) =>
    fetch(new URL(path, url), { method, headers: { authorization: `Bearer ${secret}` }, body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body) });
  const admin = (method: string, path: string, body?: unknown, secret = ADMIN) => request(method, `/admin/${path}`, secret, body);

  /** A stream connection whose messages are read one at a time. */
  const listen = async (token: string) => {
    const at = new URL('/sync/stream', url);
    at.protocol = 'ws:';
    const socket = new WebSocket(at, { headers: { authorization: `Bearer ${token}` } });
    const waiting: ((message: string) => void)[] = [];
    const arrived: string[] = [];
    socket.onmessage = ({ data }) => (waiting.shift() ?? ((m: string) => arrived.push(m)))(String(data));
    const closed = new Promise<number>((resolve) => (socket.onclose = ({ code }) => resolve(code)));
    await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
    const next = (): Promise<string> => (arrived.length ? Promise.resolve(arrived.shift() as string) : new Promise((resolve) => waiting.push(resolve)));
    /** The pong is the next message only if nothing was announced before it. */
    const quiet = async () => {
      socket.send('ping');
      assert.equal(await next(), 'pong');
    };
    return { next, closed, quiet, close: () => socket.close() };
  };

  return {
    listen,
    start,
    stop: () => backend.stop(),
    url: (path: string) => new URL(path, url),
    request,
    admin,
    async issue(body: object): Promise<any> {
      const reply = await admin('POST', 'tokens', body);
      assert.equal(reply.status, 201, await reply.clone().text());
      return reply.json();
    },
    async connect(token: string) {
      const client = new Client({ name: 'test', version: '1' });
      await client.connect(new StreamableHTTPClientTransport(new URL('/mcp', url), { requestInit: { headers: { authorization: `Bearer ${token}` } } }));
      return client;
    },
    files: () => backend.files(),
    runs: () => backend.runs(),
  };
}

export async function call(client: Client, name: string, args: object = {}) {
  const result: any = await client.callTool({ name, arguments: { ...args } });
  return { failed: !!result.isError, value: JSON.parse(result.content[0].text) };
}
