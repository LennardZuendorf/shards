import assert from 'node:assert/strict';
import { rmSync } from 'node:fs';
import { after, before, test } from 'node:test';
import { Client, StreamableHTTPClientTransport } from '@modelcontextprotocol/client';
import { unstable_startWorker as startWorker } from 'wrangler';

const ADMIN = 'test-admin-secret-test-admin-secret';
let worker: Awaited<ReturnType<typeof startWorker>>;
let url: URL;

async function start() {
  worker = await startWorker({ config: `${import.meta.dirname}/wrangler.jsonc`, dev: { server: { port: 0 }, inspector: false, logLevel: 'error', watch: false } });
  await worker.ready;
  url = await worker.url;
}
const admin = (method: string, path: string, body?: unknown, secret = ADMIN) =>
  fetch(new URL(`/admin/${path}`, url), { method, headers: { authorization: `Bearer ${secret}` }, body: body === undefined ? undefined : JSON.stringify(body) });
async function issue(body: object): Promise<any> {
  const reply = await admin('POST', 'tokens', body);
  assert.equal(reply.status, 201, await reply.clone().text());
  return reply.json();
}
async function connect(token: string) {
  const client = new Client({ name: 'test', version: '1' });
  await client.connect(new StreamableHTTPClientTransport(new URL('/mcp', url), { requestInit: { headers: { authorization: `Bearer ${token}` } } }));
  return client;
}
async function call(client: Client, name: string, args: object = {}) {
  const result: any = await client.callTool({ name, arguments: { ...args } });
  return { failed: !!result.isError, value: JSON.parse(result.content[0].text) };
}
const files = async (): Promise<Record<string, string>> => (await admin('GET', 'test/files')).json() as any;

let claude: Client;
let codex: Client;
let claudeToken: string;

before(async () => {
  rmSync(`${import.meta.dirname}/.wrangler`, { recursive: true, force: true });
  await start();
  assert.equal((await admin('POST', 'tokens', { agent: 'claude' })).status, 409, 'the vault needs an owner first');
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'Mars/Base' })).status, 400);
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'Europe/Berlin' })).status, 200);
  claudeToken = (await issue({ agent: 'claude' })).token;
  claude = await connect(claudeToken);
  codex = await connect((await issue({ agent: 'codex' })).token);
});
after(() => worker.dispose());

test('a caller without a valid token learns nothing', async () => {
  for (const authorization of ['', 'Bearer nope', 'Bearer shards_wrong', `Bearer ${ADMIN}`]) {
    const reply = await fetch(new URL('/mcp', url), { method: 'POST', headers: { 'content-type': 'application/json', ...(authorization && { authorization }) }, body: '{}' });
    assert.equal(reply.status, 401, authorization);
  }
  assert.equal((await admin('GET', 'tokens', undefined, claudeToken)).status, 401, 'an agent token is not the admin secret');
  assert.equal((await admin('GET', 'tokens', undefined, '')).status, 401);
  assert.equal((await fetch(new URL('/', url))).status, 404);
});

test('an agent sees the task tools, how to use them, and nothing else', async () => {
  const names = (await claude.listTools()).tools.map((tool) => tool.name);
  assert.ok(names.includes('shards_task_claim'));
  assert.ok(!names.some((name) => name.startsWith('host_') || name.startsWith('shards_note')));
  assert.match(claude.getInstructions() ?? '', /shards_task_claim/);
});

test('a task goes from new to done as canonical Markdown', async () => {
  const { value } = await call(claude, 'shards_task_new', { title: 'Grüße ✓', priority: 'high' });
  assert.equal((await call(claude, 'shards_task_claim', { task_id: value.id })).failed, false);
  assert.equal((await call(claude, 'shards_task_append', { task_id: value.id, text: 'Half way' })).failed, false);
  assert.equal((await call(claude, 'shards_task_finish', { task_id: value.id })).failed, false);
  const text = (await files())[`tasks/done/${value.id}.md`];
  assert.match(text ?? '', /title: Grüße ✓[^]*status: done[^]*Half way/);
  assert.equal(Object.keys(await files()).filter((path) => path.includes(value.id)).length, 1, 'the open copy is gone');
});

test('concurrent claims have one winner and the losers learn who', async () => {
  for (let round = 0; round < 5; round++) {
    const { value } = await call(claude, 'shards_task_new', { title: `Contested ${round}` });
    const results = await Promise.all([claude, codex].map((client) => call(client, 'shards_task_claim', { task_id: value.id })));
    const lost = results.filter((result) => result.failed);
    assert.equal(lost.length, 1);
    assert.equal(lost[0]?.value.kind, 'claim_conflict');
    assert.match(lost[0]?.value.message, results[0]?.failed ? /codex/ : /claude/);
  }
});

test('an agent cannot act as another', async () => {
  const { value } = await call(claude, 'shards_task_new', { title: 'Mine' });
  assert.equal((await call(claude, 'shards_task_claim', { task_id: value.id, claimer: 'codex' })).value.kind, 'identity_mismatch');
});

test('a read token cannot write, and scopes stay inside their space', async () => {
  const reader = await connect((await issue({ agent: 'reader', access: 'read' })).token);
  assert.equal((await call(reader, 'shards_task_list')).failed, false);
  const before = await files();
  assert.equal((await call(reader, 'shards_task_new', { title: 'No' })).failed, true);
  assert.equal((await call(claude, 'shards_note_new', { title: 'No' })).failed, true);
  assert.deepEqual(await files(), before);
});

test('bad token requests are refused', async () => {
  for (const body of [null, {}, { agent: 'me' }, { agent: 'Claude' }, { agent: 'x', spaces: ['assets'] }, { agent: 'x', days: 0 }, { agent: 'x', scope: 1 }])
    assert.equal((await admin('POST', 'tokens', body)).status, 400, JSON.stringify(body));
  assert.equal((await admin('PUT', 'vault', { owner: 'other', timezone: 'UTC' })).status, 409);
});

test('a revoked token fails on its next call, and no token is stored or listed', async () => {
  const issued = await issue({ agent: 'temp' });
  const client = await connect(issued.token);
  assert.equal((await call(client, 'shards_task_list')).failed, false);
  assert.equal((await admin('DELETE', `tokens/${issued.id}`)).status, 204);
  await assert.rejects(call(client, 'shards_task_list'));
  assert.equal((await admin('DELETE', `tokens/${issued.id}`)).status, 404);
  const listed = await (await admin('GET', 'tokens')).text();
  assert.ok(listed.includes('temp') && !listed.includes('hash') && !listed.includes(issued.token));
});

test('a call that traps or cannot be stored leaves the vault as it was', async () => {
  for (const [fail, recover] of [['test/trap', null], ['test/full', 'test/free']] as const) {
    const before = await files();
    await admin('POST', fail);
    const lost = await call(claude, 'shards_task_new', { title: 'Lost' });
    assert.deepEqual([lost.failed, lost.value.kind], [true, 'hub_error']);
    assert.deepEqual(await files(), before);
    if (recover) await admin('POST', recover);
    assert.equal((await call(claude, 'shards_search', { query: 'Lost' })).value.length, 0, 'memory was reloaded too');
    assert.equal((await call(claude, 'shards_task_new', { title: `Kept after ${fail}` })).failed, false);
  }
});

test('requests over the limits are refused', async () => {
  const headers = { authorization: `Bearer ${claudeToken}`, 'content-type': 'application/json' };
  assert.equal((await fetch(new URL('/mcp', url), { method: 'POST', headers, body: ' '.repeat(5 << 20) })).status, 413);
  const { token } = await issue({ agent: 'busy' });
  const ping = () => fetch(new URL('/mcp', url), { method: 'POST', headers: { ...headers, authorization: `Bearer ${token}`, accept: 'application/json, text/event-stream' }, body: '{}' });
  const codes = await Promise.all(Array.from({ length: 620 }, async () => (await ping()).status));
  assert.ok(codes.includes(429));
});

test('tasks and tokens survive a restart', async () => {
  const { value } = await call(claude, 'shards_task_new', { title: 'Durable' });
  const stored = await files();
  await worker.dispose();
  await start();
  claude = await connect(claudeToken);
  assert.deepEqual(await files(), stored);
  assert.equal((await call(claude, 'shards_task_get', { id: value.id })).value.title, 'Durable');
});

test('a vault of 5,000 tasks answers within two seconds', async (t) => {
  await admin('POST', 'test/seed?n=5000').catch(() => {});
  assert.ok(Object.keys(await files()).length > 5000);
  const { value } = await call(claude, 'shards_task_new', { title: 'One more' });
  for (const [name, args] of [
    ['shards_task_list', { limit: 20 }], ['shards_task_next', {}], ['shards_task_get', { id: value.id }],
    ['shards_task_append', { task_id: value.id, text: 'note' }], ['shards_task_new', { title: 'Another' }], ['shards_search', { query: 'seeded' }], ['shards_task_get', { id: 't-104999' }],
  ] as const) {
    const started = performance.now();
    assert.equal((await call(claude, name, args)).failed, false, name);
    const ms = Math.round(performance.now() - started);
    t.diagnostic(`${name}: ${ms} ms`);
    assert.ok(ms < 2000, `${name} took ${ms} ms`);
  }
});
