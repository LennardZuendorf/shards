/// <reference lib="dom" />
/**
 * The views `host-workflow.mjs` does not drive, against the real `shards-host` on the full demo
 * vault: every route but saved views in the browser and the macOS overlay layout, memories, scratchpads, notes,
 * projects, the command menu and what survives a reload. Writes are confirmed in the vault.
 *
 *   node --test e2e/views-workflow.ts
 *
 * Env: SHARDS_BIN, SHARDS_HOST_BIN (default target/release/{shards,shards-host}),
 * E2E_CHROMIUM_PATH. Requires `pnpm -C apps/desktop build` first.
 */
import assert from "node:assert/strict";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { chromium, expect, type Browser, type Page } from "@playwright/test";
import { freePort, stopProcess, waitForHttp } from "./real-host.ts";

const execFileP = promisify(execFile);
const desktopDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const root = path.resolve(desktopDir, "../..");
const shardsBin = path.resolve(root, process.env.SHARDS_BIN ?? "target/release/shards");
const hostBin = path.resolve(root, process.env.SHARDS_HOST_BIN ?? "target/release/shards-host");

describe("desktop views against the real host", { concurrency: false, timeout: 240_000 }, () => {
  let workDir: string, vaultPath: string, appUrl: string, cliEnv: NodeJS.ProcessEnv | undefined;
  let browser: Browser | undefined, host: ChildProcess | undefined, app: ChildProcess | undefined;
  const output: string[] = [];
  // Server logs are only worth printing when something went wrong.
  let booted = false;
  let failed = false;

  const cli = async (...args: string[]) => (await execFileP(shardsBin, ["--vault", vaultPath, ...args], { env: cliEnv, cwd: workDir })).stdout;
  const files = async (space: string) => {
    const dir = path.join(vaultPath, space);
    const names = (await readdir(dir, { recursive: true, encoding: "utf8" })).filter((n) => n.endsWith(".md") && !n.split(path.sep).some((p) => p.startsWith(".")));
    return Promise.all(names.map(async (name) => ({ name, text: await readFile(path.join(dir, name), "utf8") })));
  };
  const snapshot = async () => {
    const out: string[] = [];
    for (const space of ["tasks", "notes", "memories", "scratch"]) for (const f of await files(space)) out.push(`${space}/${f.name} ${createHash("sha256").update(f.text).digest("hex")}`);
    return out.sort();
  };

  /** A fresh window that records page errors; `overlay` is the macOS title bar. */
  const open = async (hash: string, { overlay = false, width = 1280 } = {}) => {
    const context = await browser!.newContext({ viewport: { width, height: 900 }, reducedMotion: "reduce" });
    if (overlay) await context.addInitScript(() => {
      const set = () => !!document.documentElement && !!(document.documentElement.dataset.macosTitlebar = "overlay");
      if (!set()) new MutationObserver((_, observer) => { if (set()) observer.disconnect(); }).observe(document, { childList: true });
    });
    const page = await context.newPage();
    page.setDefaultTimeout(15_000);
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("response", (r) => { if (r.status() >= 400 && new URL(r.url()).pathname.startsWith("/api/")) errors.push(`${r.status()} ${new URL(r.url()).pathname}`); });
    await page.goto(`${appUrl}/${hash}`);
    await page.getByRole("navigation", { name: "Breadcrumb" }).waitFor();
    return { page, context, errors };
  };
  const inWindow = async (hash: string, options: { overlay?: boolean; width?: number }, run: (page: Page) => Promise<void>) => {
    const window = await open(hash, options);
    try {
      await run(window.page);
      assert.deepEqual(window.errors, [], "the page raised errors or the host refused a call");
    } finally {
      await window.context.close();
    }
  };

  /** A test that fails for any reason, the vault side included, gets the server logs printed. */
  const it = (name: string, run: () => Promise<void>) => test(name, async () => {
    try {
      await run();
    } catch (error) {
      failed = true;
      throw error;
    }
  });

  before(async () => {
    workDir = await mkdtemp(path.join(os.tmpdir(), "shards-views-"));
    const vaultDir = path.join(workDir, "demo");
    vaultPath = path.join(vaultDir, "vault");
    const configPath = path.join(vaultDir, "config.toml");
    const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("SHARDS_")));
    cliEnv = { ...env, SHARDS_CONFIG_PATH: configPath, SHARDS_VAULT: vaultPath };
    await execFileP(path.join(root, "scripts/demo-vault.sh"), [vaultDir], { env: { ...env, SHARDS_BIN: shardsBin }, cwd: root });
    // Seeding starts a vault daemon with no HTTP listener; the host has to be the daemon.
    await execFileP(shardsBin, ["daemon", "stop"], { env: cliEnv });
    const tokenFile = path.join(workDir, "host.token");
    const hostPort = await freePort();
    const appPort = await freePort();
    const start = (name: string, command: string, args: string[], extra?: NodeJS.ProcessEnv) => {
      const child = spawn(command, args, { cwd: desktopDir, env: { ...env, SHARDS_HOST_TOKEN_FILE: tokenFile, ...extra }, stdio: ["ignore", "pipe", "pipe"] });
      for (const stream of [child.stdout, child.stderr]) stream.on("data", (chunk: Buffer) => {
        for (const line of String(chunk).split("\n")) if (line.trim()) output.push(`[${name}] ${line}`);
      });
      child.on("exit", (code, signal) => output.push(`[${name}] exited with ${code ?? signal}`));
      return child;
    };
    host = start("shards-host", hostBin, ["--config", configPath, "--port", String(hostPort)]);
    await waitForHttp(`http://127.0.0.1:${hostPort}/api/health`, "shards-host");
    app = start("vite", process.execPath, [path.join(desktopDir, "node_modules/vite/bin/vite.js"), "preview", "--host", "127.0.0.1", "--port", String(appPort), "--strictPort"], { SHARDS_HOST_URL: `http://127.0.0.1:${hostPort}` });
    appUrl = `http://127.0.0.1:${appPort}`;
    await waitForHttp(appUrl, "vite preview");
    browser = await chromium.launch(process.env.E2E_CHROMIUM_PATH ? { executablePath: process.env.E2E_CHROMIUM_PATH } : {});
    booted = true;
  });

  after(async () => {
    await browser?.close();
    await stopProcess(app);
    await stopProcess(host);
    // A seed that failed half way leaves its daemon behind; with none running this is a no-op.
    if (cliEnv) await execFileP(shardsBin, ["daemon", "stop"], { env: cliEnv }).catch(() => {});
    if (!booted || failed) console.error(output.slice(-40).join("\n"));
    // A leftover temp directory must not fail a suite that passed.
    if (workDir) await rm(workDir, { recursive: true, force: true }).catch((e) => console.error(`cleanup: ${e.message}`));
  });

  const heading = (name: string) => (page: Page) => page.locator("#main").getByRole("heading", { level: 1, name, exact: true });
  /** Something only the loaded view draws: the title row changes before a lazy view has arrived. */
  const ROUTES = {
    inbox: heading("Inbox"),
    today: heading("Today"),
    upcoming: heading("Upcoming"),
    waiting: heading("Waiting on me"),
    completed: heading("Completed"),
    search: heading("Search"),
    agents: heading("Agents"),
    memories: (page: Page) => page.locator("#main").getByRole("button", { name: "Recall playground" }),
    scratch: (page: Page) => page.locator("#main").getByRole("textbox", { name: "Filter scratchpads" }),
    notes: (page: Page) => page.locator("#main").getByRole("textbox", { name: "Filter notes" }),
    settings: heading("Settings"),
  };
  for (const overlay of [false, true]) {
    it(`every routed view renders, fits its width and writes nothing (${overlay ? "macOS overlay" : "browser"} layout)`, async () => {
      const written = await snapshot();
      const projects: { id: string; title: string }[] = JSON.parse(await cli("note", "list", "--type", "project", "--json", "--limit", "500"));
      const flights = projects.find((note) => note.title === "Flights Agent");
      assert.ok(flights, "the demo vault has the Flights Agent project");
      const routes = { ...ROUTES, [`project/${flights.id}`]: heading("Flights Agent"), "label/bug": heading("bug") };
      for (const width of [900, 1280]) await inWindow("#/inbox", { overlay, width }, async (page) => {
        for (const [route, loaded] of Object.entries(routes)) {
          await page.evaluate((route) => { location.hash = `/${route}`; }, route);
          await expect(loaded(page), `${route} did not load`).toBeVisible();
          await expect(page.locator("#main [data-slot=skeleton]"), `${route} still loading`).toHaveCount(0);
          await expect(page.getByText("This view hit an error")).toHaveCount(0);
          await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - innerWidth), { message: `${route} at ${width} scrolls sideways` }).toBeLessThanOrEqual(0);
          const ownPanels = route === "notes" || route === "memories";
          await expect(page.locator("[data-panel] nav[aria-label=Breadcrumb]"), `${route} title row`).toHaveCount(overlay && !ownPanels ? 1 : 0);
        }
      });
      assert.deepEqual(await snapshot(), written);
    });
  }

  it("a memory added in the dialog is in the vault", async () => {
    const title = "E2E: ship the views suite before the release";
    await inWindow("#/memories", { overlay: true }, async (page) => {
      await page.getByRole("button", { name: "Add memory" }).click();
      const dialog = page.getByRole("dialog", { name: "Add memory" });
      await dialog.getByPlaceholder("What should be remembered?").fill(title);
      await dialog.getByRole("button", { name: "Remember" }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByText(title).first()).toBeVisible();
    });
    assert.equal((await files("memories")).filter((f) => f.text.includes(title)).length, 1);
    assert.ok((await cli("memory", "list", "--json")).includes(title), "the CLI lists the memory");
  });

  it("ticking and appending to a scratchpad rewrites that file", async () => {
    const pad = async () => (await files("scratch")).find((f) => f.name === path.join("claude-code", "current-session.md"))!.text;
    const before = await pad();
    assert.match(before, /- \[ \] Pin the clock/);
    await inWindow("#/scratch/claude-code/current-session", { overlay: true }, async (page) => {
      await page.getByRole("checkbox", { name: /Pin the clock/ }).or(page.locator("li", { hasText: "Pin the clock" }).getByRole("checkbox")).first().click();
      await expect.poll(pad).toMatch(/- \[x\] Pin the clock/);
      await page.getByRole("textbox", { name: "Leave a note" }).fill("E2E: the operator read this pad");
      await page.getByRole("button", { name: "Append" }).click();
      await expect(page.getByRole("textbox", { name: "Leave a note" })).toHaveValue("");
    });
    const after = await pad();
    assert.match(after, /E2E: the operator read this pad/);
    assert.match(after, /- \[x\] Reproduce with/, "the other ticks stay");
  });

  it("filtering notes opens the match and writes nothing", async () => {
    const written = await snapshot();
    await inWindow("#/notes", { overlay: true }, async (page) => {
      await page.getByRole("textbox", { name: "Filter notes" }).fill("Pricing Decision");
      // Enter opens the first row, so wait until the list has loaded and filtered.
      await expect(page.getByRole("list", { name: "Files" }).getByRole("listitem").first().getByText("Pricing Decision", { exact: true })).toBeVisible();
      await page.getByRole("textbox", { name: "Filter notes" }).press("Enter");
      await expect(page.getByRole("article", { name: "Pricing Decision" })).toBeVisible();
    });
    assert.deepEqual(await snapshot(), written);
  });

  it("a project added from the command menu is a project note", async () => {
    await inWindow("#/today", {}, async (page) => {
      await page.keyboard.press("ControlOrMeta+k");
      const menu = page.getByRole("dialog", { name: "Command menu" });
      await menu.getByRole("combobox").fill("Add project");
      await menu.getByRole("option", { name: /Add project/ }).first().click();
      const dialog = page.getByRole("dialog", { name: "Add project" });
      await dialog.getByPlaceholder("Project name").fill("E2E Harbour");
      await dialog.getByRole("button", { name: /Add|Create/ }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.locator("[data-slot=sidebar-content]").getByRole("link", { name: /E2E Harbour/ })).toBeVisible();
    });
    const projects = JSON.parse(await cli("note", "list", "--type", "project", "--json", "--limit", "500"));
    assert.ok(projects.some((note: { title: string }) => note.title === "E2E Harbour"));
  });

  it("the command menu navigates, and a collapsed sidebar survives a reload", async () => {
    await inWindow("#/today", { overlay: true }, async (page) => {
      await page.keyboard.press("ControlOrMeta+k");
      const menu = page.getByRole("dialog", { name: "Command menu" });
      await menu.getByRole("combobox").fill("Memories");
      await menu.getByRole("option", { name: /^Memories/ }).click();
      await expect(page).toHaveURL(/#\/memories$/);
      const toggle = page.locator('header[aria-label="Window toolbar"]').getByRole("button", { name: "Toggle Sidebar" });
      await toggle.click();
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await page.reload();
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
    });
  });
});
