// Usage: node a11y/native-check.mjs <base-url>
// Browser checks for the desktop-behaviour rules: no ring on #main, desktop-only keys unbound.
import assert from "node:assert/strict";
import { chromium } from "@playwright/test";

const base = process.argv[2] ?? "http://127.0.0.1:5173";
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  await page.goto(`${base}/#/today`);
  await page.locator("#main").waitFor();
  await page.waitForTimeout(500);
  await page.keyboard.press("g");
  await page.keyboard.press(",");
  await page.waitForFunction(() => location.hash === "#/settings");
  const outline = await page.locator("#main").evaluate((e) => {
    e.focus();
    return getComputedStyle(e).outlineStyle;
  });
  assert.equal(outline, "none");

  await page.goto(`${base}/#/inbox`);
  await page.locator("#main").waitFor();
  await page.waitForTimeout(500);
  await page.keyboard.press("Control+Comma");
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => location.hash), "#/inbox");
  console.log("native-check: ok");
} finally {
  await browser.close();
}
