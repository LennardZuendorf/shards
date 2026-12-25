/** The hub's Todoist timer on the real Durable Object, against a Todoist in this process. */
import assert from 'node:assert/strict';
import { after, before, afterEach, test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import type { Client } from '@modelcontextprotocol/client';
import { FakeTodoist, task } from './fake-todoist.ts';
import { call, hub } from './harness.ts';

const TOKEN = 'todoist-token-0123456789abcdef';
const todoist = new FakeTodoist();
let vaults = 0;
const running = new Set<ReturnType<typeof hub>>();

before(() => todoist.start());
after(() => todoist.stop());
afterEach(async () => {
  todoist.fault = () => false;
  for (const server of running) await server.stop();
  running.clear();
});

/** A new, empty hub with one agent and one laptop. */
async function fresh(vars: Record<string, string> = { TODOIST_TOKEN: TOKEN }) {
  const server = hub(`.wrangler/todoist-${++vaults}`);
  await server.start({ TODOIST_URL: todoist.url, ...vars });
  running.add(server);
  assert.equal((await server.admin('PUT', 'vault', { owner: 'me', timezone: 'UTC' })).status, 200);
  const agent: Client = await server.connect((await server.issue({ agent: 'claude' })).token);
  const device: string = (await server.issue({ device: 'laptop' })).token;

  const get = async (path: string): Promise<any> => (await server.admin('GET', `test/${path}`)).json();
  const runs = (): Promise<number> => get('runs');
  /** Resolves once more than `count` runs have ended. */
  const ended = async (count: number) => {
    while ((await runs()) <= count) await sleep(20);
  };
  const reply = async (method: string, path: string, body?: unknown): Promise<any> => {
    const response = await server.request(method, path, device, body);
    assert.ok(response.ok, `${method} ${path}: ${response.status} ${await response.clone().text()}`);
    return response.status === 202 ? null : response.json();
  };
  const settings = (enabled: boolean, interval_secs = 0) => reply('PUT', '/sync/todoist', { enabled, projects: ['Work'], interval_secs });
  const sync = (since: number, changes: object[] = []) => reply('POST', '/sync', { since, epoch: null, request: changes.length ? crypto.randomUUID() : null, changes });
  /** Every record, by key. */
  const records = async (): Promise<Map<string, string | null>> => {
    const all = new Map<string, string | null>();
    let page;
    do {
      page = await sync(page?.rev ?? 0);
      for (const record of page.records) all.set(record.key, record.text);
    } while (page.more);
    return all;
  };
  const edit = async (needle: string, from: string, to: string) => {
    const [key, text] = find(await records(), needle);
    const done = await sync(0, [{ key, base: text, text: text.replace(from, to), edited: new Date().toISOString() }]);
    assert.notEqual(done.results[0].status, 'invalid', JSON.stringify(done.results));
  };
  const status = async () => JSON.parse((await records()).get('todoist/status') ?? 'null');
  /** Turn Todoist on, or ask for a run, and wait until that run has ended. */
  const run = async (start: () => Promise<unknown> = () => reply('POST', '/sync/todoist/run')) => {
    const count = await runs();
    await start();
    await ended(count);
  };
  const enable = (interval_secs = 0) => run(() => settings(true, interval_secs));

  return { server, agent, device, reply, settings, sync, records, edit, status, run, enable, runs, ended, get };
}

/** The one task record that holds `needle`. */
function find(records: Map<string, string | null>, needle: string): [key: string, text: string] {
  const found = [...records].filter(([key, text]) => key.startsWith('t-') && text?.includes(needle));
  assert.equal(found.length, 1, `${needle}: ${found.map(([key]) => key)}`);
  return found[0] as [string, string];
}
const tasksIn = (records: Map<string, string | null>) => [...records].filter(([key, text]) => key.startsWith('t-') && text !== null);
const two = () => todoist.reset(task('100', 'Write report'), task('101', 'Book flights'));
/** Change both mirrored tasks on the hub, so that the next run has two requests to send. */
async function retitleBoth(vault: Awaited<ReturnType<typeof fresh>>) {
  for (const title of ['Write report', 'Book flights']) await vault.edit(title, `title: ${title}`, `title: ${title} v2`);
  todoist.log = [];
}
const secondPost = () => {
  let seen = 0;
  return (line: string) => line.startsWith('POST') && ++seen === 2;
};

test('turning Todoist on runs it: tasks reach the laptop, and an agent change reaches Todoist', async () => {
  two();
  const vault = await fresh();
  const stream = await vault.server.listen(vault.device);
  assert.equal(await stream.next(), '{"rev":0}');
  await vault.enable();
  assert.match(await stream.next(), /"rev":[1-9]/);
  const [id] = find(await vault.records(), 'Write report');
  assert.equal(tasksIn(await vault.records()).length, 2);
  assert.equal((await vault.status()).state, 'idle');

  assert.equal((await call(vault.agent, 'shards_task_update', { task_id: id, title: 'Write the annual report' })).failed, false);
  await vault.run();
  assert.equal(todoist.tasks.get('100')?.content, 'Write the annual report');
  stream.close();
});

test('a handover of bases duplicates nothing and leaves a deleted task deleted', async () => {
  const weekly = { date: '2026-12-30', string: 'every week', is_recurring: true };
  todoist.reset(task('100', 'Write report'), task('101', 'Book flights'), task('102', 'Water plants', { due: weekly }));
  // The vault as a laptop would have it: tasks, bases, and the marker of one task deleted here.
  // A recurring task stays open in Todoist then, so only the marker keeps it from coming back.
  const laptop = await fresh();
  await laptop.enable();
  const [gone, text] = find(await laptop.records(), 'Water plants');
  await laptop.sync(0, [{ key: gone, base: text, text: null, edited: new Date().toISOString() }]);
  await laptop.run();
  await laptop.settings(false);
  const had = await laptop.records();
  assert.equal(todoist.tasks.get('102')?.checked, false);
  const stems = [...had].flatMap(([key, value]) => (key.startsWith('todoist/') && key !== 'todoist/status' && value !== null ? [[key.slice(8), value]] : []));
  assert.deepEqual(stems.map(([stem]) => stem).sort(), ['100', '101', 'deleted/102']);

  const vault = await fresh();
  await vault.sync(0, tasksIn(had).map(([key, value]) => ({ key, base: null, text: value, edited: new Date().toISOString() })));
  await vault.reply('PUT', '/sync/todoist/files', { files: Object.fromEntries(stems) });
  todoist.log = [];
  // New since the handover: it shows that the run really pulled.
  todoist.tasks.set('103', task('103', 'Renew passport'));
  await vault.enable();

  const now = await vault.records();
  find(now, 'Renew passport');
  assert.deepEqual(tasksIn(now).map(([key]) => key).sort(), [...tasksIn(had).map(([key]) => key), find(now, 'Renew passport')[0]].sort());
  assert.ok(![...now.values()].some((value) => value?.includes('title: Water plants')));
  assert.deepEqual(todoist.posts(), []);
  assert.equal((await vault.status()).state, 'idle');
});

test('a laptop sync and an agent call during a paused run both succeed and lose nothing', async () => {
  two();
  const vault = await fresh();
  await vault.enable();
  const [id] = find(await vault.records(), 'Write report');
  const count = await vault.runs();
  const paused = todoist.hold((line) => line === 'GET /api/v1/tasks');
  await vault.reply('POST', '/sync/todoist/run');
  await paused.arrived;

  assert.equal((await call(vault.agent, 'shards_task_update', { task_id: id, title: 'Changed by an agent' })).failed, false);
  await vault.edit('Book flights', 'title: Book flights', 'title: Changed on the laptop');
  assert.equal((await call(vault.agent, 'shards_task_new', { title: 'Made meanwhile' })).failed, false);
  // Half an emoji: the core refuses the whole request, which must not stop the run.
  assert.equal((await call(vault.agent, 'shards_search', { query: 'cut \ud83d' })).failed, true);
  assert.equal(await vault.runs(), count, 'the run was still paused');
  paused.release();
  await vault.ended(count);
  assert.equal((await vault.status()).state, 'idle');
  await vault.run();

  assert.deepEqual([todoist.tasks.get('100')?.content, todoist.tasks.get('101')?.content], ['Changed by an agent', 'Changed on the laptop']);
  const now = await vault.records();
  for (const title of ['Changed by an agent', 'Changed on the laptop', 'Made meanwhile']) find(now, `title: ${title}`);
  assert.equal(tasksIn(now).length, 3);
});

test('a run that dies part-way keeps what it finished and the next run sends nothing twice', async () => {
  two();
  const vault = await fresh();
  await vault.enable();
  await retitleBoth(vault);
  const second = secondPost();
  todoist.fault = (line, response) => second(line) && (response.destroy(), true);
  await vault.run();
  const [sent, lost] = todoist.posts();
  const failed = await vault.status();
  assert.deepEqual([failed.state, failed.consecutive_failures], ['error', 1]);
  assert.match(failed.last_error, /stopped early/);
  const base = JSON.parse((await vault.records()).get(`todoist/${sent?.split('/').at(-1)}`) as string);
  assert.match(base.snapshot.title, / v2$/, 'the first push stayed recorded');

  todoist.reset(...todoist.tasks.values());
  await vault.run();
  assert.deepEqual(todoist.posts(), [lost]);
  assert.equal((await vault.status()).state, 'idle');
  assert.deepEqual([...todoist.tasks.values()].map((t) => t.content).sort(), ['Book flights v2', 'Write report v2']);
});

test('a vault reload during a run stops it, and the next run sends nothing twice', async () => {
  two();
  const vault = await fresh();
  await vault.enable();
  await retitleBoth(vault);
  const count = await vault.runs();
  const paused = todoist.hold(secondPost());
  await vault.reply('POST', '/sync/todoist/run');
  await paused.arrived;
  // A call that traps makes the hub reload its memory.
  await vault.server.admin('POST', 'test/trap');
  assert.equal((await call(vault.agent, 'shards_task_new', { title: 'Lost' })).failed, true);
  paused.release();
  await vault.ended(count);
  const failed = await vault.status();
  assert.equal(failed.state, 'error');
  assert.match(failed.last_error, /stopped early \(the vault was reloaded\)/);
  assert.ok((await vault.get('logs')).includes('todoist run stopped the vault was reloaded'));
  assert.equal(todoist.posts().length, 2);

  todoist.log = [];
  await vault.run();
  // Todoist applied the second push although the hub dropped its reply.
  assert.deepEqual(todoist.posts(), []);
  assert.equal((await vault.status()).state, 'idle');
  const now = await vault.records();
  for (const title of ['Write report v2', 'Book flights v2']) find(now, `title: ${title}`);
  assert.equal(tasksIn(now).length, 2);
});

test('switching Todoist off waits for the running request and sends no other', async () => {
  two();
  const vault = await fresh();
  await vault.enable(300);
  await retitleBoth(vault);
  const logged = (await vault.get('logs')).length;
  const paused = todoist.hold((line) => line.startsWith('POST'));
  await vault.reply('POST', '/sync/todoist/run');
  await paused.arrived;

  let returned = false;
  const off = vault.settings(false, 300).then(() => (returned = true));
  await sleep(200);
  assert.equal(returned, false, 'the run has not ended');
  paused.release();
  await off;
  const requests = todoist.log.length;
  assert.equal(todoist.posts().length, 1);
  const status = await vault.status();
  assert.deepEqual([status.state, status.last_error, status.consecutive_failures, status.next_due], ['off', null, 0, null]);
  assert.equal((await vault.get('logs')).length, logged, 'nothing is logged as a stopped run');
  assert.equal(await vault.get('alarm'), null);
  await assert.rejects(vault.reply('POST', '/sync/todoist/run'), /409/);
  await sleep(200);
  assert.equal(todoist.log.length, requests);
});

test('with no repeat planned, the status names no next run', async () => {
  two();
  const vault = await fresh();
  const due = async () => (await vault.status()).next_due;
  await vault.enable(300);
  assert.ok(await due());
  await vault.enable(0);
  assert.equal(await due(), null, 'a successful run');

  await vault.enable(300);
  todoist.fault = (_line, response) => (response.writeHead(500).end(), true);
  await vault.enable(0);
  assert.deepEqual([(await vault.status()).state, await due()], ['error', null], 'a failed run');
  todoist.fault = () => false;

  // Switched off with no run active.
  await vault.enable(300);
  await vault.settings(false);
  const off = await vault.status();
  assert.deepEqual([off.state, off.last_error, off.consecutive_failures, off.next_due], ['off', null, 0, null]);
});

test('switching off after a failed run drops the error and adds no failure', async () => {
  two();
  const vault = await fresh();
  todoist.fault = (_line, response) => (response.writeHead(500).end(), true);
  await vault.enable(300);
  await vault.settings(false);
  const off = await vault.status();
  assert.deepEqual([off.state, off.last_error, off.consecutive_failures, off.next_due], ['off', null, 1, null]);
});

test('a reply that is too large is named in the status and the log', async () => {
  two();
  const vault = await fresh();
  todoist.fault = (_line, response) => (response.writeHead(200).end('x'.repeat(9 << 20)), true);
  await vault.enable();
  assert.match((await vault.status()).last_error, /stopped early \(the reply is over 8 MiB\)/);
  assert.ok((await vault.get('logs')).includes('todoist run stopped the reply is over 8 MiB'));
});

test('a task reopened on the hub is active again in Todoist', async () => {
  two();
  const vault = await fresh();
  await vault.enable();
  const [id] = find(await vault.records(), 'Write report');
  assert.equal((await call(vault.agent, 'shards_task_finish', { task_id: id })).failed, false);
  await vault.run();
  assert.equal(todoist.tasks.get('100')?.checked, true);

  assert.equal((await call(vault.agent, 'shards_task_update', { task_id: id, status: 'open' })).failed, false);
  todoist.log = [];
  await vault.run();
  assert.ok(todoist.posts().includes('POST /api/v1/tasks/100/reopen'), String(todoist.posts()));
  assert.deepEqual([todoist.tasks.get('100')?.checked, todoist.tasks.get('100')?.completed_at], [false, null]);
});

test("an agent's task and a Todoist import get the long ids of a synced vault", async () => {
  two();
  const vault = await fresh();
  await vault.enable();
  const made = (await call(vault.agent, 'shards_task_new', { title: 'From an agent' })).value.id;
  const ids = tasksIn(await vault.records()).map(([key]) => key);
  assert.equal(ids.length, 3);
  assert.ok(ids.includes(made));
  for (const id of ids) assert.match(id, /^t-[0-9A-Z]{8,}$/i);
});

test('without a token a run only says so, and the token never appears where it could be read', async () => {
  two();
  const bare = await fresh({});
  await call(bare.agent, 'shards_task_new', { title: 'Mine' });
  const { '.shards/todoist/status.json': _, ...before } = await bare.server.files();
  await bare.enable();
  const none = await bare.status();
  assert.deepEqual([none.state, /TODOIST_TOKEN/.test(none.last_error)], ['error', true]);
  const { '.shards/todoist/status.json': __, ...unchanged } = await bare.server.files();
  assert.deepEqual(unchanged, before);
  assert.equal(todoist.log.length, 0);

  const vault = await fresh();
  const replies = [JSON.stringify(await vault.settings(true))];
  await vault.ended(0);
  // Todoist echoing the token in an error, and a connection that drops, are the two ways in.
  todoist.fault = (_line, response) => (response.writeHead(500).end(`bad token ${TOKEN}`), true);
  await vault.run();
  todoist.fault = (_line, response) => (response.destroy(), true);
  await vault.run();
  assert.ok(todoist.log.every((entry) => entry.authorization === `Bearer ${TOKEN}`));
  const logs: string[] = await vault.get('logs');
  assert.ok(logs.length > 0);
  replies.push(JSON.stringify(await vault.sync(0)), JSON.stringify(await vault.server.files()), JSON.stringify(logs));
  assert.ok(!replies.join('\n').includes(TOKEN));
});

test('the next run is planned from the interval, at least 60 s away, also when a run fails', async () => {
  two();
  const vault = await fresh();
  await vault.enable(0);
  assert.equal(await vault.get('alarm'), null);

  for (const [interval, wait] of [[300, 300], [10, 60]] as const) {
    for (const broken of [false, true]) {
      if (broken) todoist.fault = (_line, response) => (response.writeHead(500).end(), true);
      const from = Date.now();
      await vault.enable(interval);
      const alarm: number = await vault.get('alarm');
      assert.ok(alarm >= from + wait * 1000 && alarm <= Date.now() + wait * 1000, `${interval}: ${alarm - from}`);
      const status = await vault.status();
      assert.deepEqual([status.state, Math.abs(Date.parse(status.next_due) - alarm) < 1000], [broken ? 'error' : 'idle', true]);
      todoist.fault = () => false;
    }
  }
});

test('a run that hits the storage limit says so in its status', async () => {
  two();
  const vault = await fresh();
  await call(vault.agent, 'shards_task_new', { title: 'Mine' });
  await vault.server.admin('GET', 'test/limit?bytes=100');
  await vault.enable();
  const status = await vault.status();
  assert.equal(status.state, 'error');
  assert.match(status.last_error, /storage limit of 40 MiB is reached/);
  assert.equal(tasksIn(await vault.records()).length, 1, 'nothing from Todoist was stored');
});
