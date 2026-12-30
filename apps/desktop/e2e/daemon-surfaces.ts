/** Run against staged Rust binaries and the built UI with node --experimental-strip-types --test. */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtemp, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import test from "node:test";
import { chromium } from "@playwright/test";
import { stopProcess } from "./real-host.ts";

const desktop = path.resolve(import.meta.dirname, "..");
const root = path.resolve(desktop, "../..");
const bin = path.resolve(root, process.env.SHARDS_E2E_BIN_DIR ?? "target/debug");

async function freePort(): Promise<number> {
  const socket = net.createServer();
  await new Promise<void>((resolve, reject) => socket.once("error", reject).listen(0, "127.0.0.1", resolve));
  const address = socket.address();
  assert.ok(address && typeof address === "object");
  await new Promise<void>((resolve, reject) => socket.close(e => e ? reject(e) : resolve()));
  return address.port;
}

test("Desktop links a real hub while the UI, CLI and MCP share a daemon", { timeout: 90_000 }, async t => {
  const tmp = await mkdtemp(path.join(os.tmpdir(), "shards-surfaces-"));
  t.after(() => rm(tmp, { recursive: true, force: true }));
  const vault = path.join(tmp, "vault");
  await mkdir(vault);
  const config = path.join(tmp, "config.toml");
  await writeFile(config, `[core]\nvault_path = ${JSON.stringify(vault)}\nme = "owner"\nagent = "owner"\n[tasks]\ncollections = ["owner","test-agent"]\n[[members]]\nid = "test-agent"\nname = "Review Agent"\nkind = "agent"\n`);
  const env = { ...process.env };
  for (const k of Object.keys(env)) if (/^(SHARDS_|MESH_)/.test(k)) delete env[k];
  Object.assign(env, {
    SHARDS_CONFIG_PATH: config,
    SHARDS_HOST_TOKEN_FILE: path.join(tmp, "dev.token"),
    SHARDS_KEYCHAIN_FAKE_DIR: path.join(tmp, "first-keychain"),
  });
  function start(exe: string, args: string[], extra: NodeJS.ProcessEnv = {}) {
    const child = spawn(exe, args, { cwd: desktop, env: { ...env, ...extra }, stdio: ["pipe", "pipe", "pipe"] });
    let logs = "";
    child.stdout.on("data", chunk => { logs = (logs + String(chunk)).slice(-8192); });
    child.stderr.on("data", chunk => { logs = (logs + String(chunk)).slice(-8192); });
    t.after(async () => {
      if (child.exitCode === null && child.signalCode === null) {
        const exited = new Promise<void>(resolve => child.once("exit", () => resolve()));
        child.kill("SIGTERM");
        await Promise.race([exited, delay(4000, undefined, { ref: false })]);
        if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
      }
    });
    return { child, logs: () => logs };
  }
  async function ready(url: string, process: ReturnType<typeof start>) {
    const end = Date.now() + 15_000;
    while (Date.now() < end && process.child.exitCode === null) {
      try { if ((await fetch(url, { signal: AbortSignal.timeout(1000) })).ok) return; } catch { /* still starting */ }
      await delay(50);
    }
    throw new Error(`unavailable ${url}: ${process.logs()}`);
  }
  const port = await freePort();
  const hostUrl = `http://127.0.0.1:${port}`;
  const daemon = start(path.join(bin, "shards-daemon"), ["--port", String(port)]);
  await ready(`${hostUrl}/api/health`, daemon);
  const cli = (...args: string[]) => execFileSync(path.join(bin, "shards"), args, { env, encoding: "utf8", timeout: 10_000 });
  const pid = () => JSON.parse(cli("daemon", "status", "--json")).pid as number;
  assert.equal(pid(), daemon.child.pid);

  const stdio = start(path.join(bin, "shards-mcp"), [], { SHARDS_AGENT: "test-agent" });
  const lines = createInterface({ input: stdio.child.stdout })[Symbol.asyncIterator]();
  let seq = 0;
  async function rpc(method: string, params: object) {
    const id = ++seq;
    stdio.child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    const line = await Promise.race([lines.next(), delay(12_000, undefined, { ref: false }).then(() => { throw new Error(`MCP ${method} timed out: ${stdio.logs()}`); })]);
    assert.ok(!line.done, `MCP exited: ${stdio.logs()}`);
    const reply = JSON.parse(line.value);
    assert.equal(reply.id, id);
    assert.ok(!reply.error, JSON.stringify(reply.error));
    assert.ok(!reply.result.isError, JSON.stringify(reply.result.content));
    return reply.result;
  }
  await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "desktop-acceptance", version: "1" } });
  stdio.child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
  const tool = async (name: string, args: object) => (await rpc("tools/call", { name, arguments: args })).structuredContent;
  const title = "Verify shared daemon";
  const created = JSON.parse(cli("task", "new", title, "--json"));
  const id = created.id as string;
  assert.match(id, /^t-/);

  const uiPort = await freePort();
  const uiUrl = `http://127.0.0.1:${uiPort}`;
  const vite = start(process.execPath, [path.join(desktop, "node_modules/vite/bin/vite.js"), "preview", "--host", "127.0.0.1", "--port", String(uiPort), "--strictPort"], { SHARDS_HOST_URL: hostUrl });
  await ready(uiUrl, vite);
  const browser = await chromium.launch({ headless: true, executablePath: process.env.E2E_CHROMIUM_PATH });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } });
  const failures: string[] = [];
  page.on("response", response => { if (response.url().includes("/api/") && response.status() >= 400) failures.push(`${response.status()} ${response.url()}`); });
  await page.goto(`${uiUrl}/#/inbox`, { waitUntil: "domcontentloaded" });
  const row = page.locator(`[data-task-row="${id}"]`).first();
  await row.waitFor({ timeout: 10_000 }).catch(error => { throw new Error(`${error}\n${failures.join("\n")}\n${vite.logs()}`); });
  await row.getByText(title, { exact: true }).click();
  const claim = await tool("shards_task_claim", { task_id: id });
  assert.equal(claim.claimed_by, "test-agent");
  await page.locator("[data-task-detail]").getByText("Review Agent is working on it").waitFor({ timeout: 10_000 });
  assert.match(cli("task", "list", "--status", "claimed"), /test-agent.*Verify shared daemon/);
  const task = JSON.parse(cli("task", "get", id, "--json"));
  assert.equal(task.claimed_by, "test-agent");
  assert.equal(task.status, "claimed");
  assert.equal(pid(), daemon.child.pid);

  // An editor writes Markdown directly, without calling any Shards surface.
  const rel = (await readdir(vault, { recursive: true })).find(f => path.basename(f) === `${id}.md`);
  assert.ok(rel);
  const file = path.join(vault, rel);
  const old = await readFile(file, "utf8");
  assert.ok(old.includes(title));
  const edited = "Externally edited daemon task";
  await writeFile(file, old.replace(title, edited));
  await row.getByText(edited, { exact: true }).waitFor({ timeout: 10_000 });

  // Both server starts use the same volume and URL. No external service or credentials.
  const adminSecret = "desktop-e2e-admin-secret-0123456789";
  const hubPort = await freePort();
  const hubUrl = `http://127.0.0.1:${hubPort}`;
  const hubVolume = path.join(tmp, "hub");
  await mkdir(hubVolume);
  const startHub = () => start(path.join(bin, "shards-server"), [], {
    ADMIN_SECRET: adminSecret,
    SHARDS_DATA_DIR: hubVolume,
    PORT: String(hubPort),
    ADMIN_SECRET_FILE: "",
    TODOIST_TOKEN: "",
    TODOIST_TOKEN_FILE: "",
    TODOIST_URL: "",
  });
  let hub = startHub();
  await ready(`${hubUrl}/health`, hub);

  await page.goto(`${uiUrl}/#/settings`, { waitUntil: "domcontentloaded" });
  const remote = page.locator("#settings-remote-server");
  await remote.getByText("Not linked", { exact: true }).waitFor();
  await remote.getByRole("button", { name: "Add server" }).click();
  const link = page.getByRole("dialog", { name: "Add remote server" });
  assert.notEqual(await link.getByLabel("Device name").inputValue(), "");
  assert.equal(JSON.parse(cli("sync", "status", "--json")).linked, false);
  await link.getByLabel("Server URL").fill(hubUrl);
  await link.getByLabel("Device name").fill("desktop-first");
  await link.getByRole("button", { name: "Check server" }).click();
  await link.getByText("Server is healthy.").waitFor({ timeout: 10_000 });
  await link.getByLabel("Server admin secret").fill(adminSecret);
  await link.getByRole("button", { name: "Link vault" }).click();
  await link.waitFor({ state: "hidden", timeout: 15_000 });
  await remote.getByText(/Last successful sync/).waitFor({ timeout: 10_000 });
  assert.equal(JSON.parse(cli("sync", "status", "--json")).linked, true);

  // A second device joining after a server restart can read the first device's task.
  await stopProcess(hub.child, 5_000);
  hub = startHub();
  await ready(`${hubUrl}/health`, hub);
  const secondVault = path.join(tmp, "second-vault");
  const secondConfig = path.join(tmp, "second.toml");
  await mkdir(secondVault);
  await writeFile(secondConfig, `[core]\nvault_path = ${JSON.stringify(secondVault)}\nme = "owner"\n`);
  const secondEnv = {
    ...env,
    SHARDS_CONFIG_PATH: secondConfig,
    SHARDS_HOST_TOKEN_FILE: path.join(tmp, "second.token"),
    SHARDS_KEYCHAIN_FAKE_DIR: path.join(tmp, "second-keychain"),
  };
  const secondPort = await freePort();
  const second = start(path.join(bin, "shards-daemon"), ["--port", String(secondPort)], secondEnv);
  await ready(`http://127.0.0.1:${secondPort}/api/health`, second);
  function secondCli(...args: string[]) {
    return execFileSync(path.join(bin, "shards"), args, {
      env: { ...secondEnv, SHARDS_HUB_ADMIN_SECRET: adminSecret }, encoding: "utf8", timeout: 10_000,
    });
  }
  secondCli("sync", "setup", "--hub", hubUrl, "--device", "desktop-second");
  assert.equal(JSON.parse(secondCli("task", "get", id, "--json")).title, edited);
  const secondTitle = "Task from the second device";
  const secondId = JSON.parse(secondCli("task", "new", secondTitle, "--json")).id as string;
  secondCli("sync", "--once");
  await remote.getByRole("button", { name: "Sync now" }).click();
  await remote.getByText(/Sync pass finished/).waitFor({ timeout: 10_000 });
  await page.goto(`${uiUrl}/#/inbox`, { waitUntil: "domcontentloaded" });
  await page.locator(`[data-task-row="${secondId}"]`).getByText(secondTitle, { exact: true }).waitFor({ timeout: 10_000 });
  await page.goto(`${uiUrl}/#/settings`, { waitUntil: "domcontentloaded" });

  // Use the secret shown once by Settings as a fresh read-only Streamable HTTP client.
  await remote.getByRole("button", { name: "Create token" }).click();
  const createToken = page.getByRole("dialog", { name: "Create agent token" });
  await createToken.getByLabel("Agent name").fill("test-agent");
  assert.equal(await createToken.getByLabel("Access").inputValue(), "read");
  await createToken.getByLabel("Server admin secret").fill(adminSecret);
  await createToken.getByRole("button", { name: "Create token" }).click();
  const issued = page.getByRole("dialog", { name: "Connect your MCP client" });
  await issued.waitFor({ timeout: 10_000 });
  const token = (await issued.locator("code").filter({ hasText: /^shards_/ }).first().textContent())?.trim();
  assert.ok(token?.startsWith("shards_"), "the issued credential is visible once");
  await issued.getByRole("button", { name: "Done" }).click();
  await issued.waitFor({ state: "hidden" });
  const mcp = (method: string, params: object) => fetch(`${hubUrl}/mcp`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${token}`,
      accept: "application/json, text/event-stream",
      "content-type": "application/json",
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    signal: AbortSignal.timeout(5_000),
  });
  async function result(method: string, params: object) {
    const reply = await mcp(method, params);
    assert.equal(reply.status, 200);
    const payload = await reply.json();
    assert.ok(payload.result && !payload.error);
    return payload.result;
  }
  await result("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "desktop-acceptance", version: "1" } });
  const { tools } = await result("tools/list", {});
  const offered = tools.map((entry: { name: string }) => entry.name);
  assert.ok(offered.includes("shards_task_get"));
  assert.ok(!offered.includes("shards_task_new") && !offered.includes("shards_note_list"));
  const got = await result("tools/call", { name: "shards_task_get", arguments: { id: secondId } });
  assert.equal(JSON.parse(got.content[0].text).title, secondTitle);
  const denied = await result("tools/call", { name: "shards_task_new", arguments: { title: "Read-only write attempt" } });
  assert.equal(denied.isError, true);

  await remote.getByRole("button", { name: /(?:View tokens|Refresh token list)/ }).click();
  const listTokens = page.getByRole("dialog", { name: "View agent tokens" });
  await listTokens.getByLabel("Server admin secret").fill(adminSecret);
  await listTokens.getByRole("button", { name: "View tokens" }).click();
  await remote.getByRole("button", { name: /Revoke token for test-agent/ }).click();
  const revoke = page.getByRole("dialog", { name: "Revoke agent token?" });
  await revoke.getByLabel("Server admin secret").fill(adminSecret);
  await revoke.getByRole("button", { name: "Revoke token" }).click();
  await revoke.waitFor({ state: "hidden" });
  assert.equal((await mcp("tools/list", {})).status, 401);

  // A failed graceful unlink leaves the device linked, and exposes a separate force action.
  await stopProcess(hub.child, 5_000);
  await remote.getByRole("button", { name: "Check connection" }).click();
  await remote.getByText("Unhealthy or unreachable").waitFor({ timeout: 10_000 });
  const unlinkDialog = () => page.getByRole("dialog", { name: /^Unlink / });
  await remote.getByRole("button", { name: "Unlink", exact: true }).click();
  await unlinkDialog().getByRole("button", { name: "Unlink vault" }).click();
  await remote.getByRole("button", { name: "Force unlink" }).waitFor({ timeout: 15_000 });
  assert.equal(JSON.parse(cli("sync", "status", "--json")).linked, true);
  hub = startHub();
  await ready(`${hubUrl}/health`, hub);
  await remote.getByRole("button", { name: "Unlink", exact: true }).click();
  await unlinkDialog().getByRole("button", { name: "Unlink vault" }).click();
  await remote.getByText("Not linked", { exact: true }).waitFor({ timeout: 15_000 });
  assert.equal(JSON.parse(cli("sync", "status", "--json")).linked, false);

  await browser.close();
  assert.equal((await tool("shards_task_get", { id })).title, edited);
  assert.equal((await tool("shards_task_release", { task_id: id })).status, "open");
  assert.equal(pid(), daemon.child.pid);
  t.diagnostic(`Daemon PID ${pid()} served the CLI, browser and persistent MCP session for ${id}.`);
});
