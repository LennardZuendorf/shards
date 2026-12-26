import assert from "node:assert/strict";

/** Browser-only geometry for UI audit findings 2, 6 and 10: jsdom has no layout. */
export async function runVisibleBreakage({ browser, baseUrl, fixtures: source, installFixtures, screenshotDir }) {
  const fixtures = structuredClone(source);
  fixtures.scratch = [{ type: "scratch", name: "run-log", agent: "codex", tags: [], created: null, updated: "2026-10-19T09:00:00Z", bytes: 12, body: "cursor: 1" }];
  const base = fixtures.tasks[0];
  fixtures.tasks.push(
    { ...base, id: "t-a11y3", title: "Wait for rate limit answer", status: "claimed", claimed_by: "codex", tags: ["needs-input"], order: 3 },
    { ...base, id: "t-a11y4", title: "Ship the report", status: "claimed", claimed_by: "codex", tags: [], order: 4 },
  );
  const failures = [];
  const check = async (name, { width = 1280, theme = "light", motion = "reduce", seed, data = fixtures }, fn) => {
    const context = await browser.newContext({ viewport: { width, height: 820 }, colorScheme: theme, reducedMotion: motion });
    const page = await context.newPage();
    await page.addInitScript(([mode, entries]) => {
      localStorage.setItem("shards-theme", mode);
      for (const [key, value] of Object.entries(entries)) localStorage.setItem(key, value);
    }, [theme, seed ?? {}]);
    await installFixtures(page, { data });
    try { await fn(page); console.log(`Visible breakage PASS ${name}`); }
    catch (error) { failures.push(`${name}: ${error.message}`); }
    // Before and after evidence, also for a failing check.
    if (screenshotDir) await page.screenshot({ path: `${screenshotDir}/breakage-${name.replaceAll(" ", "-")}.png` });
    await context.close();
  };
  const table = { "shards.view.project:n-project1": JSON.stringify({ v: 2, layout: "table" }) };

  await check("sidebar counts", { motion: "no-preference" }, async (page) => {
    // A badge measured while scaled, as the audit saw: the transform must not set the digit step.
    await page.addInitScript(() => addEventListener("DOMContentLoaded", () => {
      const style = document.createElement("style");
      style.id = "shrink-badges";
      style.textContent = '[data-sidebar="menu-badge"] { scale: 0.5; }';
      document.head.append(style);
    }));
    await page.goto(`${baseUrl}/#/inbox`);
    await page.locator('[data-slot="sliding-number-roller"]').first().waitFor();
    await page.waitForTimeout(1500);
    await page.evaluate(() => document.getElementById("shrink-badges").remove());
    await page.waitForTimeout(1000);
    const rollers = await page.locator('[data-slot="sliding-number-roller"]').evaluateAll((els) => els.map((el) => ({
      height: el.offsetHeight,
      steps: [...el.querySelectorAll('[data-slot="sliding-number-display"]')]
        .map((digit) => Math.abs(new DOMMatrix(getComputedStyle(digit).transform).m42))
        .filter((y) => y > 0.5),
    })));
    assert.ok(rollers.length > 0, "no rolling counts rendered");
    for (const { height, steps } of rollers) assert.ok(Math.abs(Math.min(...steps) - height) < 0.5, `digit step ${Math.min(...steps)} != line height ${height}`);
  });

  const surfaces = (page, selector) => page.evaluate((sel) => ({
    page: getComputedStyle(document.querySelector("[data-panel]")).backgroundColor,
    strips: [...document.querySelectorAll(sel)].map((el) => getComputedStyle(el).backgroundColor),
  }), selector);
  for (const theme of ["light", "dark"]) {
    await check(`search strip surface ${theme}`, { theme }, async (page) => {
      await page.goto(`${baseUrl}/#/search?q=accessibility`);
      await page.getByText("Review accessibility evidence").first().waitFor();
      const s = await surfaces(page, "#main .sticky.top-0");
      assert.ok(s.strips.length > 0, "no sticky strip");
      for (const bg of s.strips) assert.equal(bg, s.page);
    });
    await check(`table header and group surface ${theme}`, { theme, seed: table }, async (page) => {
      await page.goto(`${baseUrl}/#/project/n-project1`);
      await page.locator("[data-task-table] [data-group-row]").first().waitFor();
      const s = await surfaces(page, "[data-task-table] thead th, [data-task-table] [data-group-row] th");
      assert.ok(s.strips.length > 1, "no header cells");
      for (const bg of s.strips) assert.equal(bg, s.page);
    });
  }

  for (const width of [390, 720]) {
    for (const [route, title] of [["agents", "Agents"], ["memories", "Memories"], ["scratch", "Scratchpads"]]) {
      await check(`${route} header ${width}`, { width }, async (page) => {
        await page.goto(`${baseUrl}/#/${route}`);
        const header = page.locator("header", { has: page.getByRole("navigation", { name: "Breadcrumb" }) });
        await header.locator("#shards-header-actions button").first().waitFor();
        const label = header.getByRole("navigation", { name: "Breadcrumb" }).locator(".truncate");
        assert.equal(await label.innerText(), title);
        assert.ok(await label.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), "title is truncated");
        const boxes = await header.locator("button, a[href], [data-slot=button]").evaluateAll((els) => els
          .map((el) => { const r = el.getBoundingClientRect(); return { name: el.getAttribute("aria-label") || el.textContent.trim(), l: r.left, r: r.right, t: r.top, b: r.bottom }; })
          .filter((b) => b.r - b.l > 1));
        boxes.push(await label.evaluate((el) => { const r = el.getBoundingClientRect(); return { name: "title", l: r.left, r: r.right, t: r.top, b: r.bottom }; }));
        for (const b of boxes) assert.ok(b.l >= 0 && b.r <= width + 1, `${b.name} outside viewport (${b.l}..${b.r})`);
        for (const [i, a] of boxes.entries()) for (const b of boxes.slice(i + 1)) {
          assert.ok(!(a.l < b.r - 1 && b.l < a.r - 1 && a.t < b.b - 1 && b.t < a.b - 1), `${a.name} overlaps ${b.name}`);
        }
      });
    }
    const long = structuredClone(fixtures);
    long.project.title = "Accessibility review of every surface, table, board and dialog before the autumn release cut";
    await check(`long project title header ${width}`, { width, data: long }, async (page) => {
      await page.goto(`${baseUrl}/#/project/n-project1`);
      const header = page.locator("header", { has: page.getByRole("navigation", { name: "Breadcrumb" }) });
      const label = header.getByRole("navigation", { name: "Breadcrumb" }).locator(".truncate");
      await label.filter({ hasText: long.project.title }).waitFor();
      const centre = async (l) => { const b = await l.boundingBox(); return b.y + b.height / 2; };
      const toggle = await centre(header.locator('[data-sidebar="trigger"]'));
      for (const [name, l] of [["breadcrumb", label], ["Add", header.getByRole("button", { name: "Add task" })]]) {
        assert.ok(Math.abs(await centre(l) - toggle) < 4, `${name} is not on the toggle's row`);
      }
      assert.ok(await label.evaluate((el) => el.scrollWidth > el.clientWidth), "long title is not truncated");
      // One title row; below 640px the view's own actions may add a second row.
      const actions = await header.locator("#shards-header-actions").boundingBox();
      const extra = width < 640 && actions ? actions.height : 0;
      const height = (await header.boundingBox()).height;
      assert.ok(height - extra <= 60, `header is ${height}px (actions row ${extra}px)`);
    });
    await check(`note header ${width}`, { width }, async (page) => {
      await page.goto(`${baseUrl}/#/notes?p=notes%2Fplan.md`);
      const title = page.getByRole("heading", { level: 2, name: "Accessibility plan" });
      await title.waitFor();
      const box = await title.boundingBox();
      assert.ok(box.width >= 250, `note title column is ${box.width}px`);
    });
    await check(`table group name ${width}`, { width, seed: table }, async (page) => {
      await page.goto(`${baseUrl}/#/project/n-project1`);
      const names = page.locator("[data-task-table] [data-group-row] th span.min-w-0.truncate");
      await names.first().waitFor();
      const clipped = await names.evaluateAll((els) => els.filter((el) => el.scrollWidth > el.clientWidth + 1 || el.clientWidth < 1).map((el) => el.textContent));
      assert.deepEqual(clipped, []);
    });
  }
  assert.equal(failures.length, 0, `\n${failures.join("\n")}`);
}
