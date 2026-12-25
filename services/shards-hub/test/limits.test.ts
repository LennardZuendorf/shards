/** One caller must not be able to stall the single-threaded hub or fill it until it cannot start. */
import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import type { Client } from '@modelcontextprotocol/client';
import { call, hub } from './harness.ts';

const server = hub('.wrangler/limits');
const { admin, issue, connect, files, request } = server;

let claude: Client;
let device: string;

before(async () => {
  await server.start();
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'UTC' })).status, 200);
  claude = await connect((await issue({ agent: 'claude' })).token);
  device = (await issue({ device: 'laptop' })).token;
});
after(() => server.stop());

/** About 3.8 MB of distinct values, which is as much as one request holds. */
function many(value: (i: string) => string, separator: string): string {
  const out: string[] = [];
  for (let i = 0, length = 0; length < 3_800_000; i++) length += out[out.push(value(i.toString(36))) - 1]!.length + separator.length;
  return out.join(separator);
}

test('a huge argument is answered quickly', async () => {
  const id = (await call(claude, 'shards_task_new', { title: 'seed' })).value.id;
  const other = (await call(claude, 'shards_task_new', { title: 'other' })).value.id;
  const cases: [name: string, args: object][] = [
    ['shards_task_block', { task_id: id, on: Array(300_000).fill(other) }],
    ['shards_task_new', { title: 'edges', blocked_by: Array(300_000).fill(other) }],
    // Every listing redacts the references of every task, so missing ones must be cheap.
    ['shards_task_new', { title: 'dangling', body: Array.from({ length: 4_000 }, (_, i) => `[[t-x${i}]]`).join('') }],
    ['shards_task_list', {}],
    ['shards_search', { query: many((i) => i, ' ') }],
    ['shards_task_list', { status: many((i) => i, ',') }],
    ['shards_task_update', { task_id: id, tags: many((i) => i, ',') }],
    ['shards_task_new', { title: 'links', body: many((i) => `[[n-${i}]]`, '') }],
  ];
  for (const [name, args] of cases) {
    const from = Date.now();
    await call(claude, name, args);
    assert.ok(Date.now() - from < 20_000, `${name} took ${Date.now() - from} ms`);
  }
  const dangling = (await call(claude, 'shards_task_list')).value.find((task: any) => task.title === 'dangling');
  const from = Date.now();
  assert.equal((await call(claude, 'shards_graph', { seed_id: dangling.id })).failed, false);
  assert.ok(Date.now() - from < 5_000, `graph took ${Date.now() - from} ms`);
});

const stored = async () => Object.values(await files()).reduce((total, text) => total + Buffer.byteLength(text), 0);
const limit = (bytes: number) => admin('GET', `test/limit?bytes=${bytes}`);
const sync = (changes: object[]) => request('POST', '/sync', device, { since: 0, epoch: null, request: crypto.randomUUID(), changes });

test('a full hub refuses to grow, and can still be shrunk and administered', async () => {
  const { value } = await call(claude, 'shards_task_new', { title: 'Keep', body: 'x'.repeat(5_000) });
  const full = await stored();
  await limit(full);
  const before = await files();
  const refused = await call(claude, 'shards_task_new', { title: 'No room' });
  assert.equal(refused.failed, true);
  assert.match(refused.value.message, /storage limit of 40 MiB is reached/);
  assert.deepEqual(await files(), before);
  // Memory was reloaded: nothing half done is visible.
  assert.ok(!JSON.stringify((await call(claude, 'shards_task_list')).value).includes('No room'));

  const path = `tasks/open/${value.id}.md`;
  const grown = await sync([{ key: value.id, base: before[path], text: `${before[path]}more\n`, edited: new Date().toISOString() }]);
  assert.equal(grown.status, 507);
  assert.match(((await grown.json()) as any).error, /storage limit/);

  // Far over the limit, a change that shrinks the vault still works.
  await limit(100);
  const gone = await sync([{ key: value.id, base: before[path], text: null, edited: new Date().toISOString() }]);
  assert.equal(gone.status, 200, await gone.clone().text());
  assert.ok((await stored()) < full);
  assert.equal((await request('POST', '/sync/restore', device, { key: value.id })).status, 507);

  const spare = await issue({ agent: 'spare' });
  assert.equal((await admin('DELETE', `tokens/${spare.id}`)).status, 204);
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'Europe/Berlin' })).status, 200);
  await limit(40 * 1024 * 1024);
  assert.equal((await call(claude, 'shards_task_new', { title: 'Room again' })).failed, false);
});

test('Todoist settings that would break the config are refused', async () => {
  const set = (name: string) => request('PUT', '/sync/todoist', device, { enabled: false, projects: [name], interval_secs: 0 });
  for (const name of ['del\u007f', 'lone\ud800']) assert.equal((await set(name)).status, 400, JSON.stringify(name));
  assert.equal((await call(claude, 'shards_task_list')).failed, false);
  assert.equal((await set('Work "1" \\ ✓')).status, 200);
  assert.equal((await call(claude, 'shards_task_list')).failed, false);
});
