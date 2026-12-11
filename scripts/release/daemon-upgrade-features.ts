// A release supplies the real operation/fields that changed between its packaged builds.
// Values equal to "$note" address the disposable note created by the upgrade test.
import assert from 'node:assert/strict';
import { readFile, readdir, realpath, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createHash } from 'node:crypto';

interface Fixture {
  cliPresentation?: true;
  cliTextFrame?: true;
  cliTrashPolicy?: true;
  operation?: { name: string, arguments: Record<string, unknown> };
  input?: {
    tool: string, name: string, arguments: Record<string, unknown>, value: unknown,
    cliWithInput: string[], defaultBody: string, requestedBody: string
  };
  result?: { field: string, value: unknown };
}
interface Client {
  call(method: string, params: object): Promise<Frame>;
  tool(name: string, args: object): Promise<Frame>;
}
type Frame = {
  error?: unknown,
  result?: { isError?: boolean, tools?: Definition[], structuredContent?: Record<string, unknown> }
};
type Definition = { name: string, inputSchema: { properties: Record<string, unknown> } };

export async function featureFixture(path: string) {
  const fixture: Fixture = JSON.parse(await readFile(path, 'utf8'));
  assert(fixture.operation || fixture.input || fixture.result || fixture.cliTextFrame || fixture.cliTrashPolicy || fixture.cliPresentation, 'feature fixture must exercise an addition');
  return fixture;
}

export async function checkFeatureSkew(
  fixture: Fixture, upgraded: boolean, client: Client, note: string,
  currentCli: (args: string[], env?: NodeJS.ProcessEnv) => Promise<string>,
  olderCli: (args: string[]) => Promise<string>, root: string
) {
  const listing = await client.call('tools/list', {});
  const definitions = listing.result?.tools;
  assert(Array.isArray(definitions));
  function argumentsFor(args: Record<string, unknown>) {
    return Object.fromEntries(Object.entries(args).map(([k, v]) => [k, v === '$note' ? note : v]));
  }
  function rejected(frame: Frame) {
    assert(frame.error || frame.result?.isError, 'unsupported feature executed');
  }
  if (fixture.cliTrashPolicy) {
    const made = await client.tool('shards_note_new', { title: 'trash-policy-' + (upgraded ? 'new' : 'old') });
    const id = made.result?.structuredContent?.id;
    assert(typeof id === 'string' && /^n-[\w-]+$/.test(id));
    const path = join(root, 'vault', 'notes', id + '.md');
    const before = await readFile(path);
    const remove = ['--json', 'note', 'delete', id, '--force'];
    if (!upgraded) {
      await assert.rejects(currentCli(remove, { SHARDS_TRASH: 'vault' }), error => {
        const failure = error as { stdout: string, stderr: string };
        return /trash_policy/.test(failure.stdout + failure.stderr);
      });
      assert.deepEqual(await readFile(path), before);
      // The old client still uses the predecessor's original daemon-side default.
      const legacy = JSON.parse(await olderCli(remove));
      assert.equal(legacy.deleted, true);
    } else {
      const result = JSON.parse(await currentCli(remove, { SHARDS_TRASH: 'vault' }));
      assert.equal(result.deleted, true);
      assert.equal(result.trash.system, false);
      assert.equal(await realpath(result.trash.path), await realpath(join(root, 'vault/.shards/trash/notes', id + '.md')));
      assert.deepEqual(await readFile(result.trash.path), before);
    }
  }
  if (fixture.cliTextFrame) {
    // A valid 3 MiB body expands past the 16 MiB JSON cap. The actual additive transfer
    // uses raw UTF-8. Require an observable refusal on the predecessor and the complete
    // stored body after upgrade; neither response crosses the JSON reply limit.
    const text = '\u0001'.repeat(3 * 1024 * 1024);
    const input = join(root, 'text-frame-input');
    await writeFile(input, text);
    const args = ['--json', 'note', 'new', 'mixed-version-text-frame', '--file', input];
    const notes = join(root, 'vault', 'notes');
    if (!upgraded) {
      const before = (await readdir(notes)).sort();
      await assert.rejects(currentCli(args), error => {
        const failure = error as { stdout: string, stderr: string };
        return /text.transfer|text.frame|payload_too_large/i.test(failure.stdout + failure.stderr);
      });
      assert.deepEqual((await readdir(notes)).sort(), before, 'unsupported transfer created a note');
    } else {
      const result = JSON.parse(await currentCli(args));
      assert.match(result.id, /^n-[\w-]+$/);
      assert((await readFile(join(notes, result.id + '.md'), 'utf8')).includes(text));
    }
  }
  if (fixture.operation) {
    const { name, arguments: args } = fixture.operation;
    assert.equal(definitions.some(tool => tool.name === name), upgraded);
    const reply = await client.tool(name, argumentsFor(args));
    if (upgraded) assert(reply.result && !reply.result.isError);
    else rejected(reply);
  }
  if (fixture.input) {
    const input = fixture.input;
    const def = definitions.find(tool => tool.name === input.tool);
    assert(def, 'the operation must be shared between releases');
    assert.equal(Object.hasOwn(def.inputSchema.properties, input.name), upgraded);
    const original = argumentsFor(input.arguments);
    assert(!Object.hasOwn(original, input.name));
    const withInput = { ...original, [input.name]: input.value };
    const get = () => currentCli(['--json', 'note', 'get', note]);
    assert(input.defaultBody && input.requestedBody && input.defaultBody !== input.requestedBody);
    if (!upgraded) {
      const before = await get();
      rejected(await client.tool(input.tool, withInput));
      await assert.rejects(currentCli(input.cliWithInput.map(s => s === '$note' ? note : s)));
      assert.equal(await get(), before, 'a refused request changed the note');
      const common = await client.tool(input.tool, original);
      assert(common.result && !common.result.isError);
      const body: string = JSON.parse(await get()).body;
      assert(body.includes(input.defaultBody) && !body.includes(input.requestedBody));
    } else {
      const allowed = await client.tool(input.tool, withInput);
      assert(allowed.result && !allowed.result.isError);
      assert(JSON.parse(await get()).body.includes(input.requestedBody));
      const seed = await client.tool('shards_note_new', { title: 'CLI input proof' });
      const separate = seed.result?.structuredContent?.id;
      assert(typeof separate === 'string');
      await currentCli(input.cliWithInput.map(s => s === '$note' ? separate : s));
      const observed = JSON.parse(await currentCli(['--json', 'note', 'get', separate]));
      assert(observed.body.includes(input.requestedBody), 'CLI did not apply its requested option');
    }
  }
  if (fixture.result) {
    const { field, value } = fixture.result;
    const marker = join(root, 'unchanged-result-fixture.json');
    if (!upgraded) {
      const seed = await client.tool('shards_note_new', { title: 'unchanged record across upgrade', body: 'result marker' });
      const id = seed.result?.structuredContent?.id;
      assert(typeof id === 'string' && /^n-[\w-]+$/.test(id));
      const sum = createHash('sha256').update(await readFile(join(root, 'vault/notes', id + '.md'))).digest('hex');
      await writeFile(marker, JSON.stringify({ id, sum }));
    }
    const { id, sum } = JSON.parse(await readFile(marker, 'utf8'));
    assert.equal(createHash('sha256').update(await readFile(join(root, 'vault/notes', id + '.md'))).digest('hex'), sum);
    const answer = await client.tool('shards_note_get', { id });
    const data = answer.result?.structuredContent;
    assert(data);
    assert.equal(Object.hasOwn(data, field), upgraded, 'result-field fixture needs a genuine wire difference');
    if (upgraded) {
      assert.deepEqual(data[field], value);
      const read = JSON.parse(await olderCli(['--json', 'note', 'get', id]));
      assert.equal(read.id, id);
      assert.equal(read.body, data.body);
    }
  }
}
