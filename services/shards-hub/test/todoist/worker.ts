import { runCore, runCorePaused, type Principal } from '../../src/core.ts';
import { HttpFile, todoistSend } from '../../src/http-file.ts';
import { MemoryVault } from '../../src/memory-vault.ts';

/**
 * A paused Todoist run on a vault held in memory. `stored` stands in for SQLite: it is written at
 * every pause and after every call, and a run that traps reloads memory from it.
 */
const TOKEN = 'todoist-token-0123456789abcdef';
const principal: Principal = { actor: 'me', scopes: ['tasks:read', 'tasks:write'], members: [{ id: 'me', kind: 'human', sponsor: null }] };
const CONFIG = `[core]
vault_path = "/vault"
timezone = "UTC"
[search]
engine = "builtin"
[tasks]
collections = ["me"]
[todoist]
projects = ["Work"]
`;

const stored = new Map<string, Uint8Array>();
let memory = new MemoryVault([]);
/** Every byte that reached the WASM side. */
let received: string[] = [];

const instances: WebAssembly.Instance[] = [];
const Instance = WebAssembly.Instance;
WebAssembly.Instance = class extends Instance {
  constructor(module: WebAssembly.Module, imports?: WebAssembly.Imports) {
    super(module, imports);
    instances.push(this);
  }
};

function commit() {
  const changes = memory.changes();
  for (const [path, body] of changes.written) stored.set(path, body);
  for (const path of changes.removed) stored.delete(path);
  changes.commit();
}

export default {
  async fetch(request: Request): Promise<Response> {
    const { pathname, searchParams } = new URL(request.url);
    if (pathname === '/reset') {
      stored.clear();
      memory = new MemoryVault([]);
    } else if (pathname === '/run') {
      const run = (await request.json()) as { next_due?: string };
      const send = todoistSend(searchParams.get('todoist') as string, TOKEN);
      const http = new HttpFile(async (wanted) => {
        commit();
        const reply = await send(wanted);
        received.push(JSON.stringify(wanted), JSON.stringify(reply));
        return reply;
      });
      const core = { op: 'todoist' as const, ...run };
      received = [CONFIG, JSON.stringify(core)];
      instances.length = 0;
      try {
        const reply = await runCorePaused(memory.root, CONFIG, core, http);
        commit();
        const [instance] = instances;
        const bytes = (instance?.exports.memory as WebAssembly.Memory).buffer.byteLength;
        return Response.json({ reply, bytes });
      } catch (error) {
        memory = new MemoryVault(stored);
        return Response.json({ trapped: String(error) });
      }
    } else if (pathname === '/call') {
      const { tool, args } = (await request.json()) as { tool: string; args: unknown };
      const reply = runCore(memory.root, CONFIG, { op: 'call', principal, tool, args });
      commit();
      return Response.json(reply);
    } else if (pathname === '/files') {
      const decoder = new TextDecoder();
      return Response.json(Object.fromEntries([...stored].map(([path, body]) => [path, decoder.decode(body)])));
    } else if (pathname === '/received') return Response.json({ token: TOKEN, received });
    return new Response('ok');
  },
};
