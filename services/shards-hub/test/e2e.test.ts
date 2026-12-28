/**
 * Task sync end to end: two laptops running the real binaries, the real Durable Object in the local
 * Workers runtime, and a fake Todoist. Run with `pnpm test:e2e`.
 */
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, openSync, closeSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { connect as tcpConnect, createServer, type AddressInfo, type Socket } from 'node:net';
import { tmpdir } from 'node:os';
import { join, relative } from 'node:path';
import { after, before, test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import type { Client } from '@modelcontextprotocol/client';
import { FakeTodoist, task as todoistTask } from './fake-todoist.ts';
import { ADMIN, call, hub } from './harness.ts';

const REPO = join(import.meta.dirname, '../../..');
const SHARDS = join(REPO, 'target/debug/shards');
const DAEMON = join(REPO, 'target/debug/shards-daemon');
for (const bin of [SHARDS, DAEMON])
  if (!existsSync(bin)) throw new Error(`${bin} is missing. Build it first: cargo build -p shards -p shards-host --bins (from ${REPO})`);

const todoist = new FakeTodoist();
const TODOIST_TOKEN = 'todoist-token-0123456789abcdef';
/** Daemons still running, killed even if a test is cut off. */
const daemons = new Set<ChildProcess>();
process.on('exit', () => daemons.forEach((child) => child.kill('SIGKILL')));
before(() => todoist.start());
after(() => todoist.stop());

/** The first truthy value of `probe`. A thrown error is a "not yet" too, and is reported at the deadline. */
async function until<T>(what: string, ms: number, probe: () => T | Promise<T>): Promise<NonNullable<T>> {
  const deadline = Date.now() + ms;
  for (;;) {
    let error: unknown;
    try {
      const value = await probe();
      if (value) return value as NonNullable<T>;
    } catch (thrown) {
      error = thrown;
    }
    if (Date.now() > deadline) throw new Error(`timed out after ${ms} ms waiting for ${what}${error ? `: ${error}` : ''}`);
    await sleep(20);
  }
}

// --- a laptop ---------------------------------------------------------------------------------

interface Ran {
  code: number;
  out: string;
  err: string;
}

/** Task files by id, as `open/` and `done/` hold them. */
function tasksIn(vault: string): Map<string, { path: string; text: string }> {
  const found = new Map<string, { path: string; text: string }>();
  for (const folder of ['open', 'done']) {
    const dir = join(vault, 'tasks', folder);
    for (const name of existsSync(dir) ? readdirSync(dir) : []) {
      if (!name.endsWith('.md') || name.startsWith('.')) continue;
      const id = name.slice(0, -3);
      assert.ok(!found.has(id), `${vault}: ${id} is in open/ and done/`);
      const path = join(dir, name);
      found.set(id, { path, text: readFileSync(path, 'utf8') });
    }
  }
  return found;
}

function conflictsIn(vault: string): Map<string, string> {
  const dir = join(vault, 'tasks/.conflicts');
  return new Map((existsSync(dir) ? readdirSync(dir) : []).sort().map((name) => [name, readFileSync(join(dir, name), 'utf8')]));
}

/** Every file in the vault, for leftovers. */
function walk(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
}

interface LaptopOptions {
  /** `SHARDS_SYNC_UNIT_MS`: the daemon loop's second. `0` switches background sync off. */
  unit: number;
  todoist?: boolean;
}

async function laptop(name: string, { unit, todoist: withTodoist = false }: LaptopOptions) {
  // Short, because the daemon's socket lives under HOME and a socket path is limited.
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'se2e-')));
  const [vault, home, runtime] = ['vault', 'home', 'run'].map((part) => join(root, part)) as [string, string, string];
  for (const dir of [vault, home, runtime]) mkdirSync(dir, { mode: 0o700 });
  const config = join(root, 'config.toml');
  writeFileSync(
    config,
    `[core]\nvault_path = ${JSON.stringify(vault)}\nme = "me"\nagent = "${name}"\ntimezone = "UTC"\n` +
      `\n[tasks]\ncollections = ["me", "mac-a", "mac-b", "claude"]\n` +
      (withTodoist ? `\n[todoist]\nprojects = ["Work"]\nbase_url = "${todoist.url}"\nbackground = false\n` : ''),
  );
  // Built from nothing, so that no real config, token, keychain or proxy is in reach.
  const env: Record<string, string> = {
    PATH: process.env.PATH ?? '',
    HOME: home,
    XDG_RUNTIME_DIR: runtime,
    SHARDS_CONFIG_PATH: config,
    // A claim is made in the name of the session, as for an agent working on this laptop.
    SHARDS_AGENT: name,
    SHARDS_TRASH: 'vault',
    SHARDS_KEYCHAIN: 'none',
    SHARDS_HUB_ADMIN_SECRET: ADMIN,
    SHARDS_SYNC_UNIT_MS: String(unit),
    SHARDS_CORE_IDLE_TIMEOUT: '600',
    ...(withTodoist ? { TODOIST_API_TOKEN: TODOIST_TOKEN } : {}),
  };

  const log = join(root, 'daemon.log');
  const fd = openSync(log, 'a');
  const daemon = spawn(DAEMON, ['--service', '--config', config, '--vault', vault], { env, stdio: ['ignore', fd, fd] });
  closeSync(fd);
  daemons.add(daemon);
  const exited = new Promise<void>((done) => daemon.once('exit', () => done()));

  const cli = (...args: string[]) =>
    new Promise<Ran>((resolve, reject) => {
      const child = spawn(SHARDS, args, { env, stdio: ['ignore', 'pipe', 'pipe'], timeout: 30_000 });
      let out = '';
      let err = '';
      child.stdout.on('data', (chunk) => (out += chunk));
      child.stderr.on('data', (chunk) => (err += chunk));
      child.once('error', reject);
      child.once('close', (code, signal) => resolve({ code: code ?? (signal ? -1 : 0), out, err }));
    });
  const ok = async (...args: string[]) => {
    const ran = await cli(...args);
    assert.equal(ran.code, 0, `${name}: shards ${args.join(' ')}: ${ran.out}${ran.err}`);
    return ran.out.trim();
  };

  const self = {
    name,
    vault,
    cli,
    ok,
    json: async (...args: string[]): Promise<any> => JSON.parse(await ok(...args, '--json')),
    log: () => readFileSync(log, 'utf8'),
    tasks: () => tasksIn(vault),
    text: (id: string) => tasksIn(vault).get(id)?.text,
    newTask: (title: string, ...more: string[]) => ok('task', 'new', title, ...more, '--quiet'),
    setup: (url: string) => ok('sync', 'setup', '--hub', url, '--device', name),
    async stop() {
      // The CLI may have started a daemon of its own if ours died.
      await cli('daemon', 'stop').catch(() => {});
      const killer = setTimeout(() => daemon.kill('SIGKILL'), 5000);
      daemon.kill('SIGTERM');
      await exited;
      clearTimeout(killer);
      daemons.delete(daemon);
      // The daemon keeps its lock and socket in the account's home, whatever HOME says.
      const [, state] = self.log().match(/^shards-host state {2}(.+)$/m) ?? [];
      const [, socket] = self.log().match(/^shards-host listening on (.+)\.sock$/m) ?? [];
      for (const path of [state, socket && `${socket}.sock`, socket && `${socket}.token`]) if (path) rmSync(path, { recursive: true, force: true });
      rmSync(root, { recursive: true, force: true });
    },
  };
  // Read from its log: `shards daemon status` during startup can make the daemon give up its start.
  await until(`${name}'s daemon`, 10_000, () => {
    assert.equal(daemon.exitCode, null, `${name}'s daemon exited:\n${self.log()}`);
    return /^shards-host listening on /m.test(self.log());
  }).catch(async (error) => {
    await self.stop();
    throw error;
  });
  return self;
}
type Laptop = Awaited<ReturnType<typeof laptop>>;

// --- the hub ------------------------------------------------------------------------------------

let worlds = 0;

/** A hub of its own behind a fixed local address, so that it can be stopped and started again. */
async function world(vars: Record<string, string> = {}) {
  const server = hub(`.wrangler/e2e-${++worlds}`);
  const sockets = new Set<Socket>();
  let target: URL | null = null;
  const proxy = createServer((from) => {
    if (!target) return void from.destroy();
    const to = tcpConnect(Number(target.port), target.hostname);
    for (const [one, other] of [[from, to], [to, from]] as const) {
      sockets.add(one);
      one.on('error', () => other.destroy());
      one.on('close', () => (sockets.delete(one), other.destroy()));
      one.pipe(other);
    }
  });
  await new Promise<void>((done) => proxy.listen(0, '127.0.0.1', done));
  const url = `http://127.0.0.1:${(proxy.address() as AddressInfo).port}`;

  const start = async () => {
    await server.start(vars);
    target = server.url('/');
  };
  const stop = async () => {
    target = null;
    sockets.forEach((socket) => socket.destroy());
    await server.stop();
  };
  await start();
  const laptops: Laptop[] = [];
  const clients: Client[] = [];

  return {
    server,
    url,
    start,
    stop,
    async laptop(name: string, options: LaptopOptions) {
      const made = await laptop(name, options);
      laptops.push(made);
      return made;
    },
    /** A cloud agent. The vault must have been set up, which the first `sync setup` does. */
    async agent() {
      const client = await server.connect((await server.issue({ agent: 'claude' })).token);
      clients.push(client);
      return client;
    },
    /** What the hub stores, in the shape of a laptop's vault. */
    async state() {
      const tasks = new Map<string, { path: string; text: string }>();
      const conflicts: [string, string][] = [];
      for (const [path, text] of Object.entries(await server.files())) {
        const task = path.match(/^tasks\/(?:open|done)\/([^/.][^/]*)\.md$/);
        if (task) {
          assert.ok(!tasks.has(task[1]!), `the hub has ${task[1]} twice`);
          tasks.set(task[1]!, { path, text });
        } else if (path.startsWith('tasks/.conflicts/')) conflicts.push([path.slice('tasks/.conflicts/'.length), text]);
      }
      return { tasks, conflicts: new Map(conflicts.sort()) };
    },
    logs: () => laptops.map((one) => `--- ${one.name}'s daemon ---\n${one.log()}`).join('\n'),
    async close() {
      for (const client of clients) await client.close().catch(() => {});
      for (const one of laptops) await one.stop();
      await stop();
      proxy.close();
    },
  };
}
type World = Awaited<ReturnType<typeof world>>;

/** A test in a world of its own, which is torn down however the test ends. */
function scenario(name: string, run: (w: World) => Promise<void>, vars: () => Record<string, string> = () => ({}), timeout = 60_000) {
  test(name, { timeout }, async () => {
    const w = await world(vars());
    try {
      await run(w);
    } catch (error) {
      console.error(w.logs());
      throw error;
    } finally {
      await w.close();
    }
  });
}

const texts = (tasks: Map<string, { text: string }>) => Object.fromEntries([...tasks].sort().map(([id, task]) => [id, task.text]));
const field = (text: string | undefined, name: string) => text?.match(new RegExp(`^${name}: (.*)$`, 'm'))?.[1]?.replace(/^(['"])(.*)\1$/, '$2');

/** Resolves once the laptops and the hub hold the same tasks and kept versions. */
async function converged(w: World, laptops: Laptop[], ms = 10_000) {
  let last: unknown;
  await until('the laptops and the hub to agree', ms, async () => {
    const there = await w.state();
    try {
      for (const one of laptops) {
        assert.deepEqual(texts(one.tasks()), texts(there.tasks), `${one.name} and the hub`);
        assert.deepEqual(conflictsIn(one.vault), there.conflicts, `${one.name}'s kept versions`);
      }
      return true;
    } catch (error) {
      last = error;
      return false;
    }
  }).catch((timedOut) => {
    throw last ?? timedOut;
  });
  return w.state();
}

/** Two linked laptops with a shared first task, and an agent, all streams up. */
async function trio(w: World, unit: number) {
  const a = await w.laptop('mac-a', { unit });
  const b = await w.laptop('mac-b', { unit });
  await a.setup(w.url);
  await b.setup(w.url);
  const agent = await w.agent();
  const warm = (await call(agent, 'shards_task_new', { title: 'Warm up' })).value.id as string;
  if (unit) await until('both streams', 10_000, () => a.text(warm) && b.text(warm));
  return { a, b, agent };
}

// --- scenarios ----------------------------------------------------------------------------------

scenario('with the hub stopped, only unlink --force removes the link, and every task stays', async (w) => {
  const a = await w.laptop('mac-a', { unit: 0 });
  await a.setup(w.url);
  const id = await a.newTask('Written before the hub went away');
  await w.stop();

  const refused = await a.cli('sync', 'unlink');
  assert.notEqual(refused.code, 0);
  assert.match(refused.err, /unlink --force/);
  const done = await a.json('sync', 'unlink', '--force');
  assert.match(done.notice, /token stays valid/);
  assert.match(a.text(id) ?? '', /Written before the hub went away/);
  assert.equal((await a.json('sync', 'status')).linked, false);
});

scenario('setup: the first laptop uploads, the second receives everything, an agent sees it', async (w) => {
  const a = await w.laptop('mac-a', { unit: 1000 });
  const ids = [await a.newTask('Write report', '--body', 'Outline first.', '--due', '2027-01-05', '--tags', 'work,q1'), await a.newTask('Book flights', '--priority', 'high'), await a.newTask('Old chore')];
  await a.ok('task', 'finish', ids[2]!);
  await a.setup(w.url);
  const b = await w.laptop('mac-b', { unit: 1000 });
  assert.equal(b.tasks().size, 0);
  await b.setup(w.url);

  const there = await converged(w, [a, b]);
  assert.deepEqual([...b.tasks().keys()].sort(), [...ids].sort());
  assert.equal(there.conflicts.size, 0);
  const agent = await w.agent();
  const listed = (await call(agent, 'shards_task_list')).value;
  const listedIds = JSON.stringify(listed);
  for (const id of ids.slice(0, 2)) assert.ok(listedIds.includes(id), `the agent does not list ${id}: ${listedIds}`);
  const done = await call(agent, 'shards_task_get', { id: ids[2] });
  assert.match(JSON.stringify(done.value), /Old chore/);
});

scenario('background sync carries agent, CLI and hand edits within seconds', async (w) => {
  const { a, b, agent } = await trio(w, 1000);
  const took: string[] = [];
  const within = async (what: string, act: () => Promise<unknown>, arrived: () => unknown) => {
    const from = Date.now();
    await act();
    // The daemon's own delay is 1 s, and its fallback pass is at least 60 s away: 3 s means it was pushed.
    await until(what, 3000, arrived);
    took.push(`${what}: ${Date.now() - from} ms`);
  };
  const onHub = async (id: string) => (await w.state()).tasks.get(id)?.text ?? '';
  const agentSees = async (id: string) => JSON.stringify((await call(agent, 'shards_task_get', { id })).value);

  let id = '';
  await within(
    "an agent's task on both laptops",
    async () => (id = (await call(agent, 'shards_task_new', { title: 'From the cloud' })).value.id),
    () => a.text(id)?.includes('From the cloud') && b.text(id)?.includes('From the cloud'),
  );
  await within(
    'a CLI edit on A at B and the agent',
    () => a.ok('task', 'update', id, '--title', 'Renamed on A'),
    async () => b.text(id)?.includes('Renamed on A') && (await agentSees(id)).includes('Renamed on A'),
  );
  await within(
    'a hand edit on A at B and the agent',
    async () => writeFileSync(a.tasks().get(id)!.path, `${a.text(id)!.trimEnd()}\nTyped in an editor.\n`),
    async () => b.text(id)?.includes('Typed in an editor.') && (await onHub(id)).includes('Typed in an editor.') && (await agentSees(id)).includes('Typed in an editor.'),
  );
  console.log(took.join('; '));
  await converged(w, [a, b]);
});

scenario('a laptop and an agent claiming one task at once: one winner, and both name it', async (w) => {
  const { a, agent } = await trio(w, 1000);
  const winners: string[] = [];
  const byLaptop = (id: string) => a.cli('task', 'claim', id, '--json');
  const byAgent = (id: string) => call(agent, 'shards_task_claim', { task_id: id });
  /** Two forced orders prove that either side can win; then both race, after these delays. */
  const orders = [
    async (id: string) => {
      const mine = await byLaptop(id);
      return [mine, await byAgent(id)] as const;
    },
    async (id: string) => {
      const theirs = await byAgent(id);
      return [await byLaptop(id), theirs] as const;
    },
    ...[0, 150, 5, 120, 10, 90, 20, 60, 30, 45].map((delay) => (id: string) => Promise.all([byLaptop(id), sleep(delay).then(() => byAgent(id))])),
  ];
  for (const [round, claim] of orders.entries()) {
    const id = await a.newTask(`Contested ${round}`);
    await until(`round ${round}: the task on the hub`, 5000, async () => (await w.state()).tasks.has(id));
    const [mine, theirs] = await claim(id);
    const said = `round ${round}: laptop ${mine.code} ${mine.out}${mine.err}, agent ${JSON.stringify(theirs.value)}`;
    const laptopWon = mine.code === 0;
    assert.notEqual(laptopWon, !theirs.failed, `not exactly one winner. ${said}`);
    if (laptopWon) {
      assert.equal(JSON.parse(mine.out).claim, undefined, `a tentative claim with the hub up. ${said}`);
      assert.equal(theirs.value.kind, 'claim_conflict', said);
    } else assert.equal(mine.code, 4, said);
    const winner = laptopWon ? 'mac-a' : 'claude';
    winners.push(winner);
    const held = async () => [field((await w.state()).tasks.get(id)?.text, 'claimed_by'), field(a.text(id), 'claimed_by')];
    await until(`round ${round}: both sides to name ${winner}`, 5000, async () => (await held()).every((holder) => holder === winner)).catch(async (error) => {
      throw new Error(`${error.message}. hub and laptop name ${await held()}. ${said}`);
    });
  }
  console.log(`claim winners: ${winners.join(' ')}`);
  assert.deepEqual(winners.slice(0, 2), ['mac-a', 'claude'], 'the first claim wins');
  await converged(w, [a]);
});

scenario(
  'Todoist through the hub, and back to the laptop on unlink',
  async (w) => {
    todoist.reset(todoistTask('100', 'Linked before'));
    const a = await w.laptop('mac-a', { unit: 1000, todoist: true });
    await a.ok('todoist', 'sync');
    assert.equal(a.tasks().size, 1, 'the local Todoist sync before linking');
    await a.setup(w.url);
    const b = await w.laptop('mac-b', { unit: 1000 });
    await b.setup(w.url);
    const agent = await w.agent();
    const device = (await w.server.issue({ device: 'observer' })).token as string;

    const get = async (path: string): Promise<any> => (await w.server.admin('GET', `test/${path}`)).json();
    /** One hub run, asked for the way a person does it on the laptop. */
    const run = async () => {
      const before = (await get('runs')) as number;
      await a.ok('todoist', 'sync');
      await until('the hub to run Todoist', 10_000, async () => (await get('runs')) > before);
      const status = JSON.parse((await w.server.files())['.shards/todoist/status.json'] ?? 'null');
      assert.equal(status?.last_error ?? null, null, JSON.stringify(status));
    };
    const titled = (one: Laptop, title: string) => [...one.tasks().values()].filter((task) => field(task.text, 'title') === title);
    const only = (title: string) => {
      const found = [...a.tasks()].filter(([, task]) => field(task.text, 'title') === title);
      assert.equal(found.length, 1, `${title} on A`);
      return found[0]![0];
    };
    const inTodoist = () => [...todoist.tasks.values()].map((task) => task.content).sort();

    // The run that setup started must not copy the already linked task.
    await run();
    assert.equal(a.tasks().size, 1);
    assert.deepEqual(inTodoist(), ['Linked before']);

    todoist.tasks.set('101', todoistTask('101', 'Added in Todoist', { updated_at: new Date().toISOString() }));
    await run();
    await until("the Todoist task in A's folder", 5000, () => titled(a, 'Added in Todoist').length === 1);
    await converged(w, [a, b]);

    const finished = only('Added in Todoist');
    await a.ok('task', 'finish', finished);
    await until('the finish on the hub', 5000, async () => field((await w.state()).tasks.get(finished)?.text, 'status') === 'done');
    await run();
    assert.equal(todoist.tasks.get('101')?.checked, true, `not closed in Todoist: ${todoist.posts()}`);

    const deleted = only('Linked before');
    await a.ok('task', 'delete', deleted, '--force');
    await until('the delete on the hub', 5000, async () => !(await w.state()).tasks.has(deleted));
    await run();
    await run();
    await converged(w, [a, b]);
    for (const [where, tasks] of [['A', a.tasks()], ['B', b.tasks()], ['the hub', (await w.state()).tasks]] as const)
      assert.deepEqual([...tasks.keys()], [finished], `the deleted task on ${where}`);
    assert.ok(!JSON.stringify((await call(agent, 'shards_task_list')).value).includes(deleted), 'the agent still lists it');

    // --- 7: unlink gives Todoist back ---
    todoist.tasks.set('102', todoistTask('102', 'Still open', { updated_at: new Date().toISOString() }));
    await run();
    await until('it on A', 5000, () => titled(a, 'Still open').length === 1);
    const kept = only('Still open');
    const open = inTodoist();
    await a.ok('sync', 'unlink');
    const localStatus = async () => {
      const { state, source, last_error } = await a.json('todoist', 'status');
      return { state, source, last_error };
    };
    assert.deepEqual(await localStatus(), { state: 'off', source: 'hub', last_error: null });

    const hubRuns = (await get('runs')) as number;
    assert.equal((await w.server.request('POST', '/sync/todoist/run', device)).status, 409);
    todoist.tasks.set('103', todoistTask('103', 'After unlink', { updated_at: new Date().toISOString() }));
    await a.ok('task', 'update', kept, '--title', 'Retitled after unlink');
    todoist.log = [];
    await a.ok('todoist', 'sync');
    await a.ok('todoist', 'sync');
    assert.deepEqual(await localStatus(), { state: 'idle', source: 'cli', last_error: null }, "the hub's `off` does not stay");
    assert.deepEqual(inTodoist(), [...open.filter((title) => title !== 'Still open'), 'Retitled after unlink', 'After unlink'].sort(), 'Todoist after unlink');
    assert.deepEqual(todoist.posts(), ['POST /api/v1/tasks/102'], 'only the retitle is sent');
    const titles = [...a.tasks().values()].map((task) => field(task.text, 'title')).sort();
    assert.deepEqual(titles, ['Added in Todoist', 'After unlink', 'Retitled after unlink'], 'no duplicate and nothing back from the dead on A');
    assert.equal(await get('runs'), hubRuns, 'the hub still runs Todoist');
    assert.equal((await w.state()).tasks.size, 2, 'the hub got no more tasks after unlink');
  },
  () => ({ TODOIST_URL: todoist.url, TODOIST_TOKEN }),
);

scenario('offline edits on both laptops converge, and the losing text is kept', async (w) => {
  // A short loop second keeps the reconnect backoff short: it is at most 60 of them.
  const { a, b } = await trio(w, 100);
  const fields = await a.newTask('Two fields', '--body', 'Untouched.');
  const body = await a.newTask('One line', '--body', 'first\nthe contested line\nlast');
  await until('both tasks on B', 5000, () => b.text(fields) && b.text(body));
  await converged(w, [a, b]);

  await w.stop();
  const edit = (one: Laptop, from: string, to: string) => writeFileSync(one.tasks().get(body)!.path, one.text(body)!.replaceAll(from, to));
  await a.ok('task', 'update', fields, '--title', 'Title from A');
  edit(a, 'the contested line', 'the line as A wrote it');
  await b.ok('task', 'update', fields, '--priority', 'urgent');
  edit(b, 'the contested line', 'the line as B wrote it');
  for (const one of [a, b]) assert.ok((await one.json('sync', 'status')).unsynced >= 2, `${one.name} thinks it is in sync with a stopped hub`);
  await w.start();

  // Which line wins depends on which laptop reconnects first (see the next test), so either may.
  const lines = ['the line as A wrote it', 'the line as B wrote it'];
  await until('the edits to cross', 20_000, () => [a, b].every((one) => one.text(fields)?.includes('Title from A') && field(one.text(fields), 'priority') === 'urgent' && !one.text(body)?.includes('the contested line')));
  const there = await converged(w, [a, b]);
  assert.equal(field(there.tasks.get(fields)!.text, 'title'), 'Title from A');
  assert.equal(field(there.tasks.get(fields)!.text, 'priority'), 'urgent');
  const won = lines.filter((line) => there.tasks.get(body)!.text.includes(line));
  assert.equal(won.length, 1, there.tasks.get(body)!.text);
  const lost = lines.find((line) => line !== won[0])!;
  assert.ok([...there.conflicts.values()].some((text) => text.includes(lost)), `"${lost}" is gone: ${[...there.conflicts.keys()]}`);
});

// A hand edit leaves `updated` alone, so the hub must date its copy by the file's time. Otherwise an
// earlier edit that arrives afterwards wins.
test('of two hand edits of one line the later wins, whichever syncs first', { timeout: 60_000 }, async () => {
  const w = await world();
  try {
    const { a, b } = await trio(w, 0);
    const id = await a.newTask('One line', '--body', 'the contested line');
    await a.ok('sync', '--once');
    await b.ok('sync', '--once');
    const edit = (one: Laptop, to: string) => writeFileSync(one.tasks().get(id)!.path, one.text(id)!.replace('the contested line', to));
    // The hub takes an edit within 250 ms of a Shards write for that write itself.
    await sleep(300);
    edit(a, 'earlier');
    const second = Math.floor(Date.now() / 1000);
    await until('the next second', 2000, () => Math.floor(Date.now() / 1000) > second);
    edit(b, 'later');
    await b.ok('sync', '--once');
    await a.ok('sync', '--once');
    assert.match((await w.state()).tasks.get(id)!.text, /^later$/m);
  } finally {
    await w.close();
  }
});

// --- the random run -----------------------------------------------------------------------------

/** mulberry32: small, and the same everywhere. */
function random(seed: number) {
  let state = seed >>> 0;
  const next = () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), state | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const below = (n: number) => Math.floor(next() * n);
  return { below, pick: <T>(list: readonly T[]) => list[below(list.length)] as T };
}

const OPS = { create: 16, title: 8, body: 20, rewrite: 6, tags: 7, due: 6, priority: 6, finish: 7, reopen: 5, delete: 3, claim: 6, release: 5, sync: 36 } as const;
type Op = keyof typeof OPS;
const WEIGHTED = Object.entries(OPS).flatMap(([op, weight]) => Array<Op>(weight).fill(op as Op));
const MARK = /mark-\d+-\d+/g;

async function fuzz(w: World, seed: number, steps: number, trace: string[]) {
  const { a, b, agent } = await trio(w, 0);
  const rng = random(seed);
  /** Ids in the order they were made, so that a seed picks the same tasks again. */
  const known: string[] = [];
  const marks = new Map<string, Set<string>>();
  const deleted = new Set<string>();
  let serial = 0;
  const mark = () => `mark-${seed}-${++serial}`;
  const wrote = (id: string, line: string) => (marks.get(id) ?? marks.set(id, new Set()).get(id)!).add(line);
  // A refusal is normal here (claimed by another, already done); a crash is not.
  const attempt = async (one: Laptop, ...args: string[]) => {
    const ran = await one.cli(...args);
    assert.ok([0, 2, 4, 5].includes(ran.code) && !/internal error|panicked/.test(ran.err), `${one.name}: ${args.join(' ')}: ${ran.code} ${ran.out}${ran.err}`);
    trace.push(`  ${one.name} $ shards ${args.join(' ')} -> ${ran.code}`);
    return ran.code === 0;
  };
  const tool = async (name: string, args: object) => {
    const reply = await call(agent, name, args);
    trace.push(`  agent ${name} ${JSON.stringify(args)} -> ${reply.failed ? reply.value.kind : 'ok'}`);
    assert.notEqual(reply.value.kind, 'hub_error', JSON.stringify(reply.value));
    return reply;
  };
  const sync = async (one: Laptop) => {
    const report = await one.json('sync', '--once');
    trace.push(`  ${one.name} $ shards sync --once -> ${JSON.stringify(report)}`);
    return report;
  };

  for (let step = 0; step < steps; step++) {
    const actor = rng.pick(['mac-a', 'mac-b', 'claude'] as const);
    const op = rng.pick(WEIGHTED);
    const one = actor === 'mac-a' ? a : actor === 'mac-b' ? b : null;
    trace.push(`${step}: ${actor} ${op}`);
    if (op === 'sync') {
      await sync(one ?? rng.pick([a, b]));
      continue;
    }
    if (op === 'create') {
      const line = mark();
      const id = one ? await one.newTask(`Task ${step}`, '--body', line) : ((await tool('shards_task_new', { title: `Task ${step}`, body: line })).value.id as string);
      trace.push(`  made ${id} with ${line}`);
      known.push(id);
      wrote(id, line);
      continue;
    }
    const mine = one ? one.tasks() : (await w.state()).tasks;
    const visible = known.filter((id) => mine.has(id));
    if (!visible.length) continue;
    // Mostly recent tasks, so that actors meet on the same ones.
    const id = visible[visible.length - 1 - rng.below(Math.min(visible.length, 8))]!;
    const day = `2027-0${1 + rng.below(9)}-1${rng.below(10)}`;
    const priority = rng.pick(['urgent', 'high', 'normal', 'low']);
    const tag = rng.pick(['red', 'blue', 'green']);
    const retag = rng.pick(['+', '-']) + tag;
    if (op === 'body') {
      const line = mark();
      if (one ? await attempt(one, 'task', 'append', id, line) : !(await tool('shards_task_append', { task_id: id, text: line })).failed) wrote(id, line);
    } else if (op === 'rewrite') {
      // Only a laptop can replace a line, by editing the file. The replaced line is gone on purpose.
      if (!one) continue;
      const { path, text } = mine.get(id)!;
      const lines = [...(marks.get(id) ?? [])].filter((line) => new RegExp(`${line}(?!\\d)`).test(text));
      if (!lines.length) continue;
      const old = rng.pick(lines);
      const line = mark();
      writeFileSync(path, text.replace(new RegExp(`${old}(?!\\d)`), line));
      marks.get(id)!.delete(old);
      wrote(id, line);
      trace.push(`  ${one.name} edits ${id}: ${old} -> ${line}`);
    } else if (op === 'delete') {
      if (one && (await attempt(one, 'task', 'delete', id, '--force'))) deleted.add(id);
    } else if (one) {
      const args = {
        title: ['update', id, '--title', `Title ${step}`],
        tags: ['update', id, '--tags', retag],
        due: ['update', id, '--due', day],
        priority: ['update', id, '--priority', priority],
        finish: ['finish', id],
        reopen: ['update', id, '--status', 'open'],
        claim: ['claim', id],
        release: ['release', id],
      }[op];
      await attempt(one, 'task', ...args);
    } else {
      const [name, args] = {
        title: ['update', { title: `Title ${step}` }],
        tags: ['update', { tags: retag }],
        due: ['update', { due: day }],
        priority: ['update', { priority }],
        finish: ['finish', {}],
        reopen: ['update', { status: 'open' }],
        claim: ['claim', {}],
        release: ['release', {}],
      }[op] as [string, object];
      await tool(`shards_task_${name}`, { task_id: id, ...args });
    }
  }

  // Sync all until quiet.
  trace.push('settle');
  const quiet = (report: any) => !report.sent && !report.written && !report.removed;
  let reports: any[] = [];
  for (let round = 0; round < 8; round++) {
    reports = [];
    for (const one of [a, b]) {
      let report = await sync(one);
      // Many deletes at once wait for a person, who confirms them here.
      if (report.held_deletes.length) report = await one.json('sync', '--once', '--allow-deletes');
      reports.push(report);
    }
    if (reports.every(quiet)) break;
  }
  const last = JSON.stringify(reports);
  assert.ok(reports.every(quiet), `never quiet: ${last}`);
  assert.ok(reports.every((report) => !report.skipped.length && !report.unsynced), `skipped or unsynced: ${last}`);

  const there = await w.state();
  for (const one of [a, b]) {
    assert.deepEqual([...one.tasks().keys()].sort(), [...there.tasks.keys()].sort(), `the ids of ${one.name} and the hub`);
    assert.deepEqual(texts(one.tasks()), texts(there.tasks), `the texts of ${one.name} and the hub`);
    assert.deepEqual(conflictsIn(one.vault), there.conflicts, `the kept versions of ${one.name} and the hub`);
    const odd = walk(one.vault)
      .map((path) => relative(one.vault, path))
      .filter((path) => (path.startsWith('.shards/') ? /\.tmp|\.lock$/.test(path) : !/^tasks\/(open|done|\.conflicts)\/[^./][^/]*\.md$/.test(path)));
    assert.deepEqual(odd, [], `left over in ${one.name}'s vault`);
  }

  const lost: string[] = [];
  for (const [id, lines] of marks) {
    if (deleted.has(id)) continue;
    const copies = [...there.conflicts].filter(([name]) => name.startsWith(`${id}.`)).map(([, text]) => text);
    const all = new Set([there.tasks.get(id)?.text ?? '', ...copies].join('\n').match(MARK));
    for (const line of lines) if (!all.has(line)) lost.push(`${id} ${line}`);
  }
  assert.deepEqual(lost, [], 'body lines that are neither in the task nor in a kept version');
  console.log(`seed ${seed}: ${known.length} tasks, ${deleted.size} deleted, ${there.conflicts.size} kept versions, ${serial} lines`);

  for (const one of [a, b]) assert.ok(quiet(await sync(one)), `${one.name} sends more on a further pass`);
}

const SEEDS = process.env.SHARDS_E2E_SEED ? process.env.SHARDS_E2E_SEED.split(',').map(Number) : [1, 2, 3];
const STEPS = Number(process.env.SHARDS_E2E_STEPS ?? 150);
for (const seed of SEEDS)
  scenario(
    `random run, seed ${seed}`,
    async (w) => {
      const trace: string[] = [];
      try {
        await fuzz(w, seed, STEPS, trace);
      } catch (error) {
        console.error(trace.join('\n'));
        console.error(`failed: SHARDS_E2E_SEED=${seed} SHARDS_E2E_STEPS=${STEPS} pnpm test:e2e`);
        throw error;
      }
    },
    undefined,
    120_000,
  );

// --- a linked task deleted on one side and edited on the other ------------------------------------

/** Two linked laptops that sync only when told, and one task that Todoist syncs on the hub. */
async function linkedPair(w: World) {
  todoist.reset(todoistTask('100', 'Linked'));
  const a = await w.laptop('mac-a', { unit: 0, todoist: true });
  await a.ok('todoist', 'sync');
  await a.setup(w.url);
  const b = await w.laptop('mac-b', { unit: 0 });
  await b.setup(w.url);
  const runs = async (): Promise<number> => (await w.server.admin('GET', 'test/runs')).json() as Promise<number>;
  /** One finished hub run, asked for on A. */
  const run = async () => {
    const before = await runs();
    await a.ok('todoist', 'sync');
    await until('the hub to run Todoist', 10_000, async () => (await runs()) > before);
    const status = JSON.parse((await w.server.files())['.shards/todoist/status.json'] ?? 'null');
    assert.equal(status?.last_error ?? null, null, JSON.stringify(status));
  };
  const sync = (one: Laptop) => one.ok('sync', '--once');
  await run();
  await sync(a);
  await sync(b);
  const id = [...b.tasks().keys()][0]!;
  assert.equal(field(b.text(id), 'todoist_id'), '100');
  const edit = (one: Laptop, from: string, to: string) => writeFileSync(one.tasks().get(id)!.path, one.text(id)!.replace(from, to));
  return { a, b, id, run, sync, edit };
}

/** The task is on both laptops and the hub as a normal task, and stays so through further runs. */
async function isLocalTask(w: World, pair: Awaited<ReturnType<typeof linkedPair>>, title: string) {
  const { a, b, id, run, sync } = pair;
  const posts = todoist.posts();
  for (let round = 0; round < 2; round++) {
    await run();
    await sync(a);
    await sync(b);
    const there = await converged(w, [a, b]);
    const text = there.tasks.get(id)?.text;
    assert.deepEqual([...there.tasks.keys()], [id], 'one task, neither trashed nor imported again');
    assert.equal(field(text, 'title'), title);
    assert.equal(field(text, 'status'), 'open');
    assert.doesNotMatch(text!, /^todoist_/m, text!);
  }
  assert.deepEqual(todoist.posts(), posts, 'nothing more is sent to Todoist');
}

scenario(
  'a linked task deleted on one laptop and edited on another comes back without its link',
  async (w) => {
    const pair = await linkedPair(w);
    const { a, b, id, run, sync, edit } = pair;
    edit(b, 'title: Linked', 'title: Edited offline');
    await a.ok('task', 'delete', id, '--force');
    await sync(a);
    await run();
    assert.equal(todoist.tasks.get('100')?.checked, true, `not closed: ${todoist.posts()}`);
    assert.ok(!(await w.state()).tasks.has(id));
    await sync(b);
    assert.equal(field((await w.state()).tasks.get(id)?.text, 'todoist_id'), '100', 'the edit wins, link and all');
    await isLocalTask(w, pair, 'Edited offline');

    // Reopened and changed in Todoist: still not imported a second time.
    Object.assign(todoist.tasks.get('100')!, { checked: false, completed_at: null, updated_at: new Date().toISOString() });
    await isLocalTask(w, pair, 'Edited offline');
  },
  () => ({ TODOIST_URL: todoist.url, TODOIST_TOKEN }),
);

scenario(
  'a linked task deleted in Todoist and edited on a laptop comes back without its link, as does a restored one',
  async (w) => {
    const pair = await linkedPair(w);
    const { a, b, id, run, sync, edit } = pair;
    edit(b, 'title: Linked', 'title: Edited offline');
    todoist.tasks.delete('100');
    await run();
    assert.ok(!(await w.state()).tasks.has(id), 'trashed on the hub');
    await sync(b);
    const linked = b.text(id)!;
    assert.equal(field(linked, 'todoist_id'), '100', 'the edit wins, link and all');
    const onHub = async () => field((await w.state()).tasks.get(id)?.text, 'todoist_id');

    // B edits again before it hears of the unlink: the merge keeps the link off.
    await run();
    assert.equal(await onHub(), undefined);
    edit(b, 'title: Edited offline', 'title: Edited twice');
    await sync(b);
    assert.equal(await onHub(), undefined);
    await isLocalTask(w, pair, 'Edited twice');

    // B saves the text from before the unlink over the new one. That is an edit, so the merge
    // takes the link back, and the next run drops it again.
    writeFileSync(b.tasks().get(id)!.path, linked.replace('Edited offline', 'Edited again'));
    await sync(b);
    assert.equal(await onHub(), '100');
    await isLocalTask(w, pair, 'Edited again');

    // Deleted for good this time, then restored by hand.
    await a.ok('task', 'delete', id, '--force');
    await sync(a);
    await run();
    await sync(b);
    assert.ok(!(await w.state()).tasks.has(id));
    await a.ok('sync', 'restore', id);
    await sync(a);
    await isLocalTask(w, pair, 'Edited again');
  },
  () => ({ TODOIST_URL: todoist.url, TODOIST_TOKEN }),
);

scenario(
  'a task restored after Todoist deleted its item stays',
  async (w) => {
    const pair = await linkedPair(w);
    const { a, id, run, sync } = pair;
    todoist.tasks.delete('100');
    await run();
    await sync(a);
    assert.ok(!a.tasks().has(id));
    await a.ok('sync', 'restore', id);
    await sync(a);
    assert.equal(field((await w.state()).tasks.get(id)?.text, 'todoist_id'), '100');
    await isLocalTask(w, pair, 'Linked');
  },
  () => ({ TODOIST_URL: todoist.url, TODOIST_TOKEN }),
);
