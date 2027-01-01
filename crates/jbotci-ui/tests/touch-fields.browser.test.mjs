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

test(`${engine}: text and visible copies keep the same metrics`, { skip: !url }, async (t) => {
  const require = createRequire(import.meta.url);
  const browser = await require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core")[engine].launch({ headless: true });
  t.after(() => browser.close());
  const context = await browser.newContext({ viewport: { width: 320, height: 852 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  const root = url.endsWith("/") ? url : url + "/";
  await page.goto(new URL('settings', root).href);
  await page.getByRole('button', { name: 'Add dialect', exact: true }).click();
  const field = page.getByRole('textbox', { name: 'Dialect definition', exact: true });
  await field.click();
  await page.keyboard.press('Control+A');
  await page.keyboard.insertText('(cbm) '.repeat(90));
  await page.waitForFunction(() => document.querySelector('.settings-dialect-definition-highlight')?.textContent.includes('(cbm)'));
  const metrics = async (fieldSelector, copySelector) => page.evaluate(([fieldSelector, copySelector]) => {
    const read = (el) => ({ font: getComputedStyle(el).fontSize, line: getComputedStyle(el).lineHeight, height: el.scrollHeight });
    return [read(document.querySelector(fieldSelector)), read(document.querySelector(copySelector))];
  }, [fieldSelector, copySelector]);
  let [input, copy] = await metrics('textarea[aria-label="Dialect definition"]', '.settings-dialect-definition-highlight');
  assert.deepEqual(input, copy);
  await page.goto(new URL('gentufa', root).href);
  const text = page.locator('#gentufa-text');
  await text.waitFor();
  await text.click();
  await page.keyboard.press('Control+A');
  await page.keyboard.insertText('(cbm) '.repeat(90));
  await page.waitForFunction(() => document.querySelector('.gentufa-text-sizer')?.textContent.includes('(cbm)'));
  [input, copy] = await metrics('#gentufa-text', '.gentufa-text-sizer');
  assert.deepEqual(input, copy);
  await context.close();
});
