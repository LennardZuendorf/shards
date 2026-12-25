/** A Todoist that lives in the test process, for a hub that runs in the local Workers runtime. */
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

export interface Task {
  id: string;
  content: string;
  description: string;
  project_id: string;
  priority: number;
  labels: string[];
  checked: boolean;
  completed_at: string | null;
  updated_at: string;
  due?: { date: string; string: string; is_recurring: boolean };
}

export const task = (id: string, content: string, extra: Partial<Task> = {}): Task => ({
  id, content, description: '', project_id: 'p1', priority: 1, labels: [], checked: false, completed_at: null, updated_at: '2026-12-01T00:00:00Z', ...extra,
});

/** Lets one test answer, delay or break a request. `true` means it was handled. */
type Fault = (line: string, response: ServerResponse) => Promise<boolean> | boolean;

export class FakeTodoist {
  tasks = new Map<string, Task>();
  log: { line: string; body: any; authorization: string | undefined }[] = [];
  fault: Fault = () => false;
  url = '';
  private readonly server = createServer((request, response) => void this.answer(request, response));

  async start(): Promise<void> {
    await new Promise<void>((done) => this.server.listen(0, '127.0.0.1', done));
    this.url = `http://127.0.0.1:${(this.server.address() as AddressInfo).port}`;
  }

  stop(): void {
    this.server.closeAllConnections();
    this.server.close();
  }

  /** A new set of tasks, an empty log and no fault. */
  reset(...tasks: Task[]): void {
    this.tasks = new Map(tasks.map((t) => [t.id, t]));
    this.log = [];
    this.fault = () => false;
  }

  /** The requests that changed something, oldest first. */
  posts(): string[] {
    return this.log.filter((entry) => entry.line.startsWith('POST')).map((entry) => entry.line);
  }

  /** Keep the first request that `wanted` picks unanswered until `release`. It is applied then. */
  hold(wanted: (line: string) => boolean) {
    let arrive!: () => void;
    let release!: () => void;
    const arrived = new Promise<void>((done) => (arrive = done));
    const released = new Promise<void>((done) => (release = done));
    let taken = false;
    this.fault = async (line) => {
      if (!taken && wanted(line)) {
        taken = true;
        arrive();
        await released;
      }
      return false;
    };
    return { arrived, release };
  }

  private async answer(request: IncomingMessage, response: ServerResponse) {
    let text = '';
    for await (const chunk of request) text += chunk;
    const url = new URL(request.url ?? '/', 'http://todoist');
    const line = `${request.method} ${url.pathname}`;
    const body = text ? JSON.parse(text) : null;
    this.log.push({ line, body, authorization: request.headers.authorization });
    if (await this.fault(line, response)) return;
    const send = (status: number, value?: unknown) => response.writeHead(status, { 'content-type': 'application/json' }).end(value === undefined ? '' : JSON.stringify(value));
    const page = (rows: unknown[]) => {
      const at = Number(url.searchParams.get('cursor') ?? 0);
      send(200, { results: rows.slice(at, at + 200), next_cursor: at + 200 < rows.length ? String(at + 200) : null });
    };
    if (line === 'GET /api/v1/projects') return page([{ id: 'p1', name: 'Work' }]);
    if (line === 'GET /api/v1/sections') return page([]);
    if (line === 'GET /api/v1/tasks') return page([...this.tasks.values()].filter((t) => !t.checked));
    if (line === 'GET /api/v1/tasks/completed/by_completion_date') return page([...this.tasks.values()].filter((t) => t.checked));
    const [, id, verb] = url.pathname.match(/^\/api\/v1\/tasks\/([^/]+)(?:\/(\w+))?$/) ?? [];
    const found = this.tasks.get(id ?? '');
    if (!found) return send(404);
    if (request.method === 'GET') return send(200, found);
    if (verb === 'close') Object.assign(found, { checked: true, completed_at: '2026-12-02T00:00:00Z' });
    else if (verb === 'reopen') Object.assign(found, { checked: false, completed_at: null });
    else Object.assign(found, body);
    found.updated_at = new Date().toISOString();
    return send(204);
  }
}
