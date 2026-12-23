import assert from 'node:assert/strict';
import { after, before, beforeEach, test } from 'node:test';
import { unstable_startWorker as startWorker } from 'wrangler';
import { FakeTodoist, task, type Task } from './fake-todoist.ts';

const todoist = new FakeTodoist();
let worker: Awaited<ReturnType<typeof startWorker>>;
let url: URL;

before(async () => {
  await todoist.start();
  worker = await startWorker({ config: `${import.meta.dirname}/todoist/wrangler.jsonc`, dev: { server: { port: 0 }, inspector: false, logLevel: 'error', watch: false } });
  await worker.ready;
  url = await worker.url;
});
after(async () => {
  await worker.dispose();
  todoist.stop();
});
beforeEach(async () => {
  await fetch(new URL('/reset', url));
  todoist.reset(task('100', 'Write report'), task('101', 'Book flights'));
});

const post = async (path: string, body: unknown): Promise<any> => (await fetch(new URL(path, url), { method: 'POST', body: JSON.stringify(body) })).json();
const run = (body: object = {}): Promise<any> => post(`/run?todoist=${encodeURIComponent(todoist.url)}`, body);
const files = async (): Promise<Record<string, string>> => (await fetch(new URL('/files', url))).json() as any;
const status = async () => JSON.parse((await files())['.shards/todoist/status.json'] ?? 'null');
async function call(tool: string, args: object) {
  const reply = await post('/call', { tool, args });
  assert.ok(reply.ok && !reply.ok.isError, JSON.stringify(reply));
  return JSON.parse(reply.ok.content[0].text);
}
/** The one task file that holds `needle`. */
async function file(needle: string) {
  const found = Object.entries(await files()).filter(([path, text]) => path.startsWith('tasks/') && !path.includes('/.') && text.includes(needle));
  assert.equal(found.length, 1, `${needle}: ${found.map(([path]) => path)}`);
  const [path, text] = found[0] as [string, string];
  return { path, text, id: text.match(/^id: (\S+)$/m)?.[1] as string };
}
async function synced(body: object = {}) {
  const result = await run(body);
  assert.ok(result.reply?.ok, JSON.stringify(result));
  return result.reply.ok;
}

test('a pull creates tasks, publishes the outcome with next_due, and the token stays outside', async () => {
  assert.deepEqual(await synced({ next_due: '2026-12-23T12:05:00Z' }), { pulled: 2, pushed: 0, conflicts: 0, failed: 0 });
  assert.match((await file('Write report')).text, /todoist_id: ["']?100/);
  const now = await status();
  assert.deepEqual([now.state, now.source, now.next_due, now.last_report.pulled], ['idle', 'hub', '2026-12-23T12:05:00Z', 2]);
  assert.ok(todoist.log.length > 3 && todoist.log.every((entry) => entry.authorization?.startsWith('Bearer todoist-token-')));
  const { token, received } = (await (await fetch(new URL('/received', url))).json()) as { token: string; received: string[] };
  assert.ok(received.length > 6);
  assert.ok(!received.join('\n').includes(token), 'the WASM side never sees the token');
  assert.ok(!JSON.stringify(await files()).includes(token));
});

test('edits travel both ways and completed tasks close on the other side', async () => {
  await synced();
  await call('shards_task_update', { task_id: (await file('Write report')).id, title: 'Write the annual report' });
  Object.assign(todoist.tasks.get('101') as Task, { content: 'Book trains', updated_at: '2026-12-05T00:00:00Z' });
  todoist.log = [];
  assert.equal((await synced()).pushed, 1);
  assert.equal(todoist.tasks.get('100')?.content, 'Write the annual report');
  await file('Book trains');

  Object.assign(todoist.tasks.get('101') as Task, { checked: true, completed_at: '2026-12-06T00:00:00Z' });
  await call('shards_task_finish', { task_id: (await file('annual report')).id });
  todoist.log = [];
  await synced();
  assert.match((await file('Book trains')).path, /tasks\/done\//);
  // Finishing also adds an outcome to the body, which goes out first.
  assert.deepEqual(todoist.posts(), ['POST /api/v1/tasks/100', 'POST /api/v1/tasks/100/close']);
  assert.equal(todoist.tasks.get('100')?.checked, true);
});

test('a file written by another call during a pause is seen by the run, and nothing is lost', async () => {
  await synced();
  const { id } = await file('Write report');
  let during: string | undefined;
  todoist.fault = async (line) => {
    if (line === 'GET /api/v1/tasks' && !during) during = (await call('shards_task_update', { task_id: id, title: 'Changed while paused' })).id;
    return false;
  };
  assert.equal((await synced()).pushed, 1);
  assert.ok(during);
  assert.equal(todoist.tasks.get('100')?.content, 'Changed while paused');
  await file('Changed while paused');
});

test('a run that dies part-way keeps what it finished and the next run sends nothing twice', async () => {
  await synced();
  for (const name of ['Write report', 'Book flights']) await call('shards_task_update', { task_id: (await file(name)).id, title: `${name} v2` });
  todoist.log = [];
  todoist.fault = (line, response) => line === 'POST /api/v1/tasks/101' && (response.destroy(), true);
  const lost = await run();
  assert.ok(lost.trapped, JSON.stringify(lost));
  assert.equal((await status()).state, 'running', 'the trapped run recorded no outcome');
  assert.equal(JSON.parse((await files())['.shards/todoist/100.json'] as string).snapshot.title, 'Write report v2');

  todoist.fault = () => false;
  todoist.log = [];
  assert.equal((await synced()).pushed, 1);
  assert.deepEqual(todoist.posts(), ['POST /api/v1/tasks/101']);
  assert.equal(todoist.tasks.get('101')?.content, 'Book flights v2');
});

test('a 429 is retried', async () => {
  let limited = 2;
  todoist.fault = (line, response) => line === 'GET /api/v1/projects' && limited-- > 0 && (response.writeHead(429, { 'retry-after': '0' }).end(), true);
  assert.equal((await synced()).pulled, 2);
  assert.equal(todoist.log.filter((entry) => entry.line === 'GET /api/v1/projects').length, 3);
});

test('a 429 that does not end fails the run after three retries', async () => {
  todoist.fault = (_line, response) => (response.writeHead(429, { 'retry-after': '0' }).end(), true);
  assert.match((await run()).reply.error, /GET \/api\/v1\/projects returned HTTP 429/);
  assert.equal(todoist.log.length, 4);
});

test('a 500 or a redirect fails the run cleanly', async () => {
  await synced();
  const before = await files();
  for (const [code, headers] of [[500, {}], [302, { location: 'http://127.0.0.1:1/' }]] as const) {
    todoist.fault = (line, response) => line === 'GET /api/v1/tasks' && (response.writeHead(code, headers).end('secret body'), true);
    const { reply } = await run({ next_due: '2026-12-23T13:00:00Z' });
    assert.equal(reply.error, `todoist: GET /api/v1/tasks returned HTTP ${code}`);
    const now = await status();
    assert.deepEqual([now.state, now.next_due, now.last_error], ['error', '2026-12-23T13:00:00Z', reply.error]);
  }
  const after = await files();
  delete after['.shards/todoist/status.json'];
  delete before['.shards/todoist/status.json'];
  assert.deepEqual(after, before);
});

test('an oversized reply ends the run', async () => {
  todoist.fault = (_line, response) => (response.writeHead(200).end('x'.repeat(9 << 20)), true);
  assert.match((await run()).trapped, /over 8 MiB/);
});

// Creating a task reads every task, so a first pull grows with the square of its size. The suite
// stays at 500; `BIG_PULL=2000 node --test --test-timeout=600000 test/todoist-core.test.ts` measures more.
const BIG_PULL = Number(process.env.BIG_PULL ?? 500);

test(`a first pull of ${BIG_PULL} tasks`, async (t) => {
  todoist.reset(...Array.from({ length: BIG_PULL }, (_, i) => task(`${1000 + i}`, `Task number ${i}`, { description: 'Some text about it.' })));
  const started = performance.now();
  const result = await run();
  const ms = Math.round(performance.now() - started);
  assert.equal(result.reply?.ok?.pulled, BIG_PULL, JSON.stringify(result).slice(0, 500));
  t.diagnostic(`first pull of ${BIG_PULL} tasks: ${ms} ms, ${todoist.log.length} requests, ${(result.bytes / 2 ** 20).toFixed(1)} MiB WASM memory`);
  const again = performance.now();
  assert.deepEqual(await synced(), { pulled: 0, pushed: 0, conflicts: 0, failed: 0 });
  t.diagnostic(`no-op run over ${BIG_PULL} tasks: ${Math.round(performance.now() - again)} ms`);
});
