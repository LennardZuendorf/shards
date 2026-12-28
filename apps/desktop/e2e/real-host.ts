/** What both real-host suites need to boot a disposable `shards-host` and the built app. */
import type { ChildProcess } from "node:child_process";
import { createServer } from "node:net";

export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export const freePort = async () => {
  const server = createServer();
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  const address = server.address();
  await new Promise((r) => server.close(r));
  if (!address || typeof address !== "object") throw new Error("no free port");
  return address.port;
};

export const waitForHttp = async (url: string, what: string, timeoutMs = 30_000) => {
  const until = Date.now() + timeoutMs;
  let last = "";
  while (Date.now() < until) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(2_000) });
      if (r.ok) return;
      last = `HTTP ${r.status}`;
    } catch (e) {
      last = e instanceof Error ? e.message : String(e);
    }
    await sleep(150);
  }
  throw new Error(`${what} did not answer ${url} within ${timeoutMs} ms (${last})`);
};

/** SIGTERM, then SIGKILL after a grace period. Resolves once the process is gone. */
export const stopProcess = async (child: ChildProcess | undefined, graceMs = 3_000) => {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const gone = new Promise((r) => child.once("exit", r));
  child.kill("SIGTERM");
  const timer = setTimeout(() => child.kill("SIGKILL"), graceMs);
  await gone;
  clearTimeout(timer);
};
