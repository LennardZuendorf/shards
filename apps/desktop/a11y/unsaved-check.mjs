// Drives the editors in a real page and reads the unsaved registry. Usage: node a11y/unsaved-check.mjs <base-url>
import assert from "node:assert/strict";
import { chromium } from "@playwright/test";

const base = process.argv[2];
if (!base) throw new Error("usage: unsaved-check.mjs <base-url>");

const browser = await chromium.launch({ headless: true, ...(process.env.A11Y_CHROMIUM_PATH ? { executablePath: process.env.A11Y_CHROMIUM_PATH } : {}) });
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  // Same Vite module instance as the app.
  const dirty = () => page.evaluate(() => import("/src/lib/unsaved.ts").then((m) => m.hasUnsaved()));
  const becomes = async (value, step) => {
    const until = Date.now() + 3000;
    while ((await dirty()) !== value && Date.now() < until) await page.waitForTimeout(100);
    assert.equal(await dirty(), value, step);
  };
  const comment = page.getByRole("textbox", { name: "Add a comment" });
  const openFirstTask = async () => {
    await page.locator("[data-task-row]").first().click({ position: { x: 200, y: 10 } });
    await comment.waitFor();
  };
  const closeDetail = async () => {
    await page.getByRole("button", { name: /^Close( details)?$/ }).first().click();
    await comment.waitFor({ state: "hidden" });
  };

  await page.goto(`${base}/#/inbox`);
  await page.locator("[data-task-row]").first().waitFor();
  await becomes(false, "1: clean on load");
  await page.keyboard.press("q");
  const quickAdd = page.getByRole("dialog", { name: "Quick add task" });
  await quickAdd.locator("textarea").first().waitFor();
  await page.waitForTimeout(300);
  await page.keyboard.type("abc");
  await becomes(true, "1: quick add text");
  await page.keyboard.press("Escape");
  if (await quickAdd.isVisible()) await page.keyboard.press("Escape");
  await quickAdd.waitFor({ state: "hidden" });
  await becomes(false, "1: quick add closed");

  await openFirstTask();
  await comment.fill("note");
  await becomes(true, "2: comment typed");
  await closeDetail();
  await becomes(true, "2: comment kept after close");
  await openFirstTask();
  await comment.fill("");
  await becomes(false, "2: comment cleared");

  await comment.fill("sent comment");
  await page.getByRole("button", { name: "Send comment" }).click();
  await closeDetail();
  await becomes(false, "3: comment sent, pane closed at once");

  await openFirstTask();
  await page.locator('[title="Click to edit"]:not(h2), button:has-text("Add description")').first().click();
  const description = page.getByRole("textbox", { name: "Task description" });
  await description.waitFor();
  await description.press("End");
  await page.keyboard.type("x");
  await becomes(true, "4: description typed");
  await page.getByRole("status").filter({ hasText: "Saved" }).waitFor();
  await becomes(false, "4: description saved");

  await page.goto(`${base}/#/memories`);
  await page.getByRole("button", { name: /Add memory/ }).first().waitFor();
  await page.waitForTimeout(500);
  await page.keyboard.press("j");
  await page.getByRole("button", { name: "Append", exact: true }).click();
  await page.getByRole("textbox", { name: "Memory body" }).fill("more");
  await becomes(true, "5: memory append typed");
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await becomes(false, "5: memory append cancelled");
  console.log("unsaved check: ok");
} finally {
  await browser.close();
}
