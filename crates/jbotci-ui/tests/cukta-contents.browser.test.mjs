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
  await button.tap();
  await page.waitForFunction(() => document.querySelector(".cll-sidebar-toggle")?.getAttribute("aria-pressed") === "false", null, wait);
  await visible(page, true);
  await button.tap();
  await page.waitForFunction(() => document.querySelector(".cll-sidebar-toggle")?.getAttribute("aria-pressed") === "true", null, wait);
});

test(`${engine}: the touch button fits beside the heading`, { skip: !url }, async (t) => {
  for (const width of [320, 393, 1024]) {
    for (const colorScheme of ["light", "dark"]) {
      const page = await open(t, { viewport: { width, height: 852 }, hasTouch: true, isMobile: true, colorScheme });
      const button = page.locator(".cll-sidebar-toggle");
      const heading = page.locator(".cll-section-content h1").first();
      await heading.waitFor(wait);
      const bounds = await button.boundingBox();
      const text = await heading.boundingBox();
      assert.ok(bounds.width >= 44 && bounds.height >= 44, JSON.stringify(bounds));
      assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= width, JSON.stringify(bounds));
      const padding = await heading.evaluate((el) => parseFloat(getComputedStyle(el).paddingLeft));
      assert.ok(text.x + padding >= bounds.x + bounds.width, JSON.stringify({ bounds, text, padding }));
      if (process.env.JBOTCI_SCREENSHOTS_DIR) {
        await page.screenshot({ path: `${process.env.JBOTCI_SCREENSHOTS_DIR}/cukta-${width}-${colorScheme}.png` });
      }
      await page.context().close();
    }
  }
});
