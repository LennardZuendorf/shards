// Browser check for audit findings 3, 4 and 11: run with `node a11y/focus-input.mjs` after `pnpm build`.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const dir = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(dir, "..");
const fixtures = JSON.parse(await readFile(path.join(dir, "fixtures.json"), "utf8"));
const base = "http://127.0.0.1:5397";
const app = spawn(process.execPath, [path.join(root, "node_modules/vite/bin/vite.js"), "preview", "--host", "127.0.0.1", "--port", "5397", "--strictPort"], {
  cwd: root, stdio: "ignore", env: { ...process.env, SHARDS_HOST_URL: "http://127.0.0.1:9" },
});
let browser;
try {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(base)).ok) break; } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const calls = [];
  let tasks = fixtures.tasks;
  await page.route("**/api/**", (route) => {
    const url = new URL(route.request().url());
    calls.push(url.pathname.split("/").at(-1));
    if (url.pathname === "/api/capabilities") return route.fulfill({ json: fixtures.discovery });
    if (url.pathname === "/api/health") return route.fulfill({ json: { status: "ok" } });
    if (url.pathname === "/api/events") return route.fulfill({ status: 204 });
    const tool = url.pathname.split("/").at(-1);
    const value = tool === "shards_task_list" ? tasks
      : tool === "shards_task_get" ? fixtures.tasks[0]
      : tool === "host_projects" ? [fixtures.project]
      : tool === "host_members" ? fixtures.members
      : tool === "host_status" ? { vault: "/fixture", config_path: null, me: "codex", version: "test", spaces: {}, counts: {} }
      : tool === "host_dashboard" ? {} : [];
    return route.fulfill({ json: { value, list: Array.isArray(value) } });
  });
  await page.goto(`${base}/#/today`);
  const row = page.locator('[data-task-row="t-a11y1"]');
  await row.waitFor();
  const mod = (await page.evaluate(() => /Mac/.test(navigator.platform))) ? "Meta" : "Control";
  const marked = () => page.evaluate(() => document.activeElement?.hasAttribute("data-origin") ?? false);
  const mark = (locator) => locator.evaluate((el) => { document.querySelector("[data-origin]")?.removeAttribute("data-origin"); el.setAttribute("data-origin", ""); el.focus(); });
  const returns = async (name, open, dialog) => {
    await open();
    await page.getByRole("dialog", { name: dialog }).waitFor();
    await page.waitForTimeout(500);
    await page.keyboard.press("Escape");
    await page.getByRole("dialog", { name: dialog }).waitFor({ state: "detached" });
    await page.waitForTimeout(100);
    assert.ok(await marked(), `${name}: focus did not return, it is on ${await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 100))}`);
    console.log("ok", name);
  };
  // Projects actions sit behind the sidebar's More row.
  await page.getByRole("button", { name: "More", exact: true }).click();
  const button = page.getByRole("button", { name: "Add project" }).first();

  await mark(button);
  await returns("quick add", () => page.keyboard.press("q"), "Quick add task");
  await returns("command menu", () => page.keyboard.press(`${mod}+k`), "Command menu");
  await returns("shortcut sheet", () => page.keyboard.press("Shift+?"), "Keyboard shortcuts");
  await returns("add project", () => page.keyboard.press("Enter"), /project/i);
  await returns("palette then quick add", async () => {
    await page.keyboard.press(`${mod}+k`);
    await page.getByRole("option", { name: /^Add task/ }).click();
  }, "Quick add task");

  await page.keyboard.press("Shift+?");
  await page.getByRole("dialog", { name: "Keyboard shortcuts" }).waitFor();
  assert.ok((await page.getByRole("dialog").innerText()).includes("Toggle sidebar"));
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await page.keyboard.press("q");
  await page.waitForTimeout(300);
  assert.match(page.url(), /#\/today/);
  assert.equal(await page.getByRole("dialog", { name: "Quick add task" }).count(), 0);
  await page.keyboard.press("Shift+?");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  console.log("ok hotkeys silent behind a dialog, ? closes its own sheet");

  await page.setViewportSize({ width: 900, height: 800 });
  await mark(row);
  await returns("task detail sheet", async () => {
    await page.keyboard.press("j");
    await mark(row);
    await page.keyboard.press("Enter");
  }, "Details");

  // The sheet is a modal: task keys still work in it, shell keys do not.
  await page.keyboard.press("Enter");
  await page.getByRole("dialog", { name: "Details" }).waitFor();
  await page.waitForTimeout(500);
  // The sheet may focus a text field; plain keys need a button.
  await page.getByRole("dialog", { name: "Details" }).getByRole("button", { name: "Close" }).focus();
  await page.keyboard.press("q");
  await page.keyboard.press("4"); // not "1": the fixture task is already urgent
  await page.waitForTimeout(500);
  assert.equal(await page.getByRole("dialog", { name: "Quick add task" }).count(), 0);
  assert.ok(calls.includes("shards_task_update"), "priority key did nothing inside the detail sheet");
  console.log("ok detail sheet keys");

  await page.getByRole("dialog", { name: "Details" }).getByRole("button", { name: "Close" }).click();
  await page.getByRole("dialog", { name: "Details" }).waitFor({ state: "detached" });

  // Finding 4: j inside the sheet moves the cursor; closing returns to that task, not the origin.
  tasks = [fixtures.tasks[0], { ...fixtures.tasks[0], id: "t-a11y3", title: "Second row", subtasks: undefined, parent: undefined }];
  await page.goto(`${base}/#/all`);
  await page.reload();
  await page.locator('[data-task-row="t-a11y3"]').waitFor();
  await row.first().focus();
  await page.keyboard.press("Enter");
  await page.getByRole("dialog", { name: "Details" }).waitFor();
  await page.waitForTimeout(500);
  await page.getByRole("dialog", { name: "Details" }).getByRole("button", { name: "Close" }).focus();
  await page.keyboard.press("j");
  await page.waitForTimeout(500);
  await page.waitForURL(/t-a11y3/);
  await page.waitForTimeout(500);
  await page.keyboard.press("Escape");
  await page.getByRole("dialog", { name: "Details" }).waitFor({ state: "detached" });
  await page.waitForTimeout(100);
  const at = await page.evaluate(() => [
    document.activeElement?.getAttribute("data-task-row"),
    document.querySelector("[data-task-row][data-selected]")?.getAttribute("data-task-row"),
  ]);
  assert.deepEqual(at, ["t-a11y3", "t-a11y3"]);
  console.log("ok sheet close keeps the cursor");

  await page.goto(`${base}/#/search`);
  const field = page.getByRole("main").locator("input").first();
  await field.focus();
  const sidebar = () => page.locator('[data-slot="sidebar"][data-state]').getAttribute("data-state");
  const before = await sidebar();
  await page.keyboard.press(`${mod}+b`);
  assert.equal(await sidebar(), before);
  await field.blur();
  await page.keyboard.press(`${mod}+b`);
  assert.notEqual(await sidebar(), before);
  console.log("ok mod+b");
} finally {
  await browser?.close();
  app.kill("SIGTERM");
}
