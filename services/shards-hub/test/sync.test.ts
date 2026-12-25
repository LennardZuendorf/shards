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

/** A request body as a laptop sends it: a new id whenever it carries changes. */
const body = (since: number, changes: unknown[] = [], epoch: string | null = null) => ({ since, epoch, request: changes.length ? crypto.randomUUID() : null, changes });

async function sync(since: number, changes: object[] = []): Promise<any> {
  const reply = await request('POST', '/sync', device, body(since, changes));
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

const listen = (token = device) => server.listen(token);

test('a token of one kind opens nothing else', async () => {
  const routes = [['POST', '/sync'], ['GET', '/sync/stream'], ['POST', '/sync/restore'], ['PUT', '/sync/todoist/files'], ['PUT', '/sync/todoist'], ['POST', '/sync/todoist/run']] as const;
  for (const secret of [agentToken, ADMIN, 'shards_wrong'])
    for (const [method, path] of routes) assert.equal((await request(method, path, secret)).status, 401, `${method} ${path}`);
  assert.equal((await request('POST', '/mcp', device, '{}')).status, 401);
  assert.equal((await admin('GET', 'tokens', undefined, device)).status, 401);

  for (const body of [{ device: 'laptop', agent: 'x' }, { device: 'laptop', spaces: ['tasks'] }, { device: 'laptop', access: 'read' }, { device: '' }, { device: 'shards-hub' }, { device: 'Shards-Hub' }, { device: 'x', days: 0 }])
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
  await request('POST', '/sync', device, body(big, large));
  await request('POST', '/sync', device, body(big, [change('t-big4', task('t-big4', 'big', 'open', 'x'.repeat(600_000)))]));
  const page = await sync(big);
  assert.deepEqual([page.records.length, page.more], [3, true]);
  assert.equal((await sync(page.rev)).records.length, 1);
});

test('a deleted task stays as a tombstone and can be restored for 30 days', async () => {
  const text = task('t-gone', 'Delete me', 'done');
  const start = await head();
  // What a laptop holds as its base is the hub's own form of the task, not what it first sent.
  const [first] = (await sync(start, [change('t-gone', text)])).records;
  const kept: string = first.text;
  const deleted = await sync(start, [change('t-gone', null, kept)]);
  assert.deepEqual(deleted.records.map((r: any) => [r.key, r.text]), [['t-gone', null]]);
  const stored = Object.keys(await files());
  assert.ok(!stored.some((path) => path.includes('t-gone')), 'no file, no trash and no lock is stored');

  // The hub hands the core the deleted text, so a laptop that only still holds it does not bring it
  // back, and the answer says so although no file changed.
  const again = await sync(deleted.rev, [change('t-gone', kept, kept)]);
  assert.deepEqual([again.results[0].status, again.records], ['merged', [{ key: 't-gone', rev: deleted.rev + 1, text: null }]]);

  const restored = await request('POST', '/sync/restore', device, { key: 't-gone' });
  assert.equal(restored.status, 200);
  assert.deepEqual((await sync(again.rev)).records, [{ key: 't-gone', rev: again.rev + 1, text: kept }]);
  assert.equal((await files())['tasks/done/t-gone.md'], kept);
  assert.equal((await request('POST', '/sync/restore', device, { key: 't-gone' })).status, 404, 'it is not deleted');
  assert.equal((await request('POST', '/sync/restore', device, { key: 't-never' })).status, 404);

  await sync(await head(), [change('t-gone', null, kept)]);
  await admin('POST', 'test/age?key=t-gone');
  assert.equal((await request('POST', '/sync/restore', device, { key: 't-gone' })).status, 404, 'too old');
});

test('conflict copies and Todoist files are records, and uploads stop once Todoist is on', async () => {
  const start = await head();
  // Two titles from one base: the hub keeps the losing version, and that copy is a record.
  const [made] = (await sync(start, [change('t-both', task('t-both', 'Base'))])).records;
  const retitled = (title: string) => (made.text as string).replace('title: Base', `title: ${title}`);
  await sync(start, [{ ...change('t-both', retitled('Hub'), made.text), edited: '2026-12-01T12:00:00Z' }]);
  const merged = await sync(start, [{ ...change('t-both', retitled('Laptop'), made.text), edited: '2026-12-02T00:00:00Z' }]);
  assert.equal(merged.results[0].status, 'conflict');
  const conflicts = merged.records.filter((r: any) => r.key.startsWith('conflict/'));
  assert.equal(conflicts.length, 1);
  const [copy] = conflicts;
  assert.match(copy.key, /^conflict\/t-both\.\w+\.md$/);
  // The later edit is the task now, and the copy holds the one that lost.
  assert.match(merged.records.find((r: any) => r.key === 't-both').text, /title: Laptop/);
  assert.match(copy.text, /title: Hub/);
  // A device can only delete a kept version, never write one.
  const written = await sync(start, [change('conflict/mine.md', 'text')]);
  assert.equal(written.results[0].status, 'invalid');
  assert.ok(!written.records.some((r: any) => r.key === 'conflict/mine.md'));
  const dropped = await sync(merged.rev, [change(copy.key, null, copy.text)]);
  assert.deepEqual(dropped.records.map((r: any) => [r.key, r.text]), [[copy.key, null]]);

  const upload = (stems: Record<string, unknown>) => request('PUT', '/sync/todoist/files', device, { files: stems });
  assert.equal((await upload({ '123': '{"a":1}', status: '{}' })).status, 200);
  assert.deepEqual((await sync(dropped.rev)).records.map((r: any) => [r.key, r.text]), [
    ['todoist/123', '{"a":1}'],
    ['todoist/status', '{}'],
  ]);

  const before = await files();
  // Once Todoist is on, its runs write the status file. Everything else must stay as it was.
  const butStatus = ({ '.shards/todoist/status.json': _, ...rest }: Record<string, string>) => rest;
  for (const stems of [{ '../x': '' }, { 'a/b': '' }, { '.env': '' }, { '': '' }, { ok: 1 }, { good: '', 'bad stem': '' }])
    assert.equal((await upload(stems as any)).status, 400, JSON.stringify(stems));
  const settings = { enabled: true, projects: ['Inbox'], interval_secs: 300 };
  for (const body of [{ ...settings, base_url: 'https://evil.example' }, { enabled: true }, { ...settings, interval_secs: -1 }, { ...settings, projects: [1] }])
    assert.equal((await request('PUT', '/sync/todoist', device, body)).status, 400, JSON.stringify(body));
  assert.equal((await request('PUT', '/sync/todoist', device, settings)).status, 200);
  assert.equal((await upload({ '456': '{}' })).status, 409);
  assert.deepEqual(butStatus(await files()), butStatus(before));
  assert.equal((await request('POST', '/sync/todoist/run', device)).status, 202);
  assert.equal((await request('PUT', '/sync/todoist', device, { ...settings, enabled: false })).status, 200);
  assert.equal((await request('POST', '/sync/todoist/run', device)).status, 409, 'nothing would run');
  assert.equal((await upload({ '456': '{}' })).status, 200);
});

test('a bad request or a cursor from the future writes nothing', async () => {
  const before = await files();
  const rev = await head();
  const good = change('t-bad', task('t-bad', 'bad'));
  const bodies: unknown[] = [
    'not json', null, [], {}, body(-1), body(1.5), { ...body(0), changes: {} }, { ...body(0), extra: 1 }, { since: 0, changes: [] },
    { ...body(0), epoch: 1 }, { ...body(0), request: 'x' }, { ...body(0, [good]), request: null }, { ...body(0, [good]), request: 'a b' },
    body(0, [good, { key: 't-x' }]),
    body(0, [{ ...good, deleted: 'x' }]),
    body(0, [{ ...good, text: 5 }]),
    body(0, [{ ...good, edited: 'yesterday' }]),
    body(0, Array.from({ length: 201 }, () => good)),
  ];
  for (const bad of bodies) assert.equal((await request('POST', '/sync', device, bad)).status, 400, JSON.stringify(bad)?.slice(0, 200));
  assert.equal((await request('POST', '/sync', device, body(0, [change('t-bad', 'x'.repeat(2 << 20))]))).status, 413);
  const lost = async (input: object) => {
    const reply = await request('POST', '/sync', device, input);
    return [reply.status, ((await reply.json()) as any).kind];
  };
  assert.deepEqual(await lost(body(rev + 1, [good])), [409, 'cursor_ahead']);
  assert.deepEqual(await lost(body(0, [good], 'another-hub')), [409, 'other_hub']);
  const { epoch } = await sync(0);
  assert.equal((await request('POST', '/sync', device, body(0, [], epoch))).status, 200);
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
  const bad = change('t-fail', 'FAIL');
  const post = (changes: object[]) => request('POST', '/sync', device, body(rev, changes));

  const refused = (await (await post([bad])).json()) as any;
  assert.deepEqual([refused.results[0].status, refused.rev, refused.records], ['invalid', rev, []], 'the merge refused');
  /** The mark tells the laptop that it may drop the request and send the changes one by one. */
  const failed = async (what: string) => {
    const reply = await post([good]);
    assert.deepEqual([reply.status, ((await reply.json()) as any).kind], [500, 'nothing_stored'], what);
  };
  await admin('POST', 'test/trap');
  await failed('the merge trapped');
  await admin('POST', 'test/full');
  await failed('the commit failed');
  assert.equal((await call(claude, 'shards_task_new', { title: 'Lost' })).failed, true);
  await admin('POST', 'test/free');

  await stream.quiet();
  assert.deepEqual([await files(), await head()], [before, rev]);
  // Next to a good change the bad one gets its own verdict and still no revision.
  const mixed = (await (await post([good, bad])).json()) as any;
  assert.deepEqual([mixed.results.map((r: any) => r.status), mixed.rev, mixed.records.map((r: any) => r.key)], [['merged', 'invalid'], rev + 1, ['t-lost']]);
  assert.equal(await stream.next(), JSON.stringify({ rev: rev + 1 }));
  await stream.quiet();
  stream.close();
});

test('a repeated request is answered with the stored verdicts and applies nothing', async () => {
  const [made] = (await sync(await head(), [change('t-once', task('t-once', 'Once'))])).records.filter((r: any) => r.key === 't-once');
  const rev = await head();
  const append = body(rev, [change('t-once', `${made.text}more\n`, made.text)]);
  const send = async (token = device) => (await (await request('POST', '/sync', token, append)).json()) as any;

  const first = await send();
  await call(claude, 'shards_task_update', { task_id: 't-once', title: 'Changed since' });
  const since = await head();
  const repeat = await send();
  assert.deepEqual([repeat.results, await head()], [first.results, since]);
  assert.match(repeat.records.find((r: any) => r.key === 't-once').text, /Changed since/);

  // A new token for the same device still finds it. Another device's applies it again, harmlessly.
  await send((await issue({ device: 'laptop' })).token);
  assert.equal(await head(), since);
  await send((await issue({ device: 'other' })).token);
  const text = (await files())['tasks/open/t-once.md'] as string;
  assert.equal(text.split('more').length, 2);
});

test('a kept text that differs from the one sent gets a revision even if no file changed', async () => {
  const [made] = (await sync(await head(), [change('t-kept', task('t-kept', 'Kept'))])).records.filter((r: any) => r.key === 't-kept');
  await call(claude, 'shards_task_update', { task_id: 't-kept', title: 'Newer' });
  const rev = await head();
  // A delete of an older text loses against the edit, and writes nothing.
  const stale = await sync(rev, [change('t-kept', null, made.text)]);
  assert.deepEqual([stale.results[0].status, stale.rev, stale.records.map((r: any) => r.key)], ['merged', rev + 1, ['t-kept']]);
  // Once the laptop holds what the hub kept, nothing moves.
  const held = stale.records[0].text;
  const same = await sync(stale.rev, [change('t-kept', held, held)]);
  assert.deepEqual([same.results[0].status, same.rev, same.records], ['accepted', stale.rev, []]);
  // The core puts a removed task line back. It says `accepted`, yet the laptop must hear it.
  const without = held.split('\n').filter((line: string) => !line.startsWith('- [')).join('\n');
  assert.notEqual(without, held);
  const cut = await sync(same.rev, [change('t-kept', without, held)]);
  assert.deepEqual(cut.records.map((r: any) => [r.key, r.text]), [['t-kept', held]]);
});

test('only the device that turned Todoist on changes it while it is on', async () => {
  const other = (await issue({ device: 'desk' })).token;
  const put = async (token: string, enabled: boolean) => (await request('PUT', '/sync/todoist', token, { enabled, projects: [], interval_secs: 0 })).status;
  assert.equal(await put(device, true), 200);
  assert.deepEqual([await put(other, true), await put(other, false)], [409, 409]);
  assert.equal(await put((await issue({ device: 'laptop' })).token, true), 200, 'a new token of that device');
  assert.equal(await put(device, false), 200);
  // A lost laptop: once its tokens are revoked, another one can take Todoist over.
  const lost = await issue({ device: 'lost' });
  assert.equal(await put(lost.token, true), 200);
  assert.equal(await put(other, false), 409);
  assert.equal((await admin('DELETE', `tokens/${lost.id}`)).status, 204);
  assert.equal(await put(other, true), 200);
  assert.equal(await put(other, false), 200);
});

test('revisions survive a restart', async () => {
  const before = await pull();
  const { epoch } = await sync(0);
  await server.stop();
  await server.start();
  claude = await connect(agentToken);
  assert.deepEqual(await pull(), before);
  assert.equal((await sync(0)).epoch, epoch, 'the same hub');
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
  assert.equal((await request('POST', '/sync', expired.token, body(0))).status, 401);
  stays.close();
});
