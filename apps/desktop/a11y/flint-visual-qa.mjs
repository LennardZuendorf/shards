import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";

const settle = page => page.evaluate(async () => {
  await document.fonts.ready;
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
});

/** Geometry complements screenshots: AA checks cannot detect controls painted over task text. */
async function taskRowGeometry(row) {
  return row.evaluate(root => {
    const controls = [...root.querySelectorAll('button[aria-label="Set due date"], button[aria-label="Priority"], button[aria-label="More actions"]')];
    const rectOf = rect => ({ left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom });
    const visible = element => {
      for (let node = element; node && node !== root.parentElement; node = node.parentElement) {
        const style = getComputedStyle(node);
        if (style.display === "none" || style.visibility === "hidden" || Number(style.opacity) === 0) return false;
      }
      return true;
    };
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const text = [];
    let nodeIndex = 0;
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      nodeIndex++;
      if (!node.textContent.trim() || !visible(node.parentElement)) continue;
      const range = document.createRange(); range.selectNodeContents(node);
      for (const raw of range.getClientRects()) {
        let rect = rectOf(raw);
        // Only compare painted text inside clipped labels, not intentionally elided tails.
        for (let parent = node.parentElement; parent && parent !== root; parent = parent.parentElement) {
          const style = getComputedStyle(parent);
          if ([style.overflowX, style.overflow].some(value => ["hidden", "clip"].includes(value))) {
            const bounds = parent.getBoundingClientRect();
            rect = { left: Math.max(rect.left, bounds.left), right: Math.min(rect.right, bounds.right), top: Math.max(rect.top, bounds.top), bottom: Math.min(rect.bottom, bounds.bottom) };
          }
        }
        if (rect.right > rect.left && rect.bottom > rect.top) text.push({ nodeIndex, value: node.textContent.trim(), rect });
      }
    }
    const bounds = root.getBoundingClientRect();
    const titleRange = document.createRange();
    titleRange.selectNodeContents(root.querySelector("[data-task-title]"));
    const firstLine = [...titleRange.getClientRects()].find(rect => rect.width > 0 && rect.height > 0);
    const checkbox = root.querySelector('[role="checkbox"]').getBoundingClientRect();
    const centerY = rect => (rect.top + rect.bottom) / 2;
    return {
      controls: controls.filter(visible).map(button => ({ name: button.getAttribute("aria-label"), rect: rectOf(button.getBoundingClientRect()) })),
      text, row: rectOf(bounds), viewport: { width: innerWidth, height: innerHeight },
      firstLineCheckboxOffset: firstLine ? Math.abs((firstLine.top + firstLine.bottom) / 2 - (checkbox.top + checkbox.bottom) / 2) : null,
      firstLineCenter: firstLine ? centerY(firstLine) : null,
      checkboxCenter: centerY(checkbox),
      whoCenters: [...root.querySelectorAll('[data-row-who]')].filter(visible).map(element => centerY(element.getBoundingClientRect())),
    };
  });
}

export async function runFlintVisualQa({ browser, baseUrl, fixtures, installFixtures, screenshotDir }) {
  const output = screenshotDir ?? "/private/tmp/shards-flint-visual-fixes";
  await mkdir(output, { recursive: true });
  const failures = [];
  let passed = 0;
  const check = async (name, run) => {
    if (process.env.FLINT_VISUAL_FILTER && !name.includes(process.env.FLINT_VISUAL_FILTER)) return;
    try { await run(); passed++; console.log(`Visual PASS: ${name}`); }
    catch (error) { failures.push({ name, error }); console.error(`Visual FAIL: ${name}\n${error.stack ?? error}`); }
  };
  const create = async ({ width = 1280, mode = "light", hash = "#/today", storage = {}, data = structuredClone(fixtures), waitBreadcrumb = true } = {}) => {
    const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: mode, reducedMotion: "reduce" });
    const page = await context.newPage(); page.setDefaultTimeout(5_000);
    await page.addInitScript(storage => {
      for (const [key, value] of Object.entries(storage)) localStorage.setItem(key, value);
    }, { "shards-theme": mode, ...storage });
    await installFixtures(page, { data });
    await page.goto(`${baseUrl}/${hash}`);
    if (waitBreadcrumb) await page.getByRole("navigation", { name: "Breadcrumb" }).waitFor();
    await settle(page);
    return { context, page };
  };

  for (const mode of ["light", "dark"]) for (const width of [1280, 900, 720, 390]) for (const density of ["comfortable", "compact"]) {
    await check(`task hover and keyboard actions preserve metadata · ${mode}/${width}/${density}`, async () => {
      const data = structuredClone(fixtures);
      data.me = "codex";
      data.members = [{ id: "codex", name: "Codex", kind: "human" }, { id: "alex", name: "Alex", kind: "human" }];
      data.tasks = [{ ...data.tasks[0], status: "claimed", owner: "codex", claimed_by: "alex", priority: "normal", tags: ["administration", "planning"], due: "2026-10-28T18:30", deadline: "2026-10-30", recur: "FREQ=DAILY;INTERVAL=1", recur_from: "due", section: "Planning" }];
      data.tasks.push({ ...data.tasks[0], id: "t-domain", title: "Renew the shards.app domain", status: "open", claimed_by: null, tags: ["admin"], project: null, section: null, due: "2026-10-28", recur: null, recur_from: null });
      const parentTitle = "Verify dashboard results and separate recent satisfaction from historical survey scores";
      data.tasks.push({ ...data.tasks[0], id: "t-parent", title: parentTitle, due: null, deadline: null, recur: null });
      data.tasks[0].parent = "t-parent";
      data.tasks[0].title = "Follow up with the research team about historical survey scores";
      const { context, page } = await create({ width, mode, data, storage: { "shards.view.today": JSON.stringify({ group: "default", sort: "manual", dir: "asc", density, filters: {} }) } });
      try {
        for (const id of ["t-a11y1", "t-domain"]) {
          const row = page.locator(`[data-task-row="${id}"]`);
          await row.waitFor();
          for (const interaction of ["hover", "keyboard"]) {
            if (interaction === "hover") await row.hover();
            else { await page.mouse.move(0, 0); await row.focus(); await page.keyboard.press("Tab"); }
            await settle(page);
            const action = row.getByRole("button", { name: "More actions", exact: true });
            await expect(action).toBeVisible();
            const geometry = await taskRowGeometry(row);
            if (id === "t-a11y1") {
              const parent = await row.getByText(parentTitle, { exact: true }).boundingBox();
              const title = await row.locator("[data-task-title]").boundingBox();
              assert.ok(title && parent && parent.y >= title.y + title.height - 1, "the parent breadcrumb belongs below the complete child title");
              assert.ok(title.width >= 125, `subtask title needs readable line lengths; received ${title.width}px`);
              assert.equal(geometry.whoCenters.length, 1, "the claimed subtask should show its worker");
              // Narrow rows move who to the second line.
              if (width > 720) assert.ok(geometry.whoCenters[0] >= geometry.row.top && geometry.whoCenters[0] <= geometry.row.bottom, "the worker stays inside its row");
            }
            if (id !== "t-a11y1" && width !== 390) assert.ok(geometry.firstLineCheckboxOffset !== null && geometry.firstLineCheckboxOffset <= 4, `title first line must align with its checkbox within 4px; received ${geometry.firstLineCheckboxOffset}px`);
            const actionCenters = geometry.controls.map(control => (control.rect.top + control.rect.bottom) / 2);
            // The checkbox and actions centre on the row, or on the title line when the row wraps.
            for (const center of width === 390 || id === "t-a11y1" ? [] : [geometry.checkboxCenter, ...actionCenters]) {
              assert.ok(Math.abs(center - geometry.firstLineCenter) <= 2, `first-line content and row actions must share a vertical center within 2px; title=${geometry.firstLineCenter}, item=${center}`);
            }
            const intersections = [];
            const textIntersections = [];
            for (let i = 0; i < geometry.text.length; i++) for (let j = i + 1; j < geometry.text.length; j++) {
              const a = geometry.text[i], b = geometry.text[j];
              // Chromium can report the clipped text and its ellipsis as overlapping rects for the same node.
              if (a.nodeIndex === b.nodeIndex) continue;
              const x = Math.min(a.rect.right, b.rect.right) - Math.max(a.rect.left, b.rect.left);
              const y = Math.min(a.rect.bottom, b.rect.bottom) - Math.max(a.rect.top, b.rect.top);
              if (x > 1 && y > 1) textIntersections.push(`“${a.value}” overlaps “${b.value}” by ${Math.round(x)}×${Math.round(y)}px`);
            }
            for (const control of geometry.controls) {
              assert.ok(control.rect.left >= 0 && control.rect.right <= geometry.viewport.width + 1, `${control.name} must remain horizontally reachable`);
              assert.ok(control.rect.top >= geometry.row.top - 1 && control.rect.bottom <= geometry.row.bottom + 1, `${control.name} must fit within its row`);
              for (const text of geometry.text) {
                const x = Math.min(control.rect.right, text.rect.right) - Math.max(control.rect.left, text.rect.left);
                const y = Math.min(control.rect.bottom, text.rect.bottom) - Math.max(control.rect.top, text.rect.top);
                if (x > 1 && y > 1) intersections.push(`${control.name} overlaps “${text.value}” by ${Math.round(x)}×${Math.round(y)}px`);
              }
            }
            await page.screenshot({ path: path.join(output, `task-${id}-${interaction}-${mode}-${width}-${density}.png`) });
            assert.equal(geometry.controls.length, width === 390 ? 2 : 3, "required first-line actions must stay reachable");
            assert.deepEqual(intersections, [], "row actions must reserve space rather than paint over readable metadata");
            assert.deepEqual(textIntersections, [], "task titles and metadata must not paint over each other");
          }
        }
      } finally { await context.close(); }
    });
  }

  for (const grouping of [["default"], ["due", "priority"]]) await check(`task group divider spacing · ${grouping.join("/")}`, async () => {
    const data = structuredClone(fixtures);
    data.me = "codex";
    data.tasks = data.tasks.map(task => ({ ...task, owner: data.me, claimed_by: null, priority: "high" }));
    data.tasks[0].title = "Build and test the first Duty of Care API slice with the delivery team and the travellers pilot";
    data.tasks[0].tags = ["accessibility", "planning", "release"];
    const { context, page } = await create({ mode: "dark", data, storage: { "shards.view.today": JSON.stringify({ v: 2, layout: "list", grouping }) } });
    try {
      const first = page.locator('[data-task-row="t-a11y1"]');
      await first.hover();
      await settle(page);
      const group = first.locator("xpath=ancestor::section[1]");
      const header = group.locator(":scope > header");
      const tier = grouping.length === 1 ? "flat" : "sub";
      await expect(header).toHaveAttribute("data-group-tier", tier);
      const geometry = await group.evaluate(section => {
        const divider = section.querySelector(":scope > header").getBoundingClientRect();
        const [first, second] = section.querySelectorAll("[data-task-row]");
        const firstBounds = first.getBoundingClientRect();
        return { belowHeader: firstBounds.top - divider.bottom, betweenRows: second.getBoundingClientRect().top - firstBounds.bottom };
      });
      assert.equal(geometry.belowHeader, tier === "flat" ? 4 : 0);
      assert.equal(geometry.betweenRows, 4, "adjacent task targets have a visible gap");
      const collapse = header.getByRole("button", { name: /^Collapse/ });
      const collapsedName = (await collapse.getAttribute("aria-label")).replace(/^Collapse/, "Expand");
      await collapse.click();
      await expect(first).toHaveCount(0);
      assert.equal(await page.getByRole("button", { name: collapsedName, exact: true }).evaluate(button =>
        button.closest("section").getBoundingClientRect().bottom - button.closest("header").getBoundingClientRect().bottom), 0);
    } finally { await context.close(); }
  });

  for (const width of [1280, 720]) await check(`task hierarchy supports keyboard collapse and parent navigation · ${width}`, async () => {
    const data = structuredClone(fixtures);
    data.me = "codex";
    const parent = { ...data.tasks[0], title: "Review the release plan", owner: "codex" };
    const child = { ...data.tasks[1], title: "Review the release evidence", owner: "codex", parent: parent.id, due: parent.due };
    data.tasks = [parent, child];
    const parentRow = `[data-task-row="${parent.id}"]`;
    const childRow = `[data-task-row="${child.id}"]`;
    const { context, page } = await create({ width, data });
    try {
      const toggle = page.locator(parentRow).getByRole("button", { name: /collapse.*subtask/i });
      await expect(toggle).toHaveAttribute("aria-expanded", "true");
      const parentBox = await page.locator(parentRow).getByRole("checkbox").boundingBox();
      const childBox = await page.locator(childRow).getByRole("checkbox").boundingBox();
      assert.ok(parentBox && childBox && Math.abs(childBox.x - parentBox.x - 24) <= 1, "child checkbox should indent one tree level");
      await page.locator(childRow).screenshot({ path: path.join(output, `nested-subtask-${width}.png`) });
      await toggle.focus();
      await page.keyboard.press("Enter");
      await expect(page.locator(childRow)).toHaveCount(0);
      const expand = page.locator(parentRow).getByRole("button", { name: /expand.*subtask/i });
      await expect(expand).toBeFocused();
      await page.keyboard.press("Space");
      await expect(page.locator(childRow)).toBeVisible();
      // The label excludes the parent, so the child now needs its standalone parent cue.
      await page.goto(`${baseUrl}/#/label/test`);
      const openParent = page.locator(childRow).getByRole("button", { name: `Subtask of ${parent.title}` });
      await expect(openParent).toBeVisible();
      await openParent.focus();
      await page.locator(childRow).screenshot({ path: path.join(output, `standalone-subtask-${width}.png`) });
      await page.keyboard.press("Enter");
      await expect(page).toHaveURL(url => new URLSearchParams(url.hash.split("?")[1]).get("open") === `task:${parent.id}`);
    } finally { await context.close(); }
  });

  for (const width of [1280, 1100]) await check(`resized task views keep scrolled group controls behind the week strip · ${width}`, async () => {
    const data = structuredClone(fixtures);
    data.tasks[0].due = "2001-01-01";
    const narrow = width === 1100;
    const hash = narrow ? `#/upcoming?open=task:${data.tasks[0].id}` : "#/upcoming";
    const storage = narrow ? { "shards.sidebar.width": "360", "shards.detail.width": "640" } : {};
    const { context, page } = await create({ hash, width, data, storage });
    try {
      const chevron = page.getByRole("button", { name: "Collapse Overdue", exact: true });
      const strip = page.locator("div.sticky").filter({ has: page.getByRole("button", { name: "Next week" }) });
      await expect(chevron).toBeVisible();
      const main = page.locator("#main");
      const mainBox = await main.boundingBox();
      if (narrow) assert.ok(mainBox.width < 400, "exercise day navigation in a squeezed main pane");
      const header = await chevron.boundingBox();
      const stripBox = await strip.boundingBox();
      await main.evaluate((el, y) => { el.scrollTop = y; }, header.y + header.height / 2 - mainBox.y - stripBox.height / 2);
      await settle(page);
      const at = await chevron.boundingBox();
      const fullyCovered = await strip.evaluate((el, point) => el.contains(document.elementFromPoint(point.x, point.y)), { x: at.x + at.width / 2, y: at.y + at.height / 2 });
      assert.ok(fullyCovered, "the gutter chevron must not show beside a task heading that has scrolled behind the week strip");
      await strip.screenshot({ path: path.join(output, `upcoming-week-scrolled-${width}.png`) });
      const day = strip.locator("button[data-day]:enabled").last();
      const id = await day.getAttribute("data-day");
      await day.click();
      const group = main.locator(`[id="day-${id}"]`).locator("xpath=ancestor::header");
      await expect.poll(async () => {
        const [s, g] = await Promise.all([strip.boundingBox(), group.boundingBox()]);
        const clearance = g.y - s.y - s.height;
        return clearance >= -1 && clearance <= 32;
      }).toBe(true);
    } finally { await context.close(); }
  });

  await check("resized task views keep label rows and controls within the main pane", async () => {
    const data = structuredClone(fixtures);
    const parent = { ...data.tasks[0], title: "Ship Green Fares part 2" };
    const child = { ...data.tasks[1], title: "Roll out Green Fares and follow up with Lufthansa Group", parent: parent.id, tags: ["BLOCKED", "Human", "MEDIUM", "NEXT"], source: "todoist_readonly", sync_state: "synced", project: null, section: null };
    data.tasks = [parent, child];
    const storage = { "shards.sidebar.width": "360", "shards.detail.width": "640" };
    const { context, page } = await create({ hash: `#/label/MEDIUM?open=task:${parent.id}`, storage, data });
    try {
      const row = page.locator(`#main [data-task-row="${child.id}"]`);
      for (const width of [1280, 1100]) {
        await page.setViewportSize({ width, height: 900 });
        await expect(page.getByRole("complementary", { name: "Details" })).toBeVisible();
        await row.hover(); await settle(page);
        const main = page.locator("#main");
        const header = main.getByRole("heading", { name: "MEDIUM", level: 1 });
        const mainBox = await main.boundingBox();
        for (const el of [...await header.locator("../..").getByRole("button").all(), ...await row.locator('a, button, [role="link"]').all()]) {
          const box = await el.boundingBox();
          if (box) assert.ok(box.x >= mainBox.x - 1 && box.x + box.width <= mainBox.x + mainBox.width + 1, `control should fit the resized pane: ${await el.textContent()}`);
        }
        const title = await row.locator("[data-task-title]").boundingBox();
        const cue = row.getByRole("button", { name: `Subtask of ${parent.title}` });
        const cueBox = await cue.boundingBox();
        assert.ok(title.width >= 125, `keep a readable task title after resizing: ${title.width}px`);
        assert.ok(cueBox.y >= title.y + title.height - 1, "the parent cue belongs below the child title");
        assert.ok(await cue.locator(".truncate").evaluate(el => el.scrollWidth <= el.clientWidth + 1), "the parent name can use the space beneath row actions");
        assert.equal(await main.evaluate(el => el.scrollWidth > el.clientWidth + 1), false, "resizing must not add horizontal scrolling to the task pane");
        await expect(row.getByRole("button", { name: "Set due date" })).toBeVisible();
        await expect(row.getByRole("button", { name: "Priority", exact: true })).toBeHidden();
        await row.screenshot({ path: path.join(output, `resized-label-row-${width}.png`) });
        await row.getByRole("button", { name: "More actions" }).click();
        await expect(page.getByRole("menuitem", { name: "Priority", exact: true })).toBeVisible();
        await page.keyboard.press("Escape");
      }
    } finally { await context.close(); }
  });

  await check("board card keeps the title above its metadata and assignee", async () => {
    const data = structuredClone(fixtures);
    data.me = "codex";
    data.tasks[0] = { ...data.tasks[0], title: "Review the accessibility evidence with the release team", status: "claimed", claimed_by: "alex", tags: ["accessibility", "planning", "release"] };
    const { context, page } = await create({ data, hash: "#/project/n-project1", storage: { "shards.project.n-project1.layout": '"board-section"' } });
    try {
      const card = page.locator('[data-task-row="t-a11y1"]');
      await card.hover();
      const title = await card.locator("[data-task-title]").boundingBox();
      const when = await card.locator("[data-row-when]").boundingBox();
      const who = await card.locator("[data-row-who]").boundingBox();
      assert.ok(title && title.width >= 125, "board title needs a readable column");
      for (const item of [when, who]) assert.ok(item && item.y >= title.y + title.height - 1, "board metadata belongs below the title");
      await expect(card.getByRole("button", { name: "More actions" })).toBeVisible();
    } finally { await context.close(); }
  });

  for (const mode of ["light", "dark"]) for (const width of [1280, 900, 720]) for (const density of ["comfortable", "compact"]) await check(`inline avatar aligns with single-line task · ${mode}/${width}/${density}`, async () => {
    const data = structuredClone(fixtures);
    data.me = "codex";
    data.members = [{ id: "codex", name: "Codex", kind: "human" }, { id: "alex", name: "Alex", kind: "human" }];
    data.tasks = [{ ...data.tasks[0], id: "t-avatar", title: "Review worker avatar alignment", status: "claimed", owner: "codex", claimed_by: "alex", priority: "normal", tags: [], due: null, deadline: null, recur: null, recur_from: null, project: null, section: null }];
    const { context, page } = await create({ width, mode, data, hash: "#/inbox", storage: { "shards.view.inbox": JSON.stringify({ group: "default", sort: "manual", dir: "asc", density, filters: {} }) } });
    try {
      const row = page.locator('[data-task-row="t-avatar"]');
      await row.waitFor(); await row.hover(); await settle(page);
      const geometry = await taskRowGeometry(row);
      assert.equal(geometry.whoCenters.length, 1, "the focused one-line case must name one worker");
      // A timed date is wider than the date column's minimum; it must push the worker, not cover it.
      const longDate = await row.evaluate(element => {
        const when = element.querySelector("[data-row-when]");
        when.textContent = "Tomorrow 5:00 PM";
        return { overlap: element.querySelector("[data-row-who]").getBoundingClientRect().right - when.getBoundingClientRect().left, clipped: when.scrollWidth - when.clientWidth };
      });
      assert.ok(longDate.overlap <= 0 && longDate.clipped <= 0, `a long date must not cover the worker; ${JSON.stringify(longDate)}`);
      if (width > 720) assert.ok(Math.abs(geometry.whoCenters[0] - geometry.firstLineCenter) <= 2, `single-line worker must align with title within 2px; title=${geometry.firstLineCenter}, who=${geometry.whoCenters[0]}`);
      for (const control of geometry.controls) assert.ok(Math.abs((control.rect.top + control.rect.bottom) / 2 - geometry.firstLineCenter) <= 2, `${control.name} must align with the title first line`);
      if (mode === "dark" && width === 1280 && density === "comfortable") await row.screenshot({ path: path.join(output, "row-after-dark.png") });
    } finally { await context.close(); }
  });

  for (const mode of ["light", "dark"]) for (const width of [1280, 720]) await check(`task detail header keeps even control spacing · ${mode}/${width}`, async () => {
    const data = structuredClone(fixtures);
    data.tasks[0].path = "/fixture/tasks/t-a11y1.md";
      const { context, page } = await create({ width, mode, hash: "#/today?open=task:t-a11y1", data, waitBreadcrumb: false });
    try {
      const detail = page.locator("[data-task-detail]");
      await detail.waitFor();
      const geometry = await detail.locator(":scope > div").first().evaluate(header => {
        const box = selector => {
          const rect = header.querySelector(selector).getBoundingClientRect();
          return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
        };
        const crumb = box('button');
        const more = box('button[aria-label="More actions"]');
        const openIn = box('[data-slot="button-group"]');
        const close = box('button[aria-label="Close details"]');
        const shell = header.getBoundingClientRect();
        const center = rect => (rect.top + rect.bottom) / 2;
        return { insetLeft: crumb.left - shell.left, insetRight: shell.right - close.right, more, openIn, close, centers: [center(more), center(openIn), center(close)] };
      });
      assert.ok(Math.abs(geometry.insetLeft - 16) <= 1, `detail header left inset must be 16px; received ${geometry.insetLeft}px`);
      assert.ok(Math.abs(geometry.insetRight - 16) <= 1, `detail header right inset must be 16px; received ${geometry.insetRight}px`);
      for (const center of geometry.centers) assert.ok(Math.abs(center - geometry.centers[0]) <= 1, `detail header controls must share a center; received ${geometry.centers}`);
      const gaps = [geometry.openIn.left - geometry.more.right, geometry.close.left - geometry.openIn.right];
      for (const gap of gaps) assert.ok(Math.abs(gap - 8) <= 1, `detail header control groups must have an 8px gap; received ${gaps}`);
      await page.screenshot({ path: path.join(output, `task-detail-header-${mode}-${width}.png`) });
      if (mode === "dark" && width === 1280) await detail.locator(":scope > div").first().screenshot({ path: path.join(output, "header-after-dark.png") });
    } finally { await context.close(); }
  });

  for (const mode of ["light", "dark"]) for (const width of [1280, 720]) await check(`long Todoist task detail scrolls to the metadata footer · ${mode}/${width}`, async () => {
    const data = structuredClone(fixtures);
    const paragraph = "Review the latest API decisions with the delivery team. Capture sample payloads, describe the test environment, and list the remaining blockers for the next discussion.";
    data.tasks[0] = {
      ...data.tasks[0],
      title: "Build and test the first Duty of Care API slice",
      source: "todoist_readonly",
      sync_state: "synced",
      body: Array(8).fill(paragraph).join("\n\n"),
      path: "/fixture/tasks/t-a11y1.md",
    };
    const { context, page } = await create({ width, mode, hash: "#/today?open=task:t-a11y1", data, waitBreadcrumb: false });
    try {
      await page.setViewportSize({ width, height: 520 });
      const detail = page.locator("[data-task-detail]");
      await expect(detail.getByText("Todoist · read-only", { exact: true })).toBeVisible();
      const scroller = detail.locator("[data-detail-scroll]");
      const down = detail.getByRole("button", { name: "More below ↓" });
      await expect(down).toBeVisible();
      await expect(scroller).toHaveCSS("background-image", "none");
      const close = detail.getByRole("button", { name: "Close details" });
      const headerAtTop = await close.boundingBox();
      const bounds = await scroller.boundingBox();
      assert.ok(headerAtTop && bounds);
      assert.ok((await down.boundingBox()).y >= bounds.y + bounds.height - 1, "the scroll control sits outside the task content");
      await page.screenshot({ path: path.join(output, `todoist-detail-top-${mode}-${width}.png`) });
      await down.click();
      await expect.poll(() => scroller.evaluate(el => Math.abs(el.scrollTop - el.clientHeight))).toBeLessThanOrEqual(1);
      await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
      await page.mouse.wheel(0, 5000);
      const footerGap = () => scroller.evaluate(el =>
        el.getBoundingClientRect().bottom - el.querySelector("footer dd:last-child").getBoundingClientRect().bottom);
      await expect.poll(footerGap).toBeGreaterThanOrEqual(15);
      await expect(down).toHaveCount(0);
      await expect(scroller.locator("footer").getByRole("button", { name: "Copy path" })).toBeInViewport();
      assert.equal((await close.boundingBox()).y, headerAtTop.y, "the detail header stays pinned while scrolling");
      assert.ok(await scroller.evaluate(el => {
        const detail = el.closest("[data-task-detail]");
        const actions = detail.querySelector("[data-task-actions]");
        return Math.abs(el.getBoundingClientRect().bottom - (actions ? actions.getBoundingClientRect().top : detail.getBoundingClientRect().bottom)) <= 1;
      }), "the scroll area fills the detail above its actions");
      await page.screenshot({ path: path.join(output, `todoist-detail-end-${mode}-${width}.png`) });

      await close.focus();
      await page.keyboard.press("Tab");
      await expect(scroller).toBeFocused();
      await expect(scroller).toHaveAccessibleName("Task content");
      await page.keyboard.press("Home");
      await expect.poll(() => scroller.evaluate(el => el.scrollTop)).toBe(0);
      await expect(down).toBeVisible();
      await page.keyboard.press("End");
      await expect.poll(footerGap).toBeGreaterThanOrEqual(15);
      await expect(down).toHaveCount(0);

      await scroller.evaluate(el => { el.scrollTop = el.scrollHeight - el.clientHeight - 80; });
      await down.press("Enter");
      await expect(down).toHaveCount(0);
      await expect(scroller).toBeFocused();
      await page.setViewportSize({ width, height: 2400 });
      await expect.poll(() => scroller.evaluate(el => el.scrollHeight <= el.clientHeight)).toBe(true);
      await expect(down).toHaveCount(0);
      await page.setViewportSize({ width, height: 520 });
      await expect(down).toBeVisible();
    } finally { await context.close(); }
  });

  await check("task detail scroll control follows the description editor height", async () => {
    const data = structuredClone(fixtures);
    data.tasks[0].body = "Short description.";
    const { context, page } = await create({ hash: "#/today?open=task:t-a11y1", data, waitBreadcrumb: false });
    try {
      await page.setViewportSize({ width: 1280, height: 1200 });
      const detail = page.locator("[data-task-detail]");
      const readDescription = detail.getByText("Short description.", { exact: true });
      const scroller = detail.locator("[data-detail-scroll]");
      const down = detail.getByRole("button", { name: "More below ↓" });
      await expect(readDescription).toBeVisible();
      await expect.poll(() => scroller.evaluate(el => el.scrollHeight <= el.clientHeight)).toBe(true);
      await expect(down).toHaveCount(0);
      await readDescription.click();
      const editor = detail.getByRole("textbox", { name: "Task description" });
      await editor.fill(Array(50).fill("An unsaved line in the task description.").join("\n"));
      await expect(down).toBeVisible();
      await editor.press("Escape");
      await expect(readDescription).toBeVisible();
      await expect(down).toHaveCount(0);
    } finally { await context.close(); }
  });

  await check("task detail title reflows as the docked pane narrows", async () => {
    const data = structuredClone(fixtures);
    data.tasks[0].title = "Build and test the first Duty of Care API slice for Michael with the delivery team";
    const { context, page } = await create({ hash: "#/today?open=task:t-a11y1", data, waitBreadcrumb: false });
    try {
      const title = page.getByRole("textbox", { name: "Task title", exact: true });
      await expect(title).toBeVisible();
      const height = await title.evaluate(el => el.clientHeight);
      const resize = page.getByRole("separator", { name: "Resize details" });
      await resize.press("Home");
      await expect(resize).toHaveAttribute("aria-valuenow", "280");
      await expect.poll(() => title.evaluate(el => el.clientHeight)).toBeGreaterThan(height);
      assert.ok(await title.evaluate(el => el.scrollHeight <= el.clientHeight + 1), "the full title fits after its column narrows");
    } finally { await context.close(); }
  });

  for (const mode of ["light", "dark"]) await check(`project shard legibility and heading alignment · ${mode}`, async () => {
    const data = structuredClone(fixtures);
    const names = ["whole", "scar", "split", "flake", "facet", "cluster", "edge", "chip"];
    data.projects = names.map(icon => ({ ...data.project, id: `n-${icon}`, title: `Project ${icon}`, icon }));
    // An empty view carries no count, so the project under test needs a task.
    data.tasks = data.tasks.map((task, index) => (index ? task : { ...task, project: "n-chip" }));
    const savedView = { id: "v-facet", name: "Saved facet", icon: "facet", state: { v: 2, query: "" } };
    const storage = { "shards.views": JSON.stringify({ v: 1, order: [savedView.id], views: [savedView] }) };
    const { context, page } = await create({ mode, data, hash: "#/project/n-chip", storage });
    try {
      for (const name of names) {
        const svg = page.locator(`a[href="#/project/n-${name}"] svg[data-shard="${name}"]`).first();
        await expect(svg).toBeVisible();
        const bounds = await svg.evaluate(el => {
          const box = el.getBBox();
          return { width: box.width, height: box.height };
        });
        assert.ok(Math.max(bounds.width, bounds.height) >= 14, `${name} must span enough of its 24-unit grid at sidebar size`);
      }
      for (const [hash, title, glyph] of [
        ["#/project/n-chip", "Project chip", 'svg[data-shard="chip"]'],
        ["#/label/test", "test", null],
        ["#/view/v-facet", savedView.name, 'svg[data-shard="facet"]'],
      ]) {
        await page.goto(`${baseUrl}/${hash}`);
        const heading = page.locator("#main").getByRole("heading", { name: title, exact: true, level: 1 });
        await expect(heading).toBeVisible();
        const titleBox = await heading.locator(":scope > span").boundingBox();
        if (glyph) {
          const iconBox = await heading.locator(glyph).boundingBox();
          assert.ok(iconBox && iconBox.width === 24 && iconBox.height === 24, "destination icons should occupy a 24px slot beside the title");
          assert.ok(Math.abs(iconBox.y + iconBox.height / 2 - titleBox.y - titleBox.height / 2) <= 1, "destination icon and title must share a center");
        } else {
          await expect(heading.locator("svg")).toHaveCount(0);
          const area = await heading.boundingBox();
          assert.ok(Math.abs(area.x - titleBox.x) <= 1, "label titles align with the content gutter");
        }
        const subtitle = heading.locator("..").getByText(/^\d+ open tasks?$/);
        const count = await subtitle.boundingBox();
        assert.ok(count && Math.abs(count.x - titleBox.x) <= 1, "the count belongs directly below the title text");
        await heading.locator("..").screenshot({ path: path.join(output, `${hash.split("/")[1]}-heading-${mode}.png`) });
      }
    } finally { await context.close(); }
  });

  for (const mode of ["light", "dark"]) for (const width of [1280, 720]) await check(`Library tray clears the account footer · ${mode}/${width}`, async () => {
    const { context, page } = await create({ width, mode });
    try {
      await page.route("**/api/call/host_todoist_status", route => route.fulfill({ json: {
        value: { config: { configured: true }, token: { present: true }, state: "idle" },
      } }));
      await page.reload();
      await page.setViewportSize({ width, height: 520 });
      if (width === 720) {
        await page.getByRole("button", { name: "Toggle Sidebar", exact: true }).click();
        await expect(page.getByRole("dialog", { name: "Sidebar" })).toHaveCSS("opacity", "1");
      }
      const content = page.locator('[data-slot="sidebar-content"]:visible');
      const notes = content.getByRole("link", { name: "Notes", exact: true });
      await expect(notes).toBeAttached();
      const footer = page.locator('[data-slot="sidebar-footer"]:visible');
      await expect(footer.getByRole("button", { name: /Todoist · Not synced yet/ })).toBeVisible();
      await expect(footer).toHaveCSS("border-top-width", "0px");
      const geometry = await content.evaluate(scroller => {
        scroller.scrollTop = scroller.scrollHeight;
        const tray = scroller.querySelector('a[href="#/notes"]').closest('[data-sidebar="group"]');
        const footer = scroller.parentElement.querySelector('[data-slot="sidebar-footer"]');
        const footerBox = footer.getBoundingClientRect();
        return {
          trailingSpace: scroller.getBoundingClientRect().bottom - tray.getBoundingClientRect().bottom,
          footerClearance: innerHeight - footer.lastElementChild.getBoundingClientRect().bottom,
          separatorWidth: footerBox.width,
          sidebarWidth: scroller.getBoundingClientRect().width,
        };
      });
      assert.ok(geometry.trailingSpace >= 7, `Library tray needs bottom padding inside its scroll area, got ${geometry.trailingSpace}px`);
      assert.ok(geometry.footerClearance >= 7, `account footer needs clearance inside the window, got ${geometry.footerClearance}px`);
      assert.ok(Math.abs(geometry.separatorWidth - geometry.sidebarWidth) <= 1, "the footer spans the sidebar");
      await page.screenshot({ path: path.join(output, `library-account-footer-${mode}-${width}.png`) });
    } finally { await context.close(); }
  });

  const noteData = () => {
    const data = structuredClone(fixtures);
    const note = (path, folder, title, tags) => ({ path, folder, title, tags, abs_path: `/fixture/${path}`, id: null, modified: "2026-10-28T09:00:00Z", body: `${title} body` });
    data.notes = [note("projects/alpha/plan.md", "projects/alpha", "Alpha plan", ["work/launch"]), note("projects/beta/notes.md", "projects/beta", "Beta notes", ["work/research"]), note("personal.md", "", "Personal notes", ["personal"])];
    return data;
  };
  for (const mode of ["light", "dark"]) await check(`note reader scroll cue reaches the final content · ${mode}`, async () => {
    const data = noteData();
    data.notes[0].body = Array.from({ length: 60 }, (_, i) => `Paragraph ${i + 1}`).join("\n\n");
    const { context, page } = await create({ mode, data, hash: "#/notes" });
    try {
      await page.getByRole("button", { name: /Alpha plan/ }).click();
      const reader = page.getByRole("article", { name: "Alpha plan" });
      const viewport = reader.locator("[data-detail-scroll]");
      const cue = reader.getByRole("button", { name: /More below ↓/ });
      await expect(cue).toBeVisible();
      await viewport.evaluate(el => { el.scrollTop = el.scrollHeight; });
      await expect(cue).toHaveCount(0);
      await expect(reader.getByText("Paragraph 60", { exact: true })).toBeInViewport();
    } finally { await context.close(); }
  });
  for (const mode of ["light", "dark"]) for (const width of [1280, 900, 720]) await check(`Notes uses keyboard-accessible folder/tag tabs and preserves filters · ${mode}/${width}`, async () => {
    const { context, page } = await create({ width, mode, data: noteData(), hash: "#/notes" });
    try {
      const folders = page.getByRole("tab", { name: "Folders", exact: true });
      const tags = page.getByRole("tab", { name: "Tags", exact: true });
      await expect(folders).toBeVisible(); await expect(tags).toBeVisible();
      await expect(page.getByRole("tabpanel")).toHaveCount(1);
      await expect(folders).toHaveAttribute("aria-selected", "true");
      let panel = page.getByRole("tabpanel");
      await expect(panel.getByRole("tree")).toHaveCount(1);
      await expect(panel.locator('[data-id="f:projects"]')).toContainText("2");
      await panel.locator('[data-id="f:projects"]').click();
      // Selection filters, while Right expands the existing folder keyboard tree.
      await panel.locator('[data-id="f:projects"]').press("ArrowRight");
      await expect(panel.locator('[data-id="f:projects/alpha"]')).toBeVisible();
      await expect(panel.locator('[data-id="f:projects/alpha"]')).toContainText("1");
      await panel.locator('[data-id="f:projects/alpha"]').click();
      await expect(page.getByRole("button", { name: /Alpha plan/ })).toBeVisible();
      await expect(page.getByRole("button", { name: /Beta notes/ })).toHaveCount(0);
      await folders.focus(); await page.keyboard.press("ArrowRight");
      await expect(tags).toHaveAttribute("aria-selected", "true");
      await expect(page.getByRole("tabpanel")).toHaveCount(1);
      panel = page.getByRole("tabpanel");
      await expect(panel.locator('[data-id="f:projects"]')).toHaveCount(0);
      await expect(panel.locator('[data-id="t:work"]')).toContainText("2");
      await panel.locator('[data-id="t:work"]').press("ArrowRight");
      await expect(panel.locator('[data-id="t:work/launch"]')).toBeVisible();
      await expect(panel.locator('[data-id="t:work/launch"]')).toContainText("1");
      await panel.locator('[data-id="t:work/launch"]').click();
      await expect(page.getByRole("button", { name: /Alpha plan/ })).toBeVisible();
      await expect(page.getByRole("button", { name: /Personal notes/ })).toHaveCount(0);
      await page.screenshot({ path: path.join(output, `notes-tags-${mode}-${width}.png`) });
      await page.reload(); await page.getByRole("tab", { name: "Tags", exact: true }).waitFor();
      await expect(page.getByRole("tab", { name: "Tags", exact: true })).toHaveAttribute("aria-selected", "true");
      await expect(page.getByRole("button", { name: /Alpha plan/ })).toBeVisible();
      await expect(page.getByRole("button", { name: /Beta notes/ })).toHaveCount(0);
      await page.getByRole("tab", { name: "Folders", exact: true }).click();
      await expect(page.getByRole("tabpanel").locator('[data-id="f:projects/alpha"]')).toHaveAttribute("aria-selected", "true");
      await page.screenshot({ path: path.join(output, `notes-folders-${mode}-${width}.png`) });
    } finally { await context.close(); }
  });
  for (const mode of ["light", "dark"]) await check(`Crew agent tiles are graphite and keep their glyph across reloads · ${mode}`, async () => {
    const data = structuredClone(fixtures);
    const ids = ["product-ops-agent", "product-analytics-agent"];
    data.members = ids.map(id => ({ id, name: id, kind: "agent" }));
    const { context, page } = await create({ mode, data, hash: "#/agents" });
    try {
      const tiles = ids.map(id => page.getByRole("img", { name: id + " (agent)", exact: true }).last());
      const readGlyphs = () => Promise.all(tiles.map(tile =>
        tile.locator("svg").evaluate(svg => [getComputedStyle(svg).stroke, svg.querySelector("path").getAttribute("d")])));
      const glyphs = await readGlyphs();
      assert.equal(glyphs[0][0], glyphs[1][0], "agents without a configured colour share the graphite glyph");
      await page.reload();
      assert.deepEqual(await readGlyphs(), glyphs, "identity glyphs should survive reload");
      await page.screenshot({ path: path.join(output, `crew-shards-${mode}.png`) });
    } finally { await context.close(); }
  });
  console.log(`Flint visual regressions: ${passed} passed; ${failures.length} failed`);
  if (failures.length) throw new AggregateError(failures.map(item => item.error), "Flint visual regressions failed");
}
