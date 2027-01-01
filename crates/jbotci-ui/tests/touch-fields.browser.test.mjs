// Serve a web build at JBOTCI_TEST_URL before running this file.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const url = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";

test(`${engine}: visible fields use at least 16px on touch screens`, { skip: !url }, async (t) => {
  const require = createRequire(import.meta.url);
  const browser = await require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core")[engine].launch({ headless: true });
  t.after(() => browser.close());
  for (const width of [320, 393]) {
    const context = await browser.newContext({ viewport: { width, height: 852 }, hasTouch: true, isMobile: true });
    const page = await context.newPage();
    for (const [path, ready] of [
      ["vlacku", ".vlacku-page .query-input"],
      ["gentufa", "#gentufa-text"],
      ["gimfihi", ".gimfihi-page"],
      ["settings", ".settings-page"],
      ["cukta/search", ".cll-search-controls"],
    ]) {
      await page.goto(new URL(path, url.endsWith("/") ? url : url + "/").href);
      await page.locator(ready).first().waitFor({ timeout: 120000 });
      if (path === "cukta/search") {
        await page.locator(".cll-sidebar-toggle").tap();
        await page.locator(".cll-toc-search-input").waitFor({ state: "visible", timeout: 120000 });
      }
      const small = await page.evaluate(() => [...document.querySelectorAll('input:not([type="checkbox"]):not([type="radio"]):not([type="range"]):not([type="color"]):not([type="file"]), textarea, select')]
        .filter((el) => el.getClientRects().length && getComputedStyle(el).visibility === "visible")
        .map((el) => ({ element: el.outerHTML.slice(0, 200), size: parseFloat(getComputedStyle(el).fontSize) }))
        .filter(({ size }) => size < 16));
      assert.deepEqual(small, [], `${path} at ${width}px`);
    }
    await context.close();
  }
});
