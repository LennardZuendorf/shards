import { ConsoleStdout, Directory, File, OpenFile, PreopenDirectory, WASI, type Fd } from '@bjorn3/browser_wasi_shim';
import module from '../../../target/wasm32-wasip1/release/shards-hub.wasm';
import { pausingImports, type HttpFile } from './http-file.ts';
import type { Change } from './sync-body.ts';

/** The wire form `Principal::from_wire` validates. */
export interface Principal {
  actor: string;
  scopes: string[];
  members: { id: string; kind: 'human' | 'agent'; sponsor: string | null }[];
}

export type CoreRequest =
  | { op: 'describe'; principal: Principal }
  | { op: 'call'; principal: Principal; tool: string; args: unknown }
  /** Only through `runCorePaused`: it does HTTP. */
  | { op: 'todoist'; next_due?: string }
  | { op: 'todoist_failed'; message: string; next_due?: string }
  | { op: 'todoist_off' }
  | { op: 'sync'; changes: Change[] };

export type CoreReply = { ok: any } | { error: string };

/** Run one request in a fresh instance of the Rust core. Throws when the module traps. */
export function runCore(vault: Directory, config: string, request: CoreRequest): CoreReply {
  const { wasi, reply } = prepare(vault, config, request, []);
  const instance = new WebAssembly.Instance(module, { wasi_snapshot_preview1: wasi.wasiImport });
  wasi.start(instance as Parameters<WASI['start']>[0]);
  return reply();
}

/**
 * The same, for a request that does HTTP through `http`. The instance pauses at every reply, so
 * other calls run on the same vault in between. Rejects when the module traps or `http` throws.
 */
export async function runCorePaused(vault: Directory, config: string, request: CoreRequest, http: HttpFile): Promise<CoreReply> {
  const { wasi, reply } = prepare(vault, config, request, [new PreopenDirectory('/run', new Map([['http', http]]))]);
  const instance = new WebAssembly.Instance(module, { wasi_snapshot_preview1: pausingImports(wasi) });
  wasi.initialize(instance as Parameters<WASI['initialize']>[0]);
  await WebAssembly.promising(instance.exports._start)();
  return reply();
}

/** One run's WASI world, and the reply it leaves on stdout. */
function prepare(vault: Directory, config: string, request: CoreRequest, mounts: Fd[]) {
  const utf8 = new TextEncoder();
  const out: Uint8Array[] = [];
  const etc = new PreopenDirectory('/etc/shards', new Map([['config.toml', new File(utf8.encode(config), { readonly: true })]]));
  const wasi = new WASI(
    ['shards-hub'],
    ['SHARDS_CONFIG_PATH=/etc/shards/config.toml', 'SHARDS_TRASH=vault', 'HOME=/etc/shards'],
    [
      new OpenFile(new File(utf8.encode(JSON.stringify(request)))),
      new ConsoleStdout((bytes) => void out.push(bytes.slice())),
      // Diagnostics can quote task text, so they are dropped rather than logged.
      new ConsoleStdout(() => {}),
      new PreopenDirectory('/vault', vault.contents),
      etc,
      ...mounts,
    ],
    { debug: false },
  );
  const reply = (): CoreReply => {
    const decoder = new TextDecoder();
    return JSON.parse(out.map((part) => decoder.decode(part, { stream: true })).join('') + decoder.decode());
  };
  return { wasi, reply };
}
