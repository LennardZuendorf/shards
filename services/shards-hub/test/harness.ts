import assert from 'node:assert/strict';
import { rmSync } from 'node:fs';
import { Client, StreamableHTTPClientTransport } from '@modelcontextprotocol/client';
import { unstable_startWorker as startWorker } from 'wrangler';

export const ADMIN = 'test-admin-secret-test-admin-secret';

/** One local hub with its own storage, and the ways into it. */
export function hub(storage: string) {
  const persist = `${import.meta.dirname}/${storage}`;
  rmSync(persist, { recursive: true, force: true });
  let worker: Awaited<ReturnType<typeof startWorker>>;
  let url: URL;

  const start = async (vars: Record<string, string> = {}) => {
    const bindings = Object.fromEntries(Object.entries(vars).map(([name, value]) => [name, { type: 'plain_text' as const, value }]));
    worker = await startWorker({ bindings, config: `${import.meta.dirname}/wrangler.jsonc`, dev: { server: { port: 0 }, inspector: false, logLevel: 'error', watch: false, persist } });
    await worker.ready;
    url = await worker.url;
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
    stop: () => worker.dispose(),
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
    files: async (): Promise<Record<string, string>> => (await admin('GET', 'test/files')).json() as any,
  };
}

export async function call(client: Client, name: string, args: object = {}) {
  const result: any = await client.callTool({ name, arguments: { ...args } });
  return { failed: !!result.isError, value: JSON.parse(result.content[0].text) };
}
