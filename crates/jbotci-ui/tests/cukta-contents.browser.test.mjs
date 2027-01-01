// Serve the web app and set JBOTCI_TEST_URL to its root.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const url = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const wait = { timeout: 120000 };

async function open(t, options) {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[engine].launch({ headless: true });
  t.after(() => browser.close());
  const context = await browser.newContext(options);
  const page = await context.newPage();
  await page.goto(new URL("cukta", url.endsWith("/") ? url : url + "/").href);
  await page.locator(".cll-sidebar-toggle").waitFor(wait);
  return page;
}

async function visible(page, expected) {
  await page.waitForFunction((expected) =>
    document.querySelector(".cll-shell")?.classList.contains("cll-toc-visible") === expected,
  expected, wait);
}

test(`${engine}: phone taps open and close the contents`, { skip: !url }, async (t) => {
  const page = await open(t, { viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true });
  const button = page.locator(".cll-sidebar-toggle");
  await visible(page, false);
  await button.tap();
  await visible(page, true);
  if (process.env.JBOTCI_CONTENTS_SCREENSHOT) await page.screenshot({ path: process.env.JBOTCI_CONTENTS_SCREENSHOT });
  await button.tap();
  await visible(page, false);
  await button.tap();
  await visible(page, true);
  await page.locator(".cll-main").tap({ position: { x: 370, y: 200 } });
  await visible(page, false);
  await button.tap();
  await visible(page, true);
  const chapter = page.locator(".cll-toc-row a").first();
  const href = await chapter.getAttribute("href");
  await chapter.tap();
  await page.waitForURL((next) => next.pathname === new URL(href, page.url()).pathname, wait);
  assert.ok(href);
});

test(`${engine}: mouse hover and button retain their actions`, { skip: !url }, async (t) => {
  const page = await open(t, { viewport: { width: 393, height: 852 } });
  const button = page.locator(".cll-sidebar-toggle");
  await visible(page, false);
  await button.hover();
  await visible(page, true);
  await page.mouse.move(390, 400);
  await visible(page, false);
  await button.hover();
  await visible(page, true);
  await button.click();
  await visible(page, false);
  await button.focus();
  await page.keyboard.press("Enter");
  await visible(page, true);
});

test(`${engine}: a wide touch screen unpins and pins the contents`, { skip: !url }, async (t) => {
  const page = await open(t, { viewport: { width: 1200, height: 900 }, hasTouch: true });
  const button = page.locator(".cll-sidebar-toggle");
  await visible(page, true);
  assert.equal(await button.getAttribute("aria-pressed"), "true");
  assert.equal(await page.locator(".cll-main").evaluate((el) => getComputedStyle(el, "::before").content), "none");
  await button.tap();
  await page.waitForFunction(() => document.querySelector(".cll-sidebar-toggle")?.getAttribute("aria-pressed") === "false", null, wait);
  await visible(page, true);
  await button.tap();
  await page.waitForFunction(() => document.querySelector(".cll-sidebar-toggle")?.getAttribute("aria-pressed") === "true", null, wait);
  assert.equal(await page.locator(".cll-main").evaluate((el) => getComputedStyle(el, "::before").content), "none");
});

test(`${engine}: the touch button does not cover page text or controls`, { skip: !url }, async (t) => {
  for (const width of [320, 393, 1024]) {
    const page = await open(t, { viewport: { width, height: 852 }, hasTouch: true, isMobile: true });
    for (const path of ["cukta", "cukta/index", "cukta/search", "cukta/section/no-such-section"]) {
      await page.goto(new URL(path, url.endsWith("/") ? url : url + "/").href);
      await page.locator(".cll-sidebar-toggle").waitFor(wait);
      await page.waitForFunction(() => {
        const main = document.querySelector(".cll-main");
        return main && main.textContent.trim() && !main.textContent.includes("Loading");
      }, null, wait);
      if (path.endsWith('no-such-section')) {
        await page.getByText('CLL section not found.', { exact: true }).waitFor(wait);
      }
      await page.locator(".cll-main").evaluate((main) => { main.scrollTop = 0; });
      const overlaps = await page.evaluate(() => {
        const main = document.querySelector(".cll-main");
        const button = document.querySelector(".cll-sidebar-toggle").getBoundingClientRect();
        const intersects = (r) => r.width > 0 && r.height > 0 && r.left < button.right &&
          r.right > button.left && r.top < button.bottom && r.bottom > button.top;
        const visible = (el) => {
          const style = getComputedStyle(el);
          return style.visibility === "visible" && style.display !== "none";
        };
        const hits = [];
        const walk = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) {
          const node = walk.currentNode;
          if (!node.data.trim() || !visible(node.parentElement)) continue;
          const range = document.createRange();
          range.selectNodeContents(node);
          if ([...range.getClientRects()].some(intersects)) hits.push(node.data.trim());
        }
        for (const el of main.querySelectorAll("input, button, select, textarea, a, [role=button]")) {
          if (visible(el) && [...el.getClientRects()].some(intersects)) hits.push(el.outerHTML.slice(0, 160));
        }
        return hits;
      });
      assert.deepEqual(overlaps, [], `${path} at ${width}px`);
    }
    await page.context().close();
  }
});

test(`${engine}: pen contact toggles once in both event orders`, { skip: !url }, async (t) => {
  for (const exitFirst of [true, false]) {
    const page = await open(t, { viewport: { width: 393, height: 852 }, hasTouch: true, isMobile: true });
    const button = page.locator('.cll-sidebar-toggle');
    for (const initiallyOpen of [false, true]) {
      await visible(page, initiallyOpen);
      await button.dispatchEvent('pointerenter', { pointerType: 'pen', bubbles: true });
      if (exitFirst) await button.dispatchEvent('pointerleave', { pointerType: 'pen', bubbles: true });
      await page.evaluate(() => new Promise(requestAnimationFrame));
      await button.dispatchEvent('click');
      await page.evaluate(() => new Promise(requestAnimationFrame));
      if (!exitFirst) await button.dispatchEvent('pointerleave', { pointerType: 'pen', bubbles: true });
      await visible(page, !initiallyOpen);
    }
    await page.context().close();
  }
});

test(`${engine}: open contents header clears the button`, { skip: !url }, async (t) => {
  for (const viewport of [{ width: 320, height: 852 }, { width: 844, height: 390 }, { width: 1200, height: 900 }]) {
    const page = await open(t, { viewport, hasTouch: true, isMobile: true });
    const button = page.locator('.cll-sidebar-toggle');
    if (viewport.width < 1100) await button.tap();
    await visible(page, true);
    await page.locator('.cll-toc-popup').evaluate((el) => getComputedStyle(el).transform);
    await page.waitForFunction(() => document.querySelector('.cll-toc-popup')?.getAnimations().every(
      (animation) => !Number.isFinite(animation.effect?.getComputedTiming().endTime) || animation.playState === 'finished' || animation.playState === 'idle',
    ), null, wait);
    const hits = await page.evaluate(() => {
      const header = document.querySelector('.cll-toc-head');
      const button = document.querySelector('.cll-sidebar-toggle').getBoundingClientRect();
      const intersects = (r) => r.width > 0 && r.height > 0 && r.left < button.right && r.right > button.left && r.top < button.bottom && r.bottom > button.top;
      const hits = [];
      const walk = document.createTreeWalker(header, NodeFilter.SHOW_TEXT);
      while (walk.nextNode()) {
        const n = walk.currentNode;
        if (!n.data.trim() || getComputedStyle(n.parentElement).visibility !== 'visible') continue;
        const range = document.createRange(); range.selectNodeContents(n);
        if ([...range.getClientRects()].some(intersects)) hits.push(n.data.trim());
      }
      for (const el of header.querySelectorAll('input, button, select, textarea, a')) {
        if (el.getClientRects().length && getComputedStyle(el).visibility === 'visible' && [...el.getClientRects()].some(intersects)) hits.push(el.outerHTML.slice(0, 120));
      }
      return hits;
    });
    assert.deepEqual(hits, [], JSON.stringify(viewport));
    await page.context().close();
  }
});
