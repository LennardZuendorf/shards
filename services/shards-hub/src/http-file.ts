import { Fd, Inode, wasi, type WASI } from '@bjorn3/browser_wasi_shim';

/**
 * The special file the Rust core does its Todoist HTTP through. It writes one request, then reads
 * the reply; the instance is paused at that read while `send` runs, and other core calls can use
 * the same in-memory vault meanwhile. The token and the address stay on this side.
 */
export interface HttpRequest {
  method: 'GET' | 'POST';
  path: string;
  body: string | null;
}

export interface HttpReply {
  status: number;
  body: string;
}

/** Called while the instance is paused. Throwing ends the run. */
export type Send = (request: HttpRequest) => Promise<HttpReply>;

const MAX_REPLY_BYTES = 8 << 20;
const MAX_RETRIES = 3; // As in src/todoist/client.rs.
const MAX_RETRY_AFTER_SECS = 30;
const TIMEOUT_MS = 30_000;

/** Why this service ended a run. The message is a fixed string, so it is safe to log and store. */
export class Stopped extends Error {}

export class HttpFile extends Inode {
  private readonly send: Send;

  constructor(send: Send) {
    super();
    this.send = send;
  }

  override path_open() {
    return { ret: wasi.ERRNO_SUCCESS, fd_obj: new HttpFd(this.send) };
  }

  override stat() {
    return new wasi.Filestat(this.ino, wasi.FILETYPE_REGULAR_FILE, 0n);
  }
}

/** One open carries one request and its reply. */
class HttpFd extends Fd {
  private readonly send: Send;
  private readonly written: Uint8Array[] = [];
  private reply: Uint8Array | null = null;
  private offset = 0;

  constructor(send: Send) {
    super();
    this.send = send;
  }

  get waiting(): boolean {
    return this.reply === null;
  }

  async fetch(): Promise<void> {
    const request = JSON.parse(await new Blob(this.written).text()) as HttpRequest;
    const reply = await this.send(request);
    const bytes = new TextEncoder().encode(JSON.stringify({ status: reply.status, body: reply.body }));
    if (bytes.length > MAX_REPLY_BYTES) throw new Stopped('the reply is over 8 MiB');
    this.reply = bytes;
  }

  override fd_fdstat_get() {
    return { ret: wasi.ERRNO_SUCCESS, fdstat: new wasi.Fdstat(wasi.FILETYPE_REGULAR_FILE, 0) };
  }

  override fd_filestat_get() {
    return { ret: wasi.ERRNO_SUCCESS, filestat: new wasi.Filestat(0n, wasi.FILETYPE_REGULAR_FILE, 0n) };
  }

  override fd_write(data: Uint8Array) {
    this.written.push(data.slice());
    return { ret: wasi.ERRNO_SUCCESS, nwritten: data.length };
  }

  override fd_read(size: number) {
    // Only reachable without `pausingImports`: fail rather than invent an empty reply.
    if (!this.reply) throw new Error('the reply was read without pausing');
    const data = this.reply.subarray(this.offset, this.offset + size);
    this.offset += data.length;
    return { ret: wasi.ERRNO_SUCCESS, data };
  }
}

/** The WASI imports, with `fd_read` alone able to pause the instance. */
export function pausingImports(shim: WASI): WebAssembly.ModuleImports {
  const read = shim.wasiImport.fd_read as (fd: number, ...rest: number[]) => number;
  return {
    ...shim.wasiImport,
    fd_read: new WebAssembly.Suspending((fd: number, ...rest: number[]) => {
      const file = shim.fds[fd];
      if (file instanceof HttpFd && file.waiting) return file.fetch().then(() => read(fd, ...rest));
      return read(fd, ...rest);
    }) as unknown as WebAssembly.ImportValue,
  };
}

/**
 * The `Send` for the configured Todoist address. It adds the token, stays under `/api/`, never
 * follows a redirect (which would carry the request elsewhere) and waits out rate limits.
 */
export function todoistSend(base: string, token: string): Send {
  const root = base.replace(/\/+$/, '');
  return async ({ method, path, body }) => {
    if (!path.startsWith('/api/')) throw new Stopped('refused a request outside /api/');
    for (let attempt = 0; ; attempt++) {
      const reply = await fetch(root + path, {
        method,
        headers: {
          authorization: `Bearer ${token}`,
          accept: 'application/json',
          ...(body !== null && { 'content-type': 'application/json' }),
        },
        body,
        redirect: 'manual',
        signal: AbortSignal.timeout(TIMEOUT_MS),
      });
      if (reply.status !== 429 || attempt === MAX_RETRIES) return { status: reply.status, body: await reply.text() };
      await reply.body?.cancel();
      const after = reply.headers.get('retry-after')?.trim();
      const wait = after && /^\d+$/.test(after) ? Math.min(Number(after), MAX_RETRY_AFTER_SECS) * 1000 : 250 << attempt;
      await new Promise((done) => setTimeout(done, wait));
    }
  };
}
