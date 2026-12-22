import { ConsoleStdout, Directory, File, OpenFile, PreopenDirectory, WASI } from '@bjorn3/browser_wasi_shim';
import module from '../../../target/wasm32-wasip1/release/shards-hub.wasm';

/** The wire form `Principal::from_wire` validates. */
export interface Principal {
  actor: string;
  scopes: string[];
  members: { id: string; kind: 'human' | 'agent'; sponsor: string | null }[];
}

export type CoreRequest =
  | { op: 'describe'; principal: Principal }
  | { op: 'call'; principal: Principal; tool: string; args: unknown };

export type CoreReply = { ok: any } | { error: string };

/** Run one request in a fresh instance of the Rust core. Throws when the module traps. */
export function runCore(vault: Directory, config: string, request: CoreRequest): CoreReply {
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
    ],
    { debug: false },
  );
  const instance = new WebAssembly.Instance(module, { wasi_snapshot_preview1: wasi.wasiImport });
  wasi.start(instance as Parameters<WASI['start']>[0]);
  const decoder = new TextDecoder();
  return JSON.parse(out.map((part) => decoder.decode(part, { stream: true })).join('') + decoder.decode());
}
