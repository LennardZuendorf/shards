import assert from "node:assert/strict";

export async function runSplitLayout({ browser, baseUrl, fixtures: sourceFixtures, installFixtures }) {
  const fixtures = structuredClone(sourceFixtures);
  const longTag = "project-with-a-very-long-tag-for-narrow-window-verification";
  fixtures.notes.push({ ...fixtures.notes[0], path: "Projects/launch.md", abs_path: "/fixture/Projects/launch.md", folder: "Projects", title: "Launch", tags: [longTag] });
  for (const width of [390, 720, 900, 1280]) for (const theme of ["light", "dark"]) {
    const context = await browser.newContext({ viewport: { width, height: 820 }, colorScheme: theme, reducedMotion: "reduce" });
    const page = await context.newPage();
    await installFixtures(page, { data: fixtures });
    await page.goto(baseUrl + "/#/notes");
    await page.getByLabel("Filter notes").waitFor();
    const browse = page.getByRole("button", { name: "Folders & tags" });
    if (width < 640) {
      await browse.click();
      await page.getByRole("treeitem", { name: /Projects/ }).click();
      await browse.waitFor();
      await page.waitForFunction(() => document.activeElement?.textContent?.includes("Folders & tags"), null, { timeout: 2000 });
      assert.match(await page.getByTestId("notes-filter").innerText(), /Projects/);
      await browse.click();
      assert.equal(await page.getByRole("treeitem", { name: /Projects/ }).getAttribute("aria-selected"), "true");
      await page.getByRole("tab", { name: "Tags" }).click();
      await page.getByRole("treeitem", { name: /project/ }).click();
      const label = page.getByTestId("notes-filter").locator(":scope > span");
      assert.ok((await label.innerText()).includes("#" + longTag));
      const fits = await label.evaluate(el => el.scrollWidth <= el.clientWidth + 1);
      assert.ok(fits, "long active tag wraps without truncation");
    }
    await page.goto(baseUrl + "/#/memories");
    const sort = page.getByRole("button", { name: "Sort memories" });
    await sort.waitFor();
    assert.equal(await sort.isVisible(), true);
    const toolbar = await sort.evaluate(el => { const p = el.closest(".border-b").getBoundingClientRect(); const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, parentLeft: p.left, parentRight: p.right }; });
    assert.ok(toolbar.left >= toolbar.parentLeft && toolbar.right <= toolbar.parentRight, `sort clipped ${width} ${theme}: ${JSON.stringify(toolbar)}`);
    assert.equal(await page.getByRole("button", { name: "Memories", exact: true }).getAttribute("aria-pressed"), "true");
    await page.goto(baseUrl + "/#/settings");
    if (width < 1200) {
      const selector = page.getByLabel("Settings section", { exact: true });
      await selector.selectOption("about");
      const box = await page.locator("#settings-about").boundingBox();
      assert.equal(await page.locator("#settings-about").evaluate(el => document.activeElement === el), true);
      assert.ok(box && box.y < 820 && box.y >= 0, `About reachable ${width} ${theme}: ${box?.y}`);
    } else await page.getByRole("navigation", { name: "Settings sections" }).waitFor({ state: "visible" });
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    assert.ok(overflow <= 1, `document overflow ${width} ${theme}: ${overflow}`);
    if (width === 390) {
      await page.route("**/api/call/shards_task_list", route => route.fulfill({ status: 500, json: { error: "fixture error" } }));
      await page.goto(baseUrl + "/?agent-error=1#/agents/codex");
      await page.getByText("Couldn’t load the board").waitFor();
      assert.equal(await page.getByRole("heading", { level: 1 }).count(), 1);
    }
    console.log(`Split layout PASS ${width} ${theme}`);
    await context.close();
  }
}
