import assert from "node:assert/strict";
import path from "node:path";
import { expect } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

const waitForLayout = page => page.evaluate(async () => {
  await document.fonts.ready;
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
});
const routeTo = async (page, hash) => {
  await page.evaluate(hash => { location.hash = hash; }, hash);
  await waitForLayout(page);
};
const modifier = page => page.evaluate(() => /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent) ? "Meta" : "Control");
const emitVaultChange = (page, space) => page.evaluate(space => {
  for (const source of window.__flintEventSources) if (source.readyState === 1) source.dispatchEvent(new MessageEvent("vault-changed", { data: JSON.stringify({ spaces: [space], paths: [], at: new Date().toISOString() }) }));
}, space);

/** Tests the assembled React consumers, including cmdk sorting and Base UI wrapper changes. */
export async function runFlintRegressions({ browser, baseUrl, fixtures, installFixtures, screenshotDir }) {
  const readTools = new Set(fixtures.discovery.read_only);
  const writes = calls => calls.filter(({ tool }) => !readTools.has(tool));
  const failures = [];
  let checks = 0;
  const check = async (name, run) => {
    if (process.env.FLINT_CHECK_FILTER && !name.includes(process.env.FLINT_CHECK_FILTER)) return;
    try { await run(); checks++; console.log(`Flint PASS: ${name}`); }
    catch (error) { failures.push({ name, error }); console.error(`Flint FAIL: ${name}\n${error.stack ?? error}`); }
  };
  const create = async ({ width = 1280, storage = {}, data = structuredClone(fixtures), hash = "#/today", platform, nativeToolbar = false, reducedMotion = "reduce" } = {}) => {
    const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: "light", reducedMotion });
    const page = await context.newPage();
    if (platform) await page.addInitScript(platform => Object.defineProperty(navigator, "platform", { value: platform }), platform);
    page.setDefaultTimeout(10_000);
    const calls = [];
    await page.addInitScript(values => { for (const [key, value] of Object.entries(values)) localStorage.setItem(key, value); }, { "shards-theme": "light", ...storage });
    await page.addInitScript(() => {
      window.__flintEventSources = [];
      window.EventSource = class extends EventTarget {
        static OPEN = 1;
        static CLOSED = 2;
        readyState = 1;
        constructor() {
          super();
          window.__flintEventSources.push(this);
          queueMicrotask(() => this.dispatchEvent(new Event("open")));
        }
        close() { this.readyState = 2; }
      };
    });
    await installFixtures(page, { data, calls });
    if (nativeToolbar) await page.route(`${baseUrl}/`, async route => {
      const response = await route.fetch();
      const html = (await response.text()).replace("<html", '<html data-macos-titlebar="overlay"');
      await route.fulfill({ response, body: html });
    });
    await page.goto(`${baseUrl}/${hash}`);
    await page.getByRole("navigation", { name: "Breadcrumb" }).waitFor();
    await waitForLayout(page);
    return { context, page, calls, data };
  };
  for (const reducedMotion of ["no-preference", "reduce"]) await check(`overlay motion and focus return · ${reducedMotion}`, async () => {
    const { context, page } = await create({ reducedMotion });
    try {
      const sample = async (selector, action) => {
        await page.evaluate(selector => {
          const frames = [];
          const read = () => {
            const element = document.querySelector(selector);
            if (!element) return;
            const { display, opacity, transform, translate, scale, rotate } = getComputedStyle(element);
            if (display !== "none") frames.push({ opacity, transform, translate, scale, rotate });
          };
          const observer = new MutationObserver(read);
          observer.observe(document.body, { childList: true, subtree: true });
          let request;
          const tick = () => {
            read();
            request = requestAnimationFrame(tick);
          };
          tick();
          window.__stopOverlaySamples = () => {
            observer.disconnect();
            cancelAnimationFrame(request);
            return frames;
          };
        }, selector);
        await action();
        return page.evaluate(() => window.__stopOverlaySamples());
      };
      const assertMotion = (frames, name, phase) => {
        assert.ok(frames.length > 0, `sampled the ${name} during ${phase}`);
        const distinctFrames = [...new Set(frames.map(frame => JSON.stringify(frame)))];
        assert.equal(distinctFrames.length > 1, reducedMotion === "no-preference",
          `${name} ${phase} follows ${reducedMotion} (frames: ${distinctFrames.slice(0, 3).join(", ")})`);
      };

      for (const { trigger, popup, slot, name, focused } of [
        {
          trigger: page.getByRole("button", { name: "Search", exact: true }),
          popup: page.getByRole("dialog", { name: "Command menu" }),
          slot: "dialog-content", name: "command dialog", focused: "combobox",
        },
        {
          trigger: page.locator('[data-task-row="t-a11y1"]').getByRole("button", { name: "More actions" }),
          popup: page.getByRole("menu"),
          slot: "dropdown-menu-content", name: "task menu",
        },
      ]) {
        const selector = `[data-slot="${slot}"]`;
        await trigger.focus();
        const opened = await sample(selector, async () => {
          await trigger.press("Enter");
          await expect(popup).toBeVisible();
          await expect.poll(() => popup.evaluate(element => element.contains(document.activeElement))).toBe(true);
          if (focused) await expect(popup.getByRole(focused)).toBeFocused();
          await expect(popup).toHaveCSS("opacity", "1");
          await waitForLayout(page);
        });
        assertMotion(opened, name, "entry");
        const closed = await sample(selector, async () => {
          await page.keyboard.press("Escape");
          await expect(page.locator(selector)).toHaveCount(0);
          await expect(trigger).toBeFocused();
        });
        assertMotion(closed, name, "exit");
        if (reducedMotion === "no-preference") {
          await trigger.press("Enter");
          await expect.poll(() => popup.evaluate(element => element.contains(document.activeElement))).toBe(true);
          await page.keyboard.press("Escape");
          await trigger.press("Enter");
          await expect(popup).toBeVisible();
          await expect.poll(() => popup.evaluate(element => element.contains(document.activeElement))).toBe(true);
          await expect(popup).toHaveCSS("opacity", "1");
          await expect(page.locator(selector)).toHaveCount(1);
          await page.keyboard.press("Escape");
          await expect(page.locator(selector)).toHaveCount(0);
          await expect(trigger).toBeFocused();
        }
      }
    } finally { await context.close(); }
  });
  await check("sidebar disclosure motion removes exiting links from keyboard focus", async () => {
    const { context, page } = await create({ reducedMotion: "no-preference" });
    try {
      const trigger = page.getByRole("button", { name: "Projects", exact: true });
      await expect(trigger).toHaveAttribute("aria-expanded", "true");
      const state = await trigger.evaluate(async button => {
        const panel = document.getElementById(button.getAttribute("aria-controls"));
        const link = panel?.querySelector("a");
        if (!link) throw new Error("Expected an open Projects panel with a link");
        button.focus();
        button.click();
        await new Promise(resolve => requestAnimationFrame(resolve));
        link.focus();
        return {
          stillExiting: panel.isConnected,
          inert: panel.inert,
          triggerHasFocus: document.activeElement === button,
        };
      });
      assert.deepEqual(state, { stillExiting: true, inert: true, triggerHasFocus: true });
    } finally { await context.close(); }
  });
  await check("macOS window toolbar opens Search and Quick Add above responsive sheets", async () => {
    const { context, page, calls } = await create({ hash: "#/scratch", width: 1024, platform: "MacIntel", nativeToolbar: true });
    try {
      const strip = page.locator('header[aria-label="Window toolbar"]');
      const trigger = strip.getByRole("button", { name: "Toggle Sidebar" });
      const search = strip.getByRole("button", { name: "Search", exact: true });
      const add = strip.getByRole("button", { name: "Add task" });
      await expect(strip).toHaveAttribute("data-tauri-drag-region", "");
      assert.equal((await strip.boundingBox()).height, 48);
      await expect.poll(() => strip.evaluate(el => document.elementFromPoint(innerWidth / 2, 20) === el)).toBe(true);
      await expect(page.getByRole("button", { name: "Add task", exact: true })).toHaveCount(1);
      await expect(page.getByRole("button", { name: "Search", exact: true })).toHaveCount(1);
      await search.click();
      const palette = page.getByRole("dialog", { name: "Command menu" });
      await expect(palette.getByRole("combobox")).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(search).toBeFocused();
      await add.click();
      const composer = page.getByRole("dialog", { name: "Quick add task" });
      await expect(composer).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(composer).toHaveCount(0);
      await expect(add).toBeFocused();
      assert.deepEqual(writes(calls), []);
      await trigger.click();
      await expect(page.locator("[data-slot=sidebar-inner]")).not.toBeInViewport();
      for (const width of [1024, 760]) {
        await page.setViewportSize({ width, height: 520 });
        // Panels keep the 8px gutter from 768px up and run edge to edge below it. Poll: the
        // resize settles a moment after the viewport changes.
        const inset = page.locator("[data-slot=sidebar-inset]");
        await expect.poll(async () => (await inset.boundingBox()).x).toBe(width >= 768 ? 8 : 0);
        const frame = await inset.boundingBox();
        const button = await trigger.boundingBox();
        assert.equal(frame.y, 48);
        assert.ok(button.y >= 0 && button.y + button.height <= 48 && button.x >= 76, "the toggle stays to the right of the window controls");
      }
      await trigger.click();
      const drawer = page.getByRole("dialog", { name: "Sidebar" });
      await expect(drawer).toBeVisible();
      const atWindowEdges = async el => {
        await expect.poll(async () => {
          const box = await el.boundingBox();
          return [box.y, box.y + box.height];
        }).toEqual([48, 520]);
      };
      await atWindowEdges(drawer);
      await page.keyboard.press(`${await modifier(page)}+b`);
      await expect(drawer).toHaveCount(0);
      await routeTo(page, "#/today?open=task:t-a11y1");
      const details = page.getByRole("dialog", { name: "Details" });
      await expect(details).toBeVisible();
      await atWindowEdges(details);
      await details.getByRole("button", { name: "Close details" }).click();
      await expect(details).toHaveCount(0);
    } finally { await context.close(); }
  });

  const taskData = () => {
    const data = structuredClone(fixtures);
    data.me = "lennard";
    data.members = [{ id: "lennard", name: "Lennard", kind: "human" }, { id: "claude-code", name: "Claude Code", kind: "agent" }, { id: "ops-agent", name: "Operations", kind: "agent" }];
    data.tasks = data.tasks.map((task, index) => ({ ...task, owner: "lennard", claimed_by: null, status: "open", title: index ? "Handbook review" : "Review accessibility evidence", body: "A description kept on disk.\n\n## Comments\n\n2026-10-19T09:00:00Z — lennard\n\nExisting comment." }));
    return data;
  };

  await check("native toolbar preserves navigation, keyboard dialogs and Focus", async () => {
    const { context, page, calls } = await create({ nativeToolbar: true, platform: "MacIntel", data: taskData() });
    let finishLoading;
    const loadGate = new Promise(resolve => { finishLoading = resolve; });
    try {
      const toolbar = page.locator('header[aria-label="Window toolbar"]');
      const search = toolbar.getByRole("button", { name: "Search", exact: true });
      // Hold the lazy Search view until after Escape returns focus to the toolbar.
      // Loading a route must not steal focus from an interaction that happened afterward.
      await page.route("**/assets/SearchView-*.js", async route => {
        await loadGate;
        await route.continue();
      });
      const requested = page.waitForRequest("**/assets/SearchView-*.js");
      await page.getByRole("link", { name: /^Search/ }).click();
      await requested;
      await expect(page.getByRole("navigation", { name: "Breadcrumb" })).toContainText("Search");
      await search.press("Enter");
      const palette = page.getByRole("dialog", { name: "Command menu" });
      await expect(palette.getByRole("combobox")).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(search).toBeFocused();
      finishLoading();
      await expect(page.getByRole("textbox", { name: "Search", exact: true })).toBeVisible();
      await expect(search).toBeFocused();
      await toolbar.getByRole("button", { name: "Add task" }).press("Enter");
      const composer = page.getByRole("dialog", { name: "Quick add task" });
      await expect(composer.getByRole("combobox", { name: "Task name" })).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(composer).toHaveCount(0);
      await routeTo(page, "#/today");
      // An ordinary visit still moves focus into the mounted Search view.
      await page.getByRole("link", { name: /^Search/ }).click();
      await expect(page.getByRole("textbox", { name: "Search", exact: true })).toBeFocused();
      await routeTo(page, "#/today");
      await page.getByRole("button", { name: /^Focus/ }).click();
      await expect(toolbar.getByRole("button")).toHaveCount(0);
      await page.keyboard.press("Meta+k");
      await expect(palette.getByRole("combobox")).toBeFocused();
      await page.keyboard.press("Escape");
      await page.getByRole("button", { name: /^Leave focus/ }).click();
      await expect(toolbar.getByRole("button", { name: "Toggle Sidebar" })).toHaveAttribute("aria-expanded", "true");
      assert.deepEqual(writes(calls), []);
    } finally { finishLoading(); await context.close(); }
  });

  for (const nativeToolbar of [false, true]) for (const mode of ["light", "dark"]) await check(`panels on one frame · ${nativeToolbar ? "native" : "browser"}/${mode}`, async () => {
    const { context, page } = await create({ data: taskData(), nativeToolbar, storage: { "shards-theme": mode }, hash: "#/today?open=task:t-a11y1" });
    try {
      const nav = page.locator("[data-slot=sidebar-inner]");
      const navContainer = page.locator("[data-slot=sidebar-container]");
      const center = page.locator("[data-panel]");
      const details = page.locator("aside[aria-label=Details]");
      const header = page.locator("header:has(nav)");
      const brand = nav.getByText("shards", { exact: true });
      const surface = locator => locator.evaluate(el => {
        const { top, bottom, left, right } = el.getBoundingClientRect();
        const style = getComputedStyle(el);
        return { top, bottom, left, right, radius: style.borderTopLeftRadius, color: style.backgroundColor, shadow: style.boxShadow };
      });
      const borders = () => nav.evaluate(inner => [inner.parentElement, inner].flatMap(el => {
        const style = getComputedStyle(el);
        return [style.borderTopWidth, style.borderRightWidth, style.borderBottomWidth, style.borderLeftWidth];
      }));
      const centerY = async locator => {
        const box = await locator.boundingBox();
        return box.y + box.height / 2;
      };
      await expect(details.getByRole("button", { name: "Close details" })).toBeVisible();
      await expect(page.locator("#main [data-task-row]").first()).toBeVisible();
      for (const viewport of [{ width: 1280, height: 900 }, { width: 1100, height: 520 }]) {
        await page.setViewportSize(viewport);
        await waitForLayout(page);
        const [outer, left, main, right, frame] = await Promise.all([navContainer, nav, center, details, page.locator("[data-slot=sidebar-wrapper]")].map(surface));
        for (const side of [outer, left]) {
          assert.equal(side.top, nativeToolbar ? 48 : 0);
          assert.equal(side.bottom, viewport.height);
          assert.equal(side.left, 0);
          assert.equal(side.radius, "0px");
          assert.equal(side.shadow, "none");
        }
        assert.ok((await borders()).every(width => width === "0px"), "the sidebar sits on the frame with no divider");
        assert.equal(left.color, frame.color);
        for (const panel of [main, right]) {
          assert.equal(panel.top, 48, "panels start under the 48px toolbar");
          assert.equal(viewport.height - panel.bottom, 8);
          assert.equal(panel.radius, "20px");
          assert.notEqual(panel.color, frame.color);
        }
        assert.equal(main.left, outer.right + 8);
        assert.equal(right.left, main.right + 8);
        assert.equal(viewport.width - right.right, 8);
        // In the browser the toolbar row is the header; on macOS the header is the panel's first row.
        const headerCenter = await centerY(header);
        assert.ok(Math.abs(headerCenter - (nativeToolbar ? 72 : 24)) <= 1, `main header keeps its vertical position, got ${headerCenter}`);
        if (screenshotDir) await page.screenshot({ path: path.join(screenshotDir, `docked-panels-${nativeToolbar ? "native-" : ""}${mode}-${viewport.width}.png`) });
      }
      await details.getByRole("button", { name: "Close details" }).click();
      await expect(details).toHaveCSS("width", "0px");
      const toggle = nativeToolbar
        ? page.getByRole("button", { name: "Toggle Sidebar", exact: true })
        : header.locator("[data-sidebar=trigger]");
      await toggle.click();
      await expect(nav).not.toBeInViewport();
      await expect.poll(async () => (await surface(navContainer)).right).toBeLessThanOrEqual(0);
      assert.equal((await surface(center)).left, 8, "collapse removes the sidebar from the viewport");
      await toggle.click();
      await expect(nav).toBeInViewport();
    } finally { await context.close(); }
  });

  // Notes and Memories draw their own panels, so their title row belongs on the frame.
  for (const [route, action] of [["notes", null], ["memories", "Add memory"]]) await check(`overlay layout keeps the ${route} title row on the frame above its panels`, async () => {
    const { context, page } = await create({ data: taskData(), nativeToolbar: true, platform: "MacIntel", hash: "#/today" });
    try {
      for (const [width, sidebar] of [[900, "open"], [1280, "open"], [1900, "open"], [1280, "collapsed"]]) {
        await page.setViewportSize({ width, height: 900 });
        if (sidebar === "collapsed") await page.locator('header[aria-label="Window toolbar"]').getByRole("button", { name: "Toggle Sidebar" }).click();
        await routeTo(page, `#/${route}`);
        const title = page.getByRole("heading", { level: 1, name: route === "notes" ? "Notes" : "Memories", exact: true });
        await expect(title).toBeVisible();
        if (action) await expect(page.getByRole("button", { name: action })).toBeVisible();
        // The view is lazy: with no panel on screen the gap below would be Infinity and pass.
        await expect(page.locator("#main .bg-card").first()).toBeVisible();
        const layout = await title.evaluate(el => {
          const header = el.closest("header");
          const panels = [...document.querySelectorAll("#main .bg-card")];
          return {
            boxed: !!header.closest("[data-panel]"),
            drag: header.getAttribute("data-tauri-drag-region"),
            top: header.getBoundingClientRect().top,
            gap: Math.min(...panels.map(panel => panel.getBoundingClientRect().top)) - header.getBoundingClientRect().bottom,
          };
        });
        assert.deepEqual({ boxed: layout.boxed, drag: layout.drag }, { boxed: false, drag: "deep" }, `${width} ${sidebar}`);
        assert.ok(layout.top >= 48, "the title row stays below the window buttons");
        assert.ok(layout.gap >= 0, `panels start below the title row at ${width} ${sidebar}, got ${layout.gap}`);
      }
      await routeTo(page, "#/today");
      assert.equal(await page.locator("[data-panel] header nav[aria-label=Breadcrumb]").count(), 1, "other routes keep the title row in their panel");
    } finally { await context.close(); }
  });

  await check("overlay layout shows the whole scratchpad title beside the list", async () => {
    const data = taskData();
    data.scratch = [{ type: "scratch", agent: "claude-code", name: "current-session", created: "2026-10-18T09:00:00Z", updated: new Date().toISOString(), body: "Scratch base" }];
    const { context, page } = await create({ data, nativeToolbar: true, platform: "MacIntel", hash: "#/scratch/claude-code/current-session" });
    try {
      for (const width of [900, 1280, 1900]) {
        await page.setViewportSize({ width, height: 900 });
        await waitForLayout(page);
        const title = page.getByTestId("scratch-title");
        await expect(title).toBeVisible();
        await expect.poll(() => title.evaluate(el => el.scrollWidth - el.clientWidth), { message: `title is clipped at ${width}` }).toBeLessThanOrEqual(0);
        await expect(page.getByRole("radio", { name: "Rendered" })).toBeVisible();
        await expect(page.getByRole("button", { name: "Close", exact: true })).toBeVisible();
        // The Live badge belongs to the title, on one line or two.
        const badge = await page.locator("aside").getByText("Live", { exact: true }).boundingBox();
        const name = await title.boundingBox();
        const aside = await page.locator("aside").filter({ has: title }).boundingBox();
        if (badge.y < name.y + name.height) {
          const gap = badge.x - (name.x + name.width);
          assert.ok(gap >= 0 && gap <= 24, `the Live badge follows the title at ${width}, gap ${gap}`);
        } else assert.ok(badge.x - aside.x <= 24, `a wrapped Live badge starts the line under the title at ${width}`);
      }
    } finally { await context.close(); }
  });

  await check("sidebar selection leaves no pill on a route without a row", async () => {
    const { context, page } = await create({ hash: "#/notes" });
    try {
      const pill = page.locator("[data-slot=sidebar-content] [data-slot=motion-highlight]");
      await expect(pill).toHaveCount(1);
      // Settings is a footer button and a project has its own row mark: neither is under the pill.
      for (const hash of ["#/settings", "#/project/n-project1"]) {
        await routeTo(page, "#/notes");
        await expect(pill).toHaveCount(1);
        await routeTo(page, hash);
        await expect(pill).toHaveCount(0);
      }
    } finally { await context.close(); }
  });

  await check("macOS toolbar controls remain reachable while panes resize", async () => {
    const data = taskData();
    data.tasks[0].path = "/fixture/tasks/t-a11y1.md";
    data.project.title = "An unusually long project title shared between the project page and task detail";
    const { context, page } = await create({ data, width: 1100, nativeToolbar: true, hash: "#/today?open=task:t-a11y1" });
    try {
      const nav = page.getByRole("separator", { name: "Resize navigation" });
      const detail = page.getByRole("separator", { name: "Resize details" });
      const panel = page.locator("aside [data-task-detail]");
      await panel.getByRole("button", { name: "More open options" }).waitFor();
      const search = page.locator('header[aria-label="Window toolbar"]').getByRole("button", { name: "Search", exact: true });
      const add = page.locator('header button[aria-label="Add task"]');
      const bounds = locator => locator.evaluate(el => {
        const r = el.getBoundingClientRect();
        const cy = r.y + r.height / 2;
        return { left: r.left, right: r.right, cy, hit: el.contains(document.elementFromPoint(r.x + r.width / 2, cy)) };
      });
      const integrated = await page.locator("[data-slot=sidebar-container]").boundingBox();
      const card = await page.locator("aside[aria-label=Details]").boundingBox();
      assert.deepEqual([integrated.x, integrated.y, integrated.y + integrated.height], [0, 48, 900]);
      assert.deepEqual([card.y, card.y + card.height], [48, 892]);
      for (const limit of ["Home", "End"]) {
        await nav.press(limit);
        await detail.press(limit);
        await waitForLayout(page);
        const searchBox = await bounds(search);
        const globalAdd = await bounds(add);
        assert.ok(searchBox.hit && globalAdd.hit && searchBox.right < globalAdd.left);
        assert.ok(Math.abs(searchBox.cy - 24) <= 1 && Math.abs(globalAdd.cy - 24) <= 1);
        const main = await page.locator("header:has(nav)").boundingBox();
        let lastRight = main.x + main.width;
        for (const button of await panel.locator(":scope > div:first-child button").all()) {
          const action = await bounds(button);
          assert.ok(action.hit && action.left >= lastRight, "docked details controls are individually reachable");
          assert.ok(Math.abs(main.y + main.height / 2 - action.cy) <= 1, "main and detail titlebar actions share a center");
          lastRight = action.right;
        }
      }
      await routeTo(page, "#/scratch");
      await page.setViewportSize({ width: 768, height: 520 });
      await nav.press("Home");
      await waitForLayout(page);
      assert.ok((await bounds(search)).hit);
    } finally { await context.close(); }
  });

  await check("docked panes resize independently and remember widths", async () => {
    const { context, page, calls } = await create({ hash: "#/today?open=task:t-a11y1" });
    try {
      const nav = page.getByRole("separator", { name: "Resize navigation" });
      const detail = page.getByRole("separator", { name: "Resize details" });
      const title = page.getByRole("textbox", { name: "Task title", exact: true });
      await expect(nav).toHaveAttribute("aria-valuenow", "224");
      await expect(detail).toHaveAttribute("aria-valuenow", "372");
      await page.emulateMedia({ reducedMotion: "no-preference" });
      await nav.press("ArrowRight");
      await expect(nav).toHaveAttribute("aria-valuenow", "240");
      assert.equal(Math.round((await page.locator("[data-slot=sidebar-container]").boundingBox()).width), 240, "keyboard resize updates the hit target immediately");
      const dragHandle = async (control, delta) => {
        const handle = await control.boundingBox();
        const x = handle.x + handle.width / 2;
        const y = handle.y + 80;
        await page.mouse.move(x, y);
        await page.mouse.down();
        await page.mouse.move(x + delta, y);
        await page.mouse.up();
      };
      await dragHandle(nav, 40);
      await expect(nav).toHaveAttribute("aria-valuenow", "280");
      const initialTitle = await title.inputValue();
      await title.fill("An unsaved title");
      await title.evaluate(el => el.setSelectionRange(3, 10));
      await dragHandle(detail, -64);
      await expect(detail).toHaveAttribute("aria-valuenow", "436");
      await expect(title).toBeFocused();
      await expect(title).toHaveValue("An unsaved title");
      assert.deepEqual(await title.evaluate(el => [el.selectionStart, el.selectionEnd]), [3, 10]);
      await title.fill(initialTitle);
      const width = async selector => Math.round((await page.locator(selector).boundingBox()).width);
      assert.equal(await width("[data-slot=sidebar-container]"), 280);
      assert.equal(await width("aside[data-detail-root]"), 436);
      await page.reload();
      await expect(nav).toHaveAttribute("aria-valuenow", "280");
      await expect(detail).toHaveAttribute("aria-valuenow", "436");
      const toggle = page.locator("header [data-sidebar=trigger]");
      await toggle.click();
      await expect(nav).toHaveCount(0);
      await toggle.click();
      await expect(nav).toHaveAttribute("aria-valuenow", "280");
      await page.setViewportSize({ width: 760, height: 900 });
      await expect(detail).toHaveCount(0);
      await expect(nav).toHaveCount(0);
      await page.setViewportSize({ width: 1280, height: 900 });
      await expect(detail).toHaveAttribute("aria-valuenow", "436");
      await detail.press("Home");
      assert.equal(await detail.getAttribute("aria-valuenow"), await detail.getAttribute("aria-valuemin"));
      await nav.press("End");
      assert.equal(await nav.getAttribute("aria-valuenow"), await nav.getAttribute("aria-valuemax"));
      assert.deepEqual(writes(calls), []);
    } finally { await context.close(); }
  });

  await check("Today label selections narrow rows, counts and rescheduling in both scopes", async () => {
    const data = taskData();
    data.tasks[0].tags = ["DEEP"];
    data.tasks[1].owner = "ops-agent";
    const { context, page, calls } = await create({ data });
    try {
      const filter = page.getByRole("button", { name: "Filter tasks" });
      const menu = page.locator("[data-filter-menu]");
      const matches = page.locator("[data-query-count]");
      const rows = page.locator("[data-task-row]");
      for (const scope of ["Mine", "Everyone"]) {
        await page.getByText(scope, { exact: true }).click();
        await filter.click();
        await menu.getByText("@DEEP", { exact: true }).click();
        await expect(menu.getByRole("checkbox", { name: "@DEEP" })).toBeChecked();
        await page.keyboard.press("Escape");
        await expect(matches).toHaveText("1 of 2 tasks match");
        await expect(rows).toHaveCount(1);
        await expect(rows).toHaveAttribute("data-task-row", "t-a11y1");
        await page.getByRole("button", { name: "Reschedule" }).click();
        await expect(page.getByText("Move 1 overdue to…")).toBeVisible();
        await page.keyboard.press("Escape");
        await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("shards.view.today")).query)).toBe("@DEEP");
        await routeTo(page, "#/inbox");
        await routeTo(page, "#/today");
        await expect(matches).toHaveText("1 of 2 tasks match");
        await page.getByRole("button", { name: "Query", exact: true }).click();
        await expect(page.getByRole("combobox", { name: "Filter query" })).toHaveValue("@DEEP");
        await page.getByRole("button", { name: "Chips", exact: true }).click();
        await page.getByRole("button", { name: "Remove filter Label: DEEP" }).click();
        await expect(matches).toHaveCount(0);
        await filter.click();
        await menu.getByText("@DEEP", { exact: true }).click();
        await menu.getByRole("button", { name: "Clear filters" }).click();
        await expect(menu.getByRole("checkbox", { name: "@DEEP" })).not.toBeChecked();
        await page.keyboard.press("Escape");
      }
      await expect(rows).toHaveCount(2);
      assert.deepEqual(writes(calls), []);
    } finally { await context.close(); }
  });

  await check("all Filter options are reachable in a short window with both panes widened", async () => {
    const { context, page } = await create({ data: taskData(), width: 1100, hash: "#/today?open=task:t-a11y1" });
    try {
      await page.setViewportSize({ width: 1100, height: 520 });
      for (const name of ["Resize navigation", "Resize details"]) {
        await page.getByRole("separator", { name }).press("End");
      }
      await page.getByRole("button", { name: "Filter tasks" }).click();
      const menu = page.locator("[data-filter-menu]");
      await expect(menu).toBeVisible();
      // Motion scales the mounted popup in while Radix measures and places it.
      await expect(menu).toHaveCSS("opacity", "1");
      await expect(async () => {
        const box = await menu.boundingBox();
        assert.ok(box && box.y >= 0 && box.y + box.height <= 521, `Filter must fit in the viewport: ${JSON.stringify(box)}`);
      }).toPass({ timeout: 5_000 });
      const blocked = menu.getByRole("checkbox", { name: "Blocked", exact: true });
      await blocked.click();
      await expect(blocked).toBeChecked();
    } finally { await context.close(); }
  });

  await check("View settings and global Search stay reachable across pane states", async () => {
    const { context, page } = await create({ data: taskData(), width: 1100, hash: "#/project/n-project1" });
    try {
      const view = page.getByRole("button", { name: "View options" });
      await expect(page.locator("[data-layout-toggle]")).toHaveCount(1);
      await page.getByLabel("Board", { exact: true }).click();
      await view.click();
      const grouping = page.getByRole("combobox", { name: "Group by level 1" });
      await grouping.press("Enter");
      await expect(page.getByRole("listbox")).toBeVisible();
      await page.keyboard.type("Status");
      await page.keyboard.press("Enter");
      const selectedLabel = grouping.locator('[data-slot="select-value"]:not([aria-hidden="true"])');
      await expect(selectedLabel).toHaveText("Status");
      const activeAnimations = await grouping.evaluate(trigger => trigger.getAnimations({ subtree: true })
        .filter(animation => Number(animation.effect?.getTiming().duration) > 1).length);
      assert.equal(activeAnimations, 0, "the selected value stays still under reduced motion");
      await expect(grouping).toHaveText("Status");
      await expect(grouping).toBeFocused();
      await page.keyboard.press("Escape");
      await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("shards.view.project:n-project1")).grouping)).toEqual(["status"]);
      const mod = await modifier(page);
      for (const collapsed of [false, true]) {
        if (collapsed) {
          await page.locator("header [data-sidebar=trigger]").click();
          await page.setViewportSize({ width: 1100, height: 420 });
        }
        for (const detail of [false, true]) {
          await routeTo(page, detail ? "#/today?open=task:t-a11y1" : "#/today");
          const search = page.getByRole("button", { name: "Search", exact: true });
          await expect(search).toHaveCount(1);
          await expect(search).toBeVisible();
          if (detail || collapsed) await page.keyboard.press(`${mod}+k`);
          else await search.click();
          const palette = page.getByRole("dialog", { name: "Command menu" });
          await expect(palette.getByRole("combobox")).toBeFocused();
          const box = await palette.boundingBox();
          const viewport = page.viewportSize();
          assert.ok(Math.abs(box.x + box.width / 2 - viewport.width / 2) <= 2, "palette centers in window");
          assert.ok(box.y >= 8 && box.y <= viewport.height * 0.2, "palette opens near top of window");
          const footer = await palette.getByText("close", { exact: false }).last().boundingBox();
          assert.ok(footer && footer.y + footer.height < viewport.height, "palette footer is inside the window");
          await page.keyboard.press("Escape");
          await expect(palette).toBeHidden();
          // `/` opens the Search page from any pane state.
          await page.evaluate(() => document.activeElement?.blur());
          await page.keyboard.press("/");
          await expect(page.getByRole("textbox", { name: "Search", exact: true })).toBeVisible();
          await expect(page.getByRole("heading", { name: "Search", exact: true, level: 1 })).toHaveCount(1);
        }
      }
    } finally { await context.close(); }
  });

  await check("narrow sidebar dismisses after navigation and saved-view creation", async () => {
    const { context, page } = await create({ width: 625 });
    try {
      const sidebar = page.getByRole("dialog", { name: "Sidebar", exact: true });
      const toggle = page.getByRole("button", { name: "Toggle Sidebar", exact: true });
      await toggle.click();
      await sidebar.getByRole("link", { name: "Inbox" }).click();
      await expect(page).toHaveURL(/#\/inbox$/);
      await expect(sidebar).toHaveCount(0);

      await toggle.click();
      await sidebar.getByRole("button", { name: "Views actions" }).click();
      await page.getByRole("menuitem", { name: "New view" }).click();
      const dialog = page.getByRole("dialog", { name: "New view" });
      await dialog.getByRole("textbox", { name: "View name" }).fill("Narrow saved view");
      await dialog.getByRole("button", { name: "Create view" }).click();
      await expect(sidebar).toHaveCount(0);
      await expect(page.getByRole("heading", { name: "Narrow saved view" })).toBeVisible();
    } finally { await context.close(); }
  });

  await check("Filter editor opens on demand and returns focus to the list's Filter button", async () => {
    const { context, page } = await create();
    try {
      const filter = page.getByRole("button", { name: "Filter tasks" });
      const input = page.getByRole("combobox", { name: "Filter query" });
      const openEditor = async () => {
        await filter.click();
        await page.getByRole("button", { name: "Edit query" }).press("Enter");
        await expect(page.locator("[data-filter-menu]")).toHaveCount(0);
        await expect(input).toBeFocused();
      };
      await expect(page.locator("[data-query-bar]")).toHaveCount(0);
      await openEditor();
      await input.fill("(");
      await expect(input).toHaveAttribute("aria-invalid", "true");
      await openEditor();
      await expect(input).toHaveValue("(");
      await input.fill("");
      await page.getByRole("button", { name: "Close query editor" }).press("Enter");
      await expect(page.locator("[data-query-bar]")).toHaveCount(0);
      await expect(filter).toBeFocused();
      await filter.click();
      await page.getByRole("button", { name: "Save view" }).click();
      await expect(page.getByRole("textbox", { name: "View name" })).toBeVisible();
    } finally {
      await context.close();
    }
  });

  for (const mode of ["light", "dark"]) {
    await check(`${mode}: local fonts, active tokens and AA`, async () => {
      const data = structuredClone(fixtures);
      data.tasks.push({ ...data.tasks[0], id: "t-neutral", title: "Neutral priority control", priority: "low", status: "open", claimed_by: null });
      const { context, page } = await create({ data, storage: { "shards-theme": mode, "shards-stone": "jade" } });
      try {
        await page.locator("#main h1").waitFor();
        const appearance = await page.evaluate(() => {
          const root = document.documentElement;
          const style = getComputedStyle(root);
          const heading = document.querySelector("#main h1");
          return { stone: root.dataset.stone ?? null, stored: localStorage.getItem("shards-stone"), dark: root.classList.contains("dark"), card: style.getPropertyValue("--sh-card").trim(), bodyFont: getComputedStyle(document.body).fontFamily, headingFont: heading && getComputedStyle(heading).fontFamily, loaded: ["Geist", "Geist Mono"].every(font => document.fonts.check(`14px "${font}"`)), fonts: performance.getEntriesByType("resource").filter(entry => /\.woff2(?:\?|$)/.test(entry.name)).map(entry => entry.name) };
        });
        assert.equal(appearance.stone, null, "the retired stone attribute must not be set");
        assert.equal(appearance.stored, null, "a stored retired stone must be cleared");
        assert.equal(appearance.dark, mode === "dark");
        assert.equal(appearance.card.toUpperCase().replace(/^#FFF$/, "#FFFFFF"), mode === "dark" ? "#0E0E0D" : "#FBFAF7", "active card color must resolve from the brand tokens");
        assert.match(appearance.bodyFont, /Geist/);
        assert.match(appearance.headingFont, /Geist/);
        assert.ok(appearance.loaded, "bundled font families must load");
        assert.ok(appearance.fonts.length >= 2, "the page must request bundled font resources");
        assert.ok(appearance.fonts.every(url => new URL(url).origin === new URL(baseUrl).origin), "fonts must work without a remote origin");
        const neutral = page.locator('[data-task-row="t-neutral"] [role="checkbox"]');
        await neutral.waitFor();
        const boundary = await neutral.evaluate(element => {
          const style = getComputedStyle(element);
          const surface = getComputedStyle(element.closest("[data-panel]")).backgroundColor;
          const canvas = document.createElement("canvas"); canvas.width = canvas.height = 1;
          const context = canvas.getContext("2d", { willReadFrequently: true });
          const luminance = color => {
            context.clearRect(0, 0, 1, 1); context.fillStyle = color; context.fillRect(0, 0, 1, 1);
            const [r, g, b] = [...context.getImageData(0, 0, 1, 1).data].slice(0, 3).map(value => { const s = value / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; });
            return 0.2126 * r + 0.7152 * g + 0.0722 * b;
          };
          const border = luminance(style.borderTopColor), background = luminance(surface);
          return { width: parseFloat(style.borderTopWidth), contrast: (Math.max(border, background) + 0.05) / (Math.min(border, background) + 0.05) };
        });
        assert.ok(boundary.width > 0 && boundary.contrast >= 3, `rendered neutral checkbox boundary must reach 3:1; received ${boundary.contrast.toFixed(2)}`);
        const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]).analyze();
        assert.deepEqual(results.violations.map(v => ({ rule: v.id, nodes: v.nodes.map(node => ({ target: node.target, detail: node.failureSummary, html: node.html })) })), [], "each mode must pass the actual rendered AA scan");
        if (screenshotDir) await page.screenshot({ path: path.join(screenshotDir, `flint-today-${mode}.png`), fullPage: true });
        await routeTo(page, "#/notes");
        const tab = page.getByRole("tab", { name: "Folders", exact: true });
        await expect(tab).toHaveAttribute("aria-selected", "true");
        await expect.poll(() => tab.evaluate(el => {
          const canvas = document.createElement("canvas");
          const ctx = canvas.getContext("2d");
          const normalize = value => { ctx.fillStyle = value; return ctx.fillStyle; };
          const tabStyle = getComputedStyle(el);
          const indicator = el.closest("[data-animate-ui-indicator]")?.querySelector('[data-slot="tabs-indicator"]');
          const surface = indicator ?? el;
          const style = getComputedStyle(surface);
          const tabBounds = el.getBoundingClientRect();
          const surfaceBounds = surface.getBoundingClientRect();
          return {
            fill: normalize(style.backgroundColor) === normalize(tabStyle.getPropertyValue("--sh-selection").trim()),
            border: el.closest(".dark")
              ? normalize(style.borderTopColor) === normalize(tabStyle.getPropertyValue("--input").trim())
              : normalize(style.borderTopColor) === normalize("transparent"),
            aligned: ["x", "y", "width", "height"].every(key => Math.abs(surfaceBounds[key] - tabBounds[key]) <= 1),
            visible: style.visibility === "visible" && Number(style.opacity) === 1,
            decorative: !indicator || (indicator.getAttribute("aria-hidden") === "true" && style.pointerEvents === "none"),
          };
        }), { message: "the rendered active Notes tab uses the slate surface" }).toEqual({
          fill: true, border: true, aligned: true, visible: true, decorative: true,
        });
        const screenshot = await tab.screenshot({ animations: "disabled" });
        const pixelColors = await tab.evaluate(async (el, png) => {
          const image = new Image();
          image.src = `data:image/png;base64,${png}`;
          await image.decode();
          const canvas = document.createElement("canvas");
          canvas.width = image.width;
          canvas.height = image.height;
          const ctx = canvas.getContext("2d", { willReadFrequently: true });
          ctx.drawImage(image, 0, 0);
          const actual = [...ctx.getImageData(Math.round(2 * devicePixelRatio), Math.floor(image.height / 2), 1, 1).data];
          ctx.fillStyle = getComputedStyle(el).getPropertyValue("--sh-selection");
          ctx.fillRect(0, 0, 1, 1);
          return { actual, expected: [...ctx.getImageData(0, 0, 1, 1).data] };
        }, screenshot.toString("base64"));
        assert.deepEqual(pixelColors.actual, pixelColors.expected, "the slate surface paints behind the active tab");
      } finally { await context.close(); }
    });
  }

  await check("the label picker stays open when its last label is unchecked", async () => {
    const data = taskData();
    data.tasks[0].tags = ["solo"];
    const { context, page } = await create({ data, hash: "#/today?open=task:t-a11y1" });
    try {
      const fields = page.locator("[data-task-fields]");
      await fields.getByRole("button", { name: "Edit labels" }).click();
      const option = page.getByRole("option", { name: /solo/ });
      await option.click();
      await expect(fields.getByRole("button", { name: "Edit labels" })).toBeVisible();
      await expect(page.getByRole("option").first()).toBeVisible();
    } finally { await context.close(); }
  });

  await check("contextual handoff aliases rank before title hits and only update ownership", async () => {
    const { context, page, calls } = await create({ data: taskData(), hash: "#/today?open=task:t-a11y1" });
    try {
      await page.getByRole("textbox", { name: "Task title", exact: true }).waitFor();
      await page.keyboard.press(`${await modifier(page)}+k`);
      const dialog = page.getByRole("dialog", { name: "Command menu" });
      const input = dialog.getByRole("combobox");
      for (const query of ["hand", "handoff", "assign", "claude-code", "Claude"]) {
        await input.fill(query);
        const targets = dialog.getByRole("option").filter({ hasText: "Hand off to" });
        await expect(targets.first()).toBeVisible();
        if (["hand", "handoff", "assign"].includes(query)) await expect(dialog.getByRole("option").first()).toContainText("Hand off to");
      }
      await input.fill("hand");
      await dialog.getByRole("option").filter({ hasText: "Hand off to Claude Code" }).click();
      await expect(page.getByRole("dialog", { name: "Command menu" })).toHaveCount(0);
      await expect.poll(() => writes(calls).map(({ tool, args }) => ({ tool, args }))).toEqual([{ tool: "shards_task_update", args: { task_id: "t-a11y1", owner: "claude-code" } }]);
    } finally { await context.close(); }
  });

  for (const contextKind of ["none", "note", "claimed", "terminal"]) await check(`${contextKind} context hides assignment`, async () => {
    const data = taskData();
    if (contextKind === "claimed") Object.assign(data.tasks[0], { status: "claimed", claimed_by: "ops-agent" });
    if (contextKind === "terminal") Object.assign(data.tasks[0], { status: "done", completed: "2026-10-19T12:00:00Z" });
    const hash = contextKind === "note" ? "#/notes?open=note:n-note1" : contextKind === "none" ? "#/memories" : "#/today?open=task:t-a11y1";
    const { context, page } = await create({ data, hash });
    try {
      if (["claimed", "terminal"].includes(contextKind)) await page.getByRole("textbox", { name: "Task title", exact: true }).waitFor();
      await page.keyboard.press(`${await modifier(page)}+k`);
      const dialog = page.getByRole("dialog", { name: "Command menu" });
      await dialog.getByRole("combobox").fill("hand");
      await expect(dialog.getByRole("option").filter({ hasText: "Hand off to" })).toHaveCount(0);
    } finally { await context.close(); }
  });

  for (const destination of ["notes", "filtered"]) await check(`selected task leaving the ${destination === "notes" ? "route" : "visible list"} does not remain a handoff context`, async () => {
    const { context, page } = await create({ data: taskData() });
    try {
      const row = page.locator('[data-task-row="t-a11y1"]');
      await row.focus();
      await expect(row).toHaveAttribute("data-selected", "true");
      if (destination === "notes") await routeTo(page, "#/notes");
      else {
        await page.getByRole("button", { name: "Filter tasks", exact: true }).click();
        await page.getByRole("checkbox", { name: "Normal", exact: true }).check();
        await page.keyboard.press("Escape");
        await expect(row).toHaveCount(0);
      }
      await page.keyboard.press(`${await modifier(page)}+k`);
      const dialog = page.getByRole("dialog", { name: "Command menu" });
      await dialog.getByRole("combobox").fill("hand");
      await expect(dialog.getByRole("option").filter({ hasText: "Hand off to" })).toHaveCount(0);
    } finally { await context.close(); }
  });

  for (const platform of ["MacIntel", "Linux x86_64"]) await check(`Focus button labels match visible text on ${platform}`, async () => {
    const { context, page } = await create({ data: taskData(), platform });
    try {
      const toggle = page.locator('button[aria-pressed]').filter({ hasText: /Focus|Leave focus/ });
      await expect(toggle).toHaveCount(1);
      for (const width of [1280, 720, 480]) {
        await page.setViewportSize({ width, height: 900 });
        for (const active of [false, true]) {
          await expect(toggle).toHaveAttribute("aria-pressed", String(active));
          await expect(toggle).toHaveAccessibleName(active ? /^Leave focus/ : /^Focus/);
          if (width === 1280) await expect(toggle.locator("kbd").first()).toHaveText(platform === "MacIntel" ? "⌘" : "Ctrl");
          const results = await new AxeBuilder({ page }).include('button[aria-pressed]').withRules(["label-content-name-mismatch", "button-name"]).analyze();
          assert.deepEqual(results.violations.map(v => ({ rule: v.id, nodes: v.nodes.map(node => node.html) })), [], "Focus and Leave focus must retain accessible names that include their visible labels");
          await toggle.click();
        }
      }
    } finally { await context.close(); }
  });

  await check("Focus UI, shortcut, palette and route destinations share guarded state", async () => {
    const { context, page, calls } = await create({ data: taskData() });
    try {
      const mod = await modifier(page);
      await page.getByRole("button", { name: /^Focus/ }).click();
      await expect(page.locator(".flint-focus")).toHaveCount(1);
      await page.keyboard.press(`${mod}+\\`);
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      await page.keyboard.press(`${mod}+k`);
      const dialog = page.getByRole("dialog", { name: "Command menu" });
      await dialog.getByRole("combobox").fill("focus");
      await dialog.getByRole("option", { name: /Toggle Focus/ }).click();
      await expect(page.locator(".flint-focus")).toHaveCount(1);
      await routeTo(page, "#/today?open=task:t-a11y1");
      await expect(page.locator(".flint-focus")).toHaveCount(1);
      await routeTo(page, "#/today?q=unchanged-destination");
      await expect(page.locator(".flint-focus")).toHaveCount(1);
      await routeTo(page, "#/project/n-project1");
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      await page.getByRole("button", { name: /^Focus/ }).click();
      // One key line, with one backslash and this platform's modifier.
      assert.equal(((await page.locator("[data-focus-keys]").textContent()) ?? "").split("\\").length - 1, 1);
      const changeLayout = async name => {
        await page.getByLabel(name, { exact: true }).click();
      };
      await changeLayout("Board");
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      await expect(page.getByRole("button", { name: /^Focus/ })).toHaveCount(0);
      await changeLayout("Table");
      await page.locator("[data-task-table]").waitFor();
      await expect(page.getByRole("button", { name: /^Focus/ })).toHaveCount(0);
      await changeLayout("List");
      await page.getByRole("button", { name: /^Focus/ }).click();
      await routeTo(page, "#/project/n-project2");
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      await routeTo(page, "#/label/a11y");
      await page.getByRole("button", { name: /^Focus/ }).click();
      await routeTo(page, "#/label/test");
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      await routeTo(page, "#/today?open=task:t-a11y1");
      const title = page.getByRole("textbox", { name: "Task title", exact: true });
      await title.focus();
      await page.keyboard.press(`${mod}+\\`);
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      assert.deepEqual(writes(calls), [], "Focus and navigation must not mutate vault data");
    } finally { await context.close(); }
  });

  for (const layout of ["board-section", "board-status"]) await check(`saved ${layout} rejects Focus through every entry point`, async () => {
    const { context, page, calls } = await create({ data: taskData(), hash: "#/project/n-project1", storage: { "shards.project.n-project1.layout": JSON.stringify(layout) } });
    try {
      await page.getByRole("button", { name: "View options" }).click();
      await expect(page.getByLabel("Group by level 1")).toHaveText(layout === "board-section" ? "Section" : "Status");
      await page.keyboard.press("Escape");
      await expect(page.getByRole("button", { name: /^Focus/ })).toHaveCount(0);
      const mod = await modifier(page);
      await page.keyboard.press(`${mod}+\\`);
      await expect(page.locator(".flint-focus")).toHaveCount(0);
      await page.keyboard.press(`${mod}+k`);
      const dialog = page.getByRole("dialog", { name: "Command menu" });
      await dialog.getByRole("combobox").fill("focus");
      await expect(dialog.getByRole("option", { name: /Toggle Focus/ })).toHaveCount(0);
      assert.deepEqual(writes(calls), []);
    } finally { await context.close(); }
  });

  for (const field of ["title", "description", "comment"]) await check(`dirty ${field} survives 1280 → 1000 → 720 → 1280 without saves`, async () => {
    const data = taskData();
    data.tasks.push(...Array.from({ length: 35 }, (_, index) => ({ ...data.tasks[1], id: `t-scroll${index}`, title: `Scroll fixture ${index}`, order: index + 3 })));
    data.tasks.push(...Array.from({ length: 6 }, (_, index) => ({ ...data.tasks[1], id: `t-child${index}`, parent: "t-a11y1", title: `Detail scroll child ${index}`, order: index + 50 })));
    const { context, page, calls } = await create({ data, hash: "#/today?open=task:t-a11y1" });
    try {
      await page.getByRole("textbox", { name: "Task title", exact: true }).waitFor();
      await page.locator('[data-detail-root] [data-task-row="t-child5"]').waitFor();
      await page.waitForFunction(() => {
        const main = document.getElementById("main");
        return main && main.scrollHeight > main.clientHeight + 100;
      });
      if (field === "description") await page.locator('[data-detail-root] [role="button"][title="Click to edit"]').click();
      // Let the editor's initial focus/caret placement finish before simulating a user selection.
      await waitForLayout(page);
      const editor = page.locator(`[data-detail-field="${field}"]`);
      const draft = `Unsaved ${field} stays across the responsive boundary`;
      await editor.fill(draft);
      const before = await editor.evaluate(el => {
        el.focus({ preventScroll: true }); el.setSelectionRange(8, 17);
        const scroller = el.closest("[data-detail-root]").querySelector("[data-detail-scroll]");
        scroller.scrollTop = 40;
        const main = document.getElementById("main"); main.scrollTop = 40;
        return { detail: scroller.scrollTop, main: main.scrollTop };
      });
      assert.ok(before.detail > 0 && before.main > 0, `both detail and task-list scroll restoration must be exercised; received ${JSON.stringify(before)}`);
      // R10: a description draft saves itself one second after the last keystroke, so let that one
      // write land before the resize sequence. Every layout change after it must add nothing.
      if (field === "description") await expect.poll(() => writes(calls).length, { timeout: 5_000 }).toBe(1);
      const writesBeforeLayout = writes(calls).length;
      for (const width of [1100, 1099, 1000, 900, 720, 1280]) {
        await page.setViewportSize({ width, height: 900 });
        await waitForLayout(page);
        await expect(editor).toHaveValue(draft);
        await expect(editor, `${field} must retain focus at width ${width}`).toBeFocused();
        if (width === 1100) await expect(page.locator("aside[aria-label=Details]")).toBeVisible();
        if (width === 1099 || width === 900 || width === 720) {
          await expect(page.getByRole("dialog")).toBeVisible();
          await expect(page.locator("[data-detail-root]")).toHaveCSS("width", width === 720 ? "720px" : "372px");
        }
        const state = await editor.evaluate(el => ({ start: el.selectionStart, end: el.selectionEnd, detail: el.closest("[data-detail-root]").querySelector("[data-detail-scroll]").scrollTop, main: document.getElementById("main").scrollTop }));
        assert.deepEqual(state, { start: 8, end: 17, ...before }, `selection and scroll must survive width ${width}`);
      }
      const layoutWrites = writes(calls);
      assert.equal(layoutWrites.length, writesBeforeLayout, `responsive layout must not save or mutate task data; received ${JSON.stringify(layoutWrites)}`);
      if (field === "description") assert.equal(layoutWrites[0].tool, "host_task_set_body", "the only write may be the description autosave the operator's own typing asked for");
    } finally { await context.close(); }
  });

  // product.md: "the project view replaces Today, the detail pane closes, and returning to Today
  // restores its scroll position". The node/vitest harness cannot prove this: `scrollTop` only
  // means something once a real layout exists, so the guarantee is checked in Chromium.
  await check("route scroll position restores per path", async () => {
    const data = taskData();
    const bulk = (prefix, extra = {}) => Array.from({ length: 30 }, (_, index) => ({
      ...data.tasks[1], ...extra, id: `t-${prefix}${index}`, title: `${prefix} fixture ${index}`, order: index + 10,
    }));
    data.tasks.push(...bulk("scroll"));
    data.projects = [data.project, { ...data.project, id: "n-project2", title: "Second project", slug: "second-project" }];
    data.tasks.push(...bulk("second", { project: "n-project2" }));
    const { context, page } = await create({ data });
    try {
      const mainTop = () => page.evaluate(() => document.getElementById("main").scrollTop);
      const expectTop = async (expected, message) => {
        try {
          await page.waitForFunction((goal) => Math.abs(document.getElementById("main").scrollTop - goal) <= 2, expected, { timeout: 5_000 });
        } catch {
          assert.fail(`${message}: expected #main scrollTop ${expected} ± 2, received ${await mainTop()}`);
        }
      };
      const scrollTo = async (top) => {
        await page.waitForFunction((goal) => {
          const main = document.getElementById("main");
          return main.scrollHeight - main.clientHeight >= goal;
        }, top);
        await page.locator("#main").evaluate((main, goal) => main.scrollTo({ top: goal, behavior: "instant" }), top);
        await expectTop(top, "the route must scroll before checking restoration");
        await waitForLayout(page);
      };

      const todayTop = 320;
      const projectTop = 150;
      await scrollTo(todayTop);

      await routeTo(page, "#/project/n-project1");
      await expectTop(0, "a route with no memory must open at the top instead of inheriting the previous offset");

      await scrollTo(projectTop);

      await routeTo(page, "#/today");
      await expectTop(todayTop, "returning to Today must restore its scroll position");

      await routeTo(page, "#/project/n-project1");
      await expectTop(projectTop, "returning to a project must restore that project's own offset");

      // `project/:id` is one route name over one scroller: memory must be keyed by path, not name.
      await routeTo(page, "#/project/n-project2");
      await expectTop(0, "a sibling project must not inherit the other project's offset");

      await routeTo(page, "#/today");
      await expectTop(todayTop, "Today must keep its offset across further navigation");
    } finally { await context.close(); }
  });

  await check("pending comment survives responsive remount without duplicate send or lost new draft", async () => {
    const { context, page, calls, data } = await create({ data: taskData(), hash: "#/today?open=task:t-a11y1" });
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    const appends = [];
    await page.route("**/api/call/shards_task_append", async route => {
      appends.push(JSON.parse(route.request().postData()));
      await pending;
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ value: data.tasks[0], list: false }) });
    });
    try {
      const editor = page.locator('[data-detail-field="comment"]');
      await editor.fill("First comment awaiting acknowledgement");
      await page.getByRole("button", { name: "Send comment", exact: true }).click();
      await expect.poll(() => appends.length).toBe(1);
      await page.setViewportSize({ width: 1000, height: 900 });
      await waitForLayout(page);
      await editor.press("Enter");
      // Flush the user action through the browser without releasing the original request.
      await waitForLayout(page);
      const appendRequests = appends.length;
      const nextDraft = "A different comment composed while the first sends";
      await editor.fill(nextDraft);
      const completed = page.waitForResponse("**/api/call/shards_task_append");
      const readsBefore = calls.filter(call => call.tool === "shards_task_get").length;
      release();
      await completed;
      await expect.poll(() => calls.filter(call => call.tool === "shards_task_get").length).toBeGreaterThan(readsBefore);
      await waitForLayout(page);
      assert.deepEqual({ appendRequests, draft: await editor.inputValue() }, { appendRequests: 1, draft: nextDraft }, "one pending send must survive the remount and must only clear the submitted text");
    } finally { release(); await context.close(); }
  });

  for (const kind of ["memory", "scratch"]) for (const edited of [false, true]) await check(`pending ${kind} append survives responsive remount and ${edited ? "preserves new text" : "clears submitted text"}`, async () => {
    const data = taskData();
    data.scratch = [{ agent: "codex", name: "session", created: "2026-10-18T09:00:00Z", updated: "2026-10-19T09:00:00Z", body: "Scratch base" }];
    const { context, page, calls } = await create({ data, hash: `#/today?open=${kind}:${kind === "memory" ? "m-a11y1" : "codex/session"}` });
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    const appends = [];
    const tool = `shards_${kind}_append`;
    await page.route(`**/api/call/${tool}`, async route => {
      appends.push(JSON.parse(route.request().postData()));
      await pending;
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ value: kind === "memory" ? data.memories[0] : data.scratch[0], list: false }) });
    });
    try {
      const root = page.locator("[data-detail-root]");
      if (kind === "memory") await root.getByRole("button", { name: "Append", exact: true }).click();
      const editor = root.locator(`[data-detail-field="${kind === "memory" ? "memory-body" : "scratch-note"}"]`);
      await editor.fill("Submitted text awaiting acknowledgement");
      await root.getByRole("button", { name: "Append", exact: true }).click();
      await expect.poll(() => appends.length).toBe(1);
      await page.setViewportSize({ width: 1000, height: 900 });
      await waitForLayout(page);
      await editor.press(`${await modifier(page)}+Enter`);
      await waitForLayout(page);
      const appendRequests = appends.length;
      const nextDraft = "New text composed while the append sends";
      if (edited) await editor.fill(nextDraft);
      const readsBefore = calls.filter(call => call.tool === `shards_${kind}_get`).length;
      const completed = page.waitForResponse(`**/api/call/${tool}`);
      release();
      await completed;
      await expect.poll(() => calls.filter(call => call.tool === `shards_${kind}_get`).length).toBeGreaterThan(readsBefore);
      await waitForLayout(page);
      if (edited) await expect(editor).toHaveValue(nextDraft);
      else if (kind === "memory") await expect(editor).toHaveCount(0);
      else await expect(editor).toHaveValue("");
      assert.equal(appendRequests, 1, "responsive remount must not permit another append while the first is pending");
    } finally { release(); await context.close(); }
  });

  await check("R10 description autosaves one second after typing stops, keeps the comment tail and refuses a stale write", async () => {
    const data = taskData();
    data.tasks[0].claimed_by = "claude-code";
    const { context, page } = await create({ data, hash: "#/today?open=task:t-a11y1" });
    const saves = [];
    await page.route("**/api/call/host_task_set_body", async route => {
      const args = JSON.parse(route.request().postData());
      saves.push(args);
      const task = data.tasks.find(candidate => candidate.id === args.id);
      task.body = args.body;
      // The host bumps `updated` on every write, exactly like the Rust host does.
      task.updated = new Date().toISOString();
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ value: { id: task.id, updated: task.updated }, list: false }) });
    });
    try {
      const root = page.locator("[data-detail-root]");
      await root.locator('[role="button"][title="Click to edit"]').click();
      const editor = root.locator('[data-detail-field="description"]');
      await expect(editor).toBeVisible();
      // R10 replaced the manual pair: neither Save nor Cancel is offered any more.
      await expect(root.getByRole("button", { name: "Save", exact: true })).toHaveCount(0);
      await expect(root.getByRole("button", { name: "Cancel", exact: true })).toHaveCount(0);

      // A continuous burst must not write: each keystroke restarts the one-second clock.
      await editor.fill("Autosaved sentence.");
      await editor.pressSequentially(" more", { delay: 300 });
      assert.deepEqual(saves, [], "typing must not save while the operator keeps typing");
      await expect.poll(() => saves.length).toBe(1);
      assert.match(saves[0].body, /^Autosaved sentence\. more/, "the pause after the burst saves the typed text once");
      assert.match(saves[0].body, /## Comments[\s\S]*Existing comment\.$/, "the comment tail must survive the write byte-for-byte");
      await waitForLayout(page);
      await expect(editor, "an autosave must not close the editor").toHaveCount(1);

      // Another writer moves the body on. The next autosave is refused and names that writer.
      data.tasks[0].body = "Claude’s newer text.\n\n## Comments\n\n2026-10-19T10:05:00Z — claude-code\n\nMoved on.";
      data.tasks[0].updated = "2026-10-19T10:05:00Z";
      const newerBody = data.tasks[0].body;
      await editor.fill("Draft composed against the older body.");
      await page.waitForTimeout(2_000);
      assert.equal(saves.length, 1, "a write against a task that moved on must be refused");
      assert.equal(data.tasks[0].body, newerBody, "a refused write must leave the newer body alone");
      await expect(editor, "the refused draft must stay on screen").toHaveValue("Draft composed against the older body.");
      await expect(root.getByText(/Changed on disk by Claude Code/)).toBeVisible();
      await expect(root.getByRole("button", { name: "Use my description", exact: true })).toBeVisible();
      await expect(root.getByRole("button", { name: "Use latest", exact: true })).toBeVisible();

      // "Use latest" adopts the newer body and drops the refused draft.
      await root.getByRole("button", { name: "Use latest", exact: true }).click();
      await expect(editor).toHaveValue("Claude’s newer text.");
      await expect(root.getByText(/Changed on disk/)).toHaveCount(0);

      // R10 "on leaving the field": blurring writes once, then the Markdown is shown again.
      await editor.fill("Saved by leaving the field.");
      await root.getByRole("textbox", { name: "Task title", exact: true }).click();
      await expect.poll(() => saves.length).toBe(2);
      await expect(editor).toHaveCount(0);
      await expect(root.getByText("Saved by leaving the field.")).toBeVisible();
    } finally { await context.close(); }
  });

  for (const kind of ["task", "memory", "scratch"]) await check(`pending ${kind} body save survives responsive remount and preserves newer draft`, async () => {
    const data = taskData();
    data.scratch = [{ agent: "codex", name: "session", created: "2026-10-18T09:00:00Z", updated: "2026-10-19T09:00:00Z", body: "Scratch base" }];
    const { context, page, calls } = await create({ data, hash: `#/today?open=${kind}:${kind === "task" ? "t-a11y1" : kind === "memory" ? "m-a11y1" : "codex/session"}` });
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    const saves = [];
    const tool = kind === "scratch" ? "shards_scratch_set" : `host_${kind}_set_body`;
    await page.route(`**/api/call/${tool}`, async route => {
      const args = JSON.parse(route.request().postData());
      saves.push(args);
      await pending;
      const entity = kind === "task" ? data.tasks[0] : kind === "memory" ? data.memories[0] : data.scratch[0];
      entity.body = args.body;
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ value: entity, list: false }) });
    });
    try {
      const root = page.locator("[data-detail-root]");
      if (kind === "task") await root.locator('[role="button"][title="Click to edit"]').click();
      else if (kind === "memory") await root.locator("#memory-edit-body").click();
      else await root.getByRole("button", { name: "Edit (E)", exact: true }).click();
      const editor = root.locator(`[data-detail-field="${kind === "task" ? "description" : `${kind}-body`}"]`);
      await editor.fill("Submitted body awaiting acknowledgement");
      // R10: the task description has no Save button; ⌘Enter asks for the same write immediately.
      if (kind === "task") await editor.press(`${await modifier(page)}+Enter`);
      else await root.getByRole("button", { name: "Save", exact: true }).click();
      await expect.poll(() => saves.length).toBe(1);
      await page.setViewportSize({ width: 1000, height: 900 });
      await waitForLayout(page);
      await editor.press(`${await modifier(page)}+Enter`);
      await waitForLayout(page);
      const saveRequests = saves.length;
      const nextDraft = "New body composed while the first save sends";
      await editor.fill(nextDraft);
      const readsBefore = calls.filter(call => call.tool === `shards_${kind}_get`).length;
      const completed = page.waitForResponse(`**/api/call/${tool}`);
      release();
      await completed;
      await expect.poll(() => calls.filter(call => call.tool === `shards_${kind}_get`).length).toBeGreaterThan(readsBefore);
      await expect(editor).toHaveValue(nextDraft);
      assert.equal(saveRequests, 1, "responsive remount must not permit another body save while the first is pending");
    } finally { release(); await context.close(); }
  });

  for (const presentation of ["pane", "route"]) for (const kind of ["memory", "scratch"]) await check(`dirty ${kind} body survives responsive ${presentation} layout without saves`, async () => {
    const data = structuredClone(fixtures);
    data.scratch = [{ agent: "codex", name: "session", created: "2026-10-18T09:00:00Z", updated: "2026-10-19T09:00:00Z", body: "Scratch base" }];
    const entity = kind === "memory" ? "m-a11y1" : "codex/session";
    const hash = presentation === "pane" ? `#/today?open=${kind}:${entity}` : kind === "memory" ? `#/memories/${entity}` : `#/scratch/${entity}`;
    const { context, page, calls } = await create({ data, hash });
    try {
      const root = page.locator(presentation === "pane" ? "[data-detail-root]" : "#main");
      if (kind === "memory") await root.locator("#memory-edit-body").click();
      else await root.getByRole("button", { name: "Edit (E)", exact: true }).click();
      const editor = root.locator(`[data-detail-field="${kind}-body"]`);
      const draft = `${kind} unsaved draft`;
      await editor.fill(draft);
      await editor.evaluate(element => { element.focus(); element.setSelectionRange(2, 8); });
      for (const width of [1000, 720, 1280]) {
        await page.setViewportSize({ width, height: 900 });
        await waitForLayout(page);
        await expect(editor).toHaveValue(draft);
        await expect(editor, `${kind} must retain focus at width ${width}`).toBeFocused();
        assert.deepEqual(await editor.evaluate(element => [element.selectionStart, element.selectionEnd]), [2, 8], `${kind} selection at ${width}`);
      }
      assert.deepEqual(writes(calls), [], `${kind} resize must not save`);
    } finally { await context.close(); }
  });

  for (const kind of ["task", "memory"]) await check(`external title refresh preserves dirty ${kind} title until an explicit conflict choice`, async () => {
    const { context, page, calls, data } = await create({ data: taskData(), hash: `#/today?open=${kind}:${kind === "task" ? "t-a11y1" : "m-a11y1"}` });
    try {
      const root = page.locator("[data-detail-root]");
      if (kind === "memory") await root.getByRole("heading", { name: "Keyboard navigation notes", exact: true }).click();
      const editor = root.locator(`[data-detail-field="${kind === "task" ? "title" : "memory-title"}"]`);
      const draft = `My retained ${kind} title`;
      await editor.fill(draft);
      const refresh = async title => {
        (kind === "task" ? data.tasks[0] : data.memories[0]).title = title;
        await emitVaultChange(page, kind === "task" ? "tasks" : "memories");
      };
      await refresh(`External ${kind} title`);
      await expect(root.getByText("The title changed on disk. Your draft is kept.", { exact: true })).toBeVisible();
      await expect(editor).toHaveValue(draft);
      await editor.blur();
      await expect(editor).toHaveValue(draft);
      assert.deepEqual(writes(calls), [], "ordinary conflict blur must not write");
      await root.getByRole("button", { name: "Use latest", exact: true }).click();
      await expect(root.getByText("The title changed on disk. Your draft is kept.", { exact: true })).toHaveCount(0);
      if (kind === "task") await expect(editor).toHaveValue("External task title");
      else await expect(root.getByRole("heading", { name: "External memory title", exact: true })).toBeVisible();
      assert.deepEqual(writes(calls), [], "reloading the source must not write");
      if (kind === "memory") await root.getByRole("heading", { name: "External memory title", exact: true }).click();
      await editor.fill(draft);
      await refresh(`Second external ${kind} title`);
      await root.getByRole("button", { name: "Use my title", exact: true }).click();
      await expect.poll(() => writes(calls).length).toBe(1);
      assert.deepEqual(writes(calls), [{ tool: kind === "task" ? "shards_task_update" : "shards_memory_update", args: kind === "task" ? { task_id: "t-a11y1", title: draft } : { target: "m-a11y1", title: draft } }]);
    } finally { await context.close(); }
  });

  for (const kind of ["task", "memory"]) await check(`external title refresh does not turn an untouched ${kind} editor into a stale write`, async () => {
    const { context, page, calls, data } = await create({ data: taskData(), hash: `#/today?open=${kind}:${kind === "task" ? "t-a11y1" : "m-a11y1"}` });
    try {
      const root = page.locator("[data-detail-root]");
      if (kind === "memory") await root.getByRole("heading", { name: "Keyboard navigation notes", exact: true }).click();
      const editor = root.locator(`[data-detail-field="${kind === "task" ? "title" : "memory-title"}"]`);
      await editor.focus();
      const getTool = kind === "task" ? "shards_task_get" : "shards_memory_get";
      const readsBefore = calls.filter(call => call.tool === getTool).length;
      const latest = `External untouched ${kind} title`;
      (kind === "task" ? data.tasks[0] : data.memories[0]).title = latest;
      await emitVaultChange(page, kind === "task" ? "tasks" : "memories");
      await expect.poll(() => calls.filter(call => call.tool === getTool).length).toBeGreaterThan(readsBefore);
      await waitForLayout(page);
      await editor.blur();
      if (kind === "task") await expect(editor).toHaveValue(latest);
      else await expect(root.getByRole("heading", { name: latest, exact: true })).toBeVisible();
      assert.deepEqual(writes(calls), [], "focusing and blurring untouched text must not overwrite an external edit");
    } finally { await context.close(); }
  });

  if (screenshotDir) await check("review screenshots at 1280, 900 and 720 in both modes", async () => {
    for (const mode of ["light", "dark"]) {
      const { context, page } = await create({ data: taskData(), storage: { "shards-theme": mode } });
      try {
        const capture = async (name, hash, width, open) => {
          await page.setViewportSize({ width, height: 900 });
          await routeTo(page, hash);
          await page.getByRole("navigation", { name: "Breadcrumb" }).waitFor();
          await open?.();
          await waitForLayout(page);
          await page.screenshot({ path: path.join(screenshotDir, `flint-${name}-${mode}-${width}.png`), fullPage: true });
        };
        await capture("today", "#/today", 1280);
        await capture("focus", "#/today", 1280, () => page.getByRole("button", { name: /^Focus/ }).click());
        await capture("project-detail", "#/project/n-project1?open=task:t-a11y1", 1280, () => page.getByRole("textbox", { name: "Task title", exact: true }).waitFor());
        await capture("agents", "#/agents", 1280, () => page.getByRole("heading", { name: "Crew", exact: true }).waitFor());
        await capture("notes", "#/notes", 1280, () => page.getByText("Accessibility plan", { exact: true }).first().waitFor());
        await capture("palette", "#/today?open=task:t-a11y1", 1280, async () => {
          await page.getByRole("textbox", { name: "Task title", exact: true }).waitFor();
          await page.keyboard.press(`${await modifier(page)}+k`);
          await page.getByRole("dialog", { name: "Command menu" }).getByRole("combobox").fill("hand");
        });
        await page.keyboard.press("Escape");
        for (const width of [900, 720]) for (const [name, hash] of [["today", "#/today"], ["agents", "#/agents"], ["notes", "#/notes"], ["memories", "#/memories"], ["scratch", "#/scratch"], ["settings", "#/settings"], ["upcoming", "#/upcoming"], ["search", "#/search?q=accessibility"]]) await capture(name, hash, width);
      } finally { await context.close(); }
    }
  });

  console.log(`Flint browser regressions: ${checks} passed; ${failures.length} failed`);
  if (failures.length) throw new AggregateError(failures.map(failure => failure.error), `Flint browser regressions failed: ${failures.map(failure => failure.name).join("; ")}`);
}
