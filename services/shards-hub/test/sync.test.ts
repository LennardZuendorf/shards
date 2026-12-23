import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import type { Client } from '@modelcontextprotocol/client';
import { ADMIN, call, hub } from './harness.ts';

const server = hub('.wrangler/sync');
const { admin, issue, connect, files, request } = server;

let claude: Client;
let agentToken: string;
let device: string;
let deviceId: string;

before(async () => {
  await server.start();
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'Europe/Berlin' })).status, 200);
  agentToken = (await issue({ agent: 'claude' })).token;
  claude = await connect(agentToken);
  ({ token: device, id: deviceId } = await issue({ device: 'laptop', days: null }));
});
after(() => server.stop());

const task = (id: string, title: string, status = 'open', body = 'Text') =>
  `---\nid: ${id}\ntype: task\ntitle: ${title}\nstatus: ${status}\npriority: normal\ntags: []\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\n\n${body}\n`;
const change = (key: string, text: string | null, base: string | null = null) => ({ key, base, text, edited: '2026-12-23T10:00:00Z' });

async function sync(since: number, changes: object[] = []): Promise<any> {
  const reply = await request('POST', '/sync', device, { since, changes });
  assert.equal(reply.status, 200, await reply.clone().text());
  return reply.json();
}
/** Every record after `since`, page by page. */
async function pull(since = 0) {
  const records: any[] = [];
  let page;
  do {
    page = await sync(page?.rev ?? since);
    records.push(...page.records);
  } while (page.more);
  return { rev: page.rev as number, records };
}
const head = async () => (await pull()).rev;

/** A stream connection whose messages are read one at a time. */
async function listen(token = device) {
  const url = server.url('/sync/stream');
  url.protocol = 'ws:';
  const socket = new WebSocket(url, { headers: { authorization: `Bearer ${token}` } });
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
}

test('a token of one kind opens nothing else', async () => {
  const routes = [['POST', '/sync'], ['GET', '/sync/stream'], ['POST', '/sync/restore'], ['PUT', '/sync/todoist/files'], ['PUT', '/sync/todoist'], ['POST', '/sync/todoist/run']] as const;
  for (const secret of [agentToken, ADMIN, 'shards_wrong'])
    for (const [method, path] of routes) assert.equal((await request(method, path, secret)).status, 401, `${method} ${path}`);
  assert.equal((await request('POST', '/mcp', device, '{}')).status, 401);
  assert.equal((await admin('GET', 'tokens', undefined, device)).status, 401);

  for (const body of [{ device: 'laptop', agent: 'x' }, { device: 'laptop', spaces: ['tasks'] }, { device: 'laptop', access: 'read' }, { device: '' }, { device: 'x', days: 0 }])
    assert.equal((await admin('POST', 'tokens', body)).status, 400, JSON.stringify(body));
  const listed = (await (await admin('GET', 'tokens')).json()) as any[];
  assert.deepEqual(listed.map((t) => [t.agent, t.device]), [['claude', undefined], [undefined, 'laptop']]);
  assert.equal((await call(claude, 'shards_task_new', { title: 'No', owner: 'laptop' })).failed, true, 'a device is not a member');
});

/** The identities the core accepts on its next run. */
async function collections() {
  await call(claude, 'shards_task_list');
  const config = await (await admin('GET', 'test/config')).text();
  return JSON.parse(config.match(/^collections = (.*)$/m)?.[1] ?? 'null');
}

test('the identities the laptop uses join the vault, but not as agents', async () => {
  assert.deepEqual(await collections(), ['me', 'claude']);
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'Europe/Berlin', members: ['anna', 'me', 'claude', 'codex'] })).status, 200);
  assert.deepEqual(await collections(), ['me', 'claude', 'anna', 'codex']);
  assert.equal((await call(claude, 'shards_task_new', { title: 'No', owner: 'anna' })).failed, true);
  assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'UTC' })).status, 200);
  assert.deepEqual(((await (await admin('GET', 'vault')).json()) as any).members, ['anna', 'me', 'claude', 'codex'], 'kept when not sent');
  for (const members of [['Claude'], ['Anna', 'anna'], [''], [1], 'anna'])
    assert.equal((await admin('PUT', 'vault', { owner: 'me', timezone: 'UTC', members })).status, 400, JSON.stringify(members));
  await issue({ agent: 'codex' });
  assert.equal((await admin('POST', 'tokens', { agent: 'Anna' })).status, 400, 'a look-alike of a member');
});

test('what an agent does reaches the laptop as one revision per change, and is announced', async () => {
  const stream = await listen();
  const start = await head();
  assert.equal(await stream.next(), JSON.stringify({ rev: start }), 'the current revision on connect');

  const { value } = await call(claude, 'shards_task_new', { title: 'From the cloud' });
  assert.equal(await stream.next(), JSON.stringify({ rev: start + 1 }));
  const first = await sync(start);
  assert.deepEqual([first.rev, first.more, first.records.map((r: any) => [r.key, r.rev])], [start + 1, false, [[value.id, start + 1]]]);
  assert.match(first.records[0].text, /title: From the cloud/);

  await call(claude, 'shards_task_list');
  await stream.quiet();

  // Finishing moves the file to another folder: still one record, one revision.
  await call(claude, 'shards_task_claim', { task_id: value.id });
  await call(claude, 'shards_task_finish', { task_id: value.id });
  assert.equal(await stream.next(), JSON.stringify({ rev: start + 2 }));
  assert.equal(await stream.next(), JSON.stringify({ rev: start + 3 }));
  const after = await sync(start);
  assert.deepEqual(after.records.map((r: any) => [r.key, r.rev]), [[value.id, start + 3]]);
  assert.match(after.records[0].text, /status: done/);
  assert.equal((await sync(after.rev)).records.length, 0);
  stream.close();
});

test('paging returns every record once while writes go on', async () => {
  const start = await head();
  const ids = Array.from({ length: 520 }, (_, i) => `t-page${String(i).padStart(3, '0')}`);
  for (let i = 0; i < ids.length; i += 200) {
    const changes = ids.slice(i, i + 200).map((id) => change(id, task(id, id)));
    const reply = await sync(i ? await head() : start, changes);
    assert.equal(reply.results.length, changes.length);
  }

  const first = await sync(start);
  assert.deepEqual([first.records.length, first.more, first.rev], [500, true, first.records.at(-1).rev]);
  const { value } = await call(claude, 'shards_task_new', { title: 'Meanwhile' });
  await call(claude, 'shards_task_append', { task_id: ids[510], text: 'changed between pages' });
  const rest = await pull(first.rev);
  const seen = [...first.records, ...rest.records].map((r) => r.key);
  assert.equal(seen.length, new Set(seen).size);
  assert.deepEqual(new Set(seen), new Set([...ids, value.id]));
  assert.match(rest.records.find((r) => r.key === ids[510]).text, /changed between pages/);
  assert.equal(rest.rev, await head());

  // A reply is also limited by size.
  const big = await head();
  const large = ['t-big1', 't-big2', 't-big3'].map((id) => change(id, task(id, id, 'open', 'x'.repeat(600_000))));
  await request('POST', '/sync', device, { since: big, changes: large });
  await request('POST', '/sync', device, { since: big, changes: [change('t-big4', task('t-big4', 'big', 'open', 'x'.repeat(600_000)))] });
  const page = await sync(big);
  assert.deepEqual([page.records.length, page.more], [3, true]);
  assert.equal((await sync(page.rev)).records.length, 1);
});

test('a deleted task stays as a tombstone and can be restored for 30 days', async () => {
  const text = task('t-gone', 'Delete me', 'done');
  const start = await head();
  await sync(start, [change('t-gone', text)]);
  const deleted = await sync(start, [change('t-gone', null, text)]);
  assert.deepEqual(deleted.records.map((r: any) => [r.key, r.text]), [['t-gone', null]]);
  const stored = Object.keys(await files());
  assert.ok(!stored.some((path) => path.includes('t-gone')), 'no file, no trash and no lock is stored');

  // The hub hands the core the deleted text, so the same text sent again stays deleted.
  assert.deepEqual((await sync(deleted.rev, [change('t-gone', text)])).records, []);

  const restored = await request('POST', '/sync/restore', device, { key: 't-gone' });
  assert.equal(restored.status, 200);
  assert.deepEqual((await sync(deleted.rev)).records, [{ key: 't-gone', rev: deleted.rev + 1, text }]);
  assert.equal((await files())['tasks/done/t-gone.md'], text);
  assert.equal((await request('POST', '/sync/restore', device, { key: 't-gone' })).status, 404, 'it is not deleted');
  assert.equal((await request('POST', '/sync/restore', device, { key: 't-never' })).status, 404);

  await sync(await head(), [change('t-gone', null, text)]);
  await admin('POST', 'test/age?key=t-gone');
  assert.equal((await request('POST', '/sync/restore', device, { key: 't-gone' })).status, 404, 'too old');
});

test('conflict copies and Todoist files are records, and uploads stop once Todoist is on', async () => {
  const start = await head();
  await sync(start, [change('conflict/t-1.2026-12-23T10-00-00Z.md', 'kept version')]);
  const upload = (stems: Record<string, unknown>) => request('PUT', '/sync/todoist/files', device, { files: stems });
  assert.equal((await upload({ '123': '{"a":1}', status: '{}' })).status, 200);
  assert.deepEqual((await sync(start)).records.map((r: any) => [r.key, r.text]), [
    ['conflict/t-1.2026-12-23T10-00-00Z.md', 'kept version'],
    ['todoist/123', '{"a":1}'],
    ['todoist/status', '{}'],
  ]);

  const before = await files();
  for (const stems of [{ '../x': '' }, { 'a/b': '' }, { '.env': '' }, { '': '' }, { ok: 1 }, { good: '', 'bad stem': '' }])
    assert.equal((await upload(stems as any)).status, 400, JSON.stringify(stems));
  const settings = { enabled: true, projects: ['Inbox'], interval_secs: 300 };
  for (const body of [{ ...settings, base_url: 'https://evil.example' }, { enabled: true }, { ...settings, interval_secs: -1 }, { ...settings, projects: [1] }])
    assert.equal((await request('PUT', '/sync/todoist', device, body)).status, 400, JSON.stringify(body));
  assert.equal((await request('PUT', '/sync/todoist', device, settings)).status, 200);
  assert.equal((await upload({ '456': '{}' })).status, 409);
  assert.deepEqual(await files(), before);
  assert.equal((await request('POST', '/sync/todoist/run', device)).status, 202);
  assert.equal((await request('PUT', '/sync/todoist', device, { ...settings, enabled: false })).status, 200);
  assert.equal((await upload({ '456': '{}' })).status, 200);
});

test('a bad request or a cursor from the future writes nothing', async () => {
  const before = await files();
  const rev = await head();
  const good = change('t-bad', task('t-bad', 'bad'));
  const bodies: unknown[] = [
    'not json', null, [], {}, { since: -1, changes: [] }, { since: 1.5, changes: [] }, { since: 0, changes: {} }, { since: 0, changes: [], extra: 1 },
    { since: 0, changes: [good, { key: 't-x' }] },
    { since: 0, changes: [{ ...good, deleted: 'x' }] },
    { since: 0, changes: [{ ...good, text: 5 }] },
    { since: 0, changes: [{ ...good, edited: 'yesterday' }] },
    { since: 0, changes: Array.from({ length: 201 }, () => good) },
  ];
  for (const body of bodies) assert.equal((await request('POST', '/sync', device, body)).status, 400, JSON.stringify(body)?.slice(0, 200));
  assert.equal((await request('POST', '/sync', device, { since: 0, changes: [change('t-bad', 'x'.repeat(2 << 20))] })).status, 413);
  const ahead = await request('POST', '/sync', device, { since: rev + 1, changes: [good] });
  assert.deepEqual([ahead.status, ((await ahead.json()) as any).kind], [409, 'cursor_ahead']);
  assert.equal((await request('GET', '/sync/stream', device)).status, 426);
  assert.equal((await request('GET', '/sync/nothing', device)).status, 404);
  assert.deepEqual([await files(), await head()], [before, rev]);
});

test('a change that fails gets no revision and no message', async () => {
  const stream = await listen();
  const rev = await head();
  await stream.next();
  const before = await files();
  const good = change('t-lost', task('t-lost', 'Lost'));
  const post = (changes: object[]) => request('POST', '/sync', device, { since: rev, changes });

  assert.equal((await post([good, change('t-fail', 'FAIL')])).status, 500, 'the merge refused');
  await admin('POST', 'test/trap');
  assert.equal((await post([good])).status, 500, 'the merge trapped');
  await admin('POST', 'test/full');
  assert.equal((await post([good])).status, 500, 'the commit failed');
  assert.equal((await call(claude, 'shards_task_new', { title: 'Lost' })).failed, true);
  await admin('POST', 'test/free');

  await stream.quiet();
  assert.deepEqual([await files(), await head()], [before, rev]);
  await post([good]);
  assert.equal(await stream.next(), JSON.stringify({ rev: rev + 1 }));
  stream.close();
});

test('revisions survive a restart', async () => {
  const before = await pull();
  await server.stop();
  await server.start();
  claude = await connect(agentToken);
  assert.deepEqual(await pull(), before);
  await call(claude, 'shards_task_new', { title: 'After' });
  assert.equal(await head(), before.rev + 1);
});

test('revoking or expiring a device closes its stream', async () => {
  const revoked = await issue({ device: 'revoked' });
  const expired = await issue({ device: 'expired' });
  const [a, b, stays] = [await listen(revoked.token), await listen(expired.token), await listen()];
  for (const stream of [a, b, stays]) await stream.next();

  assert.equal((await admin('DELETE', `tokens/${revoked.id}`)).status, 204);
  assert.equal(await a.closed, 1008);
  await admin('POST', `test/expire?id=${expired.id}`);
  await b.quiet();
  await call(claude, 'shards_task_new', { title: 'Announce' });
  assert.equal(await b.closed, 1008);
  assert.match(await stays.next(), /"rev"/);
  assert.equal((await request('POST', '/sync', expired.token, { since: 0, changes: [] })).status, 401);
  stays.close();
});
