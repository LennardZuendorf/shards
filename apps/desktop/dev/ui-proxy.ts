// The Vite process authenticates the webview and keeps both daemon secrets out of the browser.
import { readFile, readdir } from "node:fs/promises";
import type { IncomingHttpHeaders } from "node:http";
import type { AddressInfo } from "node:net";
import { userInfo } from "node:os";
import path from "node:path";
import type { Connect, Plugin, PreviewServer, ViteDevServer } from "vite";

const localNames = new Set(["127.0.0.1", "localhost", "[::1]"]);
const localPeers = new Set(["127.0.0.1", "::ffff:127.0.0.1", "::1"]);

export function allowedRequest(
  method: string | undefined,
  route: string | undefined,
  headers: IncomingHttpHeaders,
  peer: string | undefined,
  port: number | undefined,
): boolean {
  if (!peer || !localPeers.has(peer) || !headers.host || !port) return false;
  let origin: URL;
  try {
    origin = new URL(`http://${headers.host}`);
  } catch {
    return false;
  }
  if (!localNames.has(origin.hostname) || Number(origin.port || 80) !== port || origin.host !== headers.host) return false;
  if (headers.origin && headers.origin !== origin.origin) return false;
  if (headers["sec-fetch-site"] && !["same-origin", "none"].includes(String(headers["sec-fetch-site"]))) return false;
  if (method === "POST") return /^\/api\/call\/(?:host|shards)_[a-z0-9_]+$/.test(route ?? "");
  if (method !== "GET") return false;
  return route === "/api/events" || route === "/api/health" || route === "/api/capabilities"
    || /^\/api\/jobs\/(?:host|shards)_[a-z0-9_]+\/[a-zA-Z0-9_-]+$/.test(route ?? "");
}

export function desktopProxy(target: string, tokenFile: string, version: string): Plugin {
  const endpoint = new URL(target);
  if (endpoint.protocol !== "http:" || !localNames.has(endpoint.hostname) || endpoint.username ||
      endpoint.password || endpoint.pathname !== "/" || endpoint.search || endpoint.hash) {
    throw new Error("SHARDS_HOST_URL must name a local daemon HTTP endpoint");
  }
  const headers = { "x-shards-client": "1", "x-shards-protocol": "2", "x-shards-version": version, "x-shards-jobs": "1" };
  const admission = new URL("/api/ui/session", endpoint);
  let selectedVault: string | undefined;
  let cached: { token: string; session: Promise<string> } | undefined;

  // Match a local launch's protected manifest. The listener cannot choose a secret file.
  async function bootstrapFor(token: string): Promise<string> {
    const run = path.join(userInfo().homedir, ".shards", "run");
    for (const dir of await readdir(run, { withFileTypes: true })) {
      if (!dir.isDirectory() || !/^[a-f0-9]{16}$/.test(dir.name)) continue;
      const state = path.join(run, dir.name);
      try {
        const manifest = JSON.parse(await readFile(path.join(state, "core.json"), "utf8")) as { listener?: string | null };
        if (!manifest.listener || new URL(manifest.listener).port !== endpoint.port) continue;
        if ((await readFile(path.join(state, "core.http-token"), "utf8")).trim() !== token) continue;
        const secret = (await readFile(path.join(state, "core.ui-bootstrap"), "utf8")).trim();
        const vault = dir.name.slice(0, 12);
        if (selectedVault && selectedVault !== vault) continue;
        selectedVault = vault;
        return secret;
      } catch {
        // A daemon may exit while its directory is being inspected.
      }
    }
    throw new Error("no authenticated UI daemon for this development endpoint");
  }

  async function admit(token: string): Promise<string> {
    const bootstrap = await bootstrapFor(token);
    const response = await fetch(admission, {
      method: "POST",
      redirect: "error",
      signal: AbortSignal.timeout(5_000),
      headers: { ...headers, "x-shards-token": token, "x-shards-vault": selectedVault!, "x-shards-ui-bootstrap": bootstrap },
    });
    if (!response.ok) throw new Error("UI admission refused");
    const value = await response.json() as { session?: string };
    if (!value.session || !/^[a-f0-9]{64}$/.test(value.session)) throw new Error("invalid UI session");
    return value.session;
  }

  const middleware: Connect.NextHandleFunction = (req, res, next) => {
    if (!req.url?.startsWith("/api")) return next();
    const port = (req.socket.address() as AddressInfo).port;
    if (!allowedRequest(req.method, req.url, req.headers, req.socket.remoteAddress, port)) {
      res.writeHead(403, { "content-type": "application/json" });
      res.end(JSON.stringify({ kind: "forbidden", message: "request outside the local UI origin or routes" }));
      return;
    }
    void (async () => {
      for (const key of Object.keys(req.headers)) {
        if (key.startsWith("x-shards-")) delete req.headers[key];
      }
      Object.assign(req.headers, headers);
      if (req.url === "/api/health") return next();
      const token = (await readFile(tokenFile, "utf8")).trim();
      req.headers["x-shards-token"] = token;
      if (!cached || cached.token !== token) cached = { token, session: admit(token) };
      const entry = cached;
      try {
        req.headers["x-shards-ui-session"] = await entry.session;
        req.headers["x-shards-vault"] = selectedVault;
      } catch (error) {
        if (entry === cached) cached = undefined;
        throw error;
      }
      res.once("finish", () => {
        if (entry === cached && res.statusCode === 403) cached = undefined;
      });
      next();
    })().catch(() => {
      res.writeHead(503, { "content-type": "application/json" });
      res.end(JSON.stringify({ kind: "network", message: "Could not establish a local UI session with the vault daemon" }));
    });
  };

  function configure(server: ViteDevServer | PreviewServer) {
    server.middlewares.use(middleware);
    server.httpServer?.once("close", () => {
      const entry = cached;
      cached = undefined;
      if (!entry) return;
      void entry.session.then(session => fetch(admission, {
        method: "DELETE",
        redirect: "error",
        signal: AbortSignal.timeout(2000),
        headers: { ...headers, "x-shards-token": entry.token, "x-shards-ui-session": session },
      })).catch(() => { /* The daemon may already have stopped. */ });
    });
  }

  return { name: "shards-desktop-proxy", configureServer: configure, configurePreviewServer: configure };
}
