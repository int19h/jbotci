import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const WAIT = { timeout: 120000 };

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function waitForSettled(page) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  });
}

async function withPage(browser, body) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await body(page);
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
  }
}

test(`${engine}: diagnostic links navigate once and keep scroll behavior`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  await t.test("primary click on a word link opens vlacku and Back restores the diagnostic", async () => {
    await withPage(browser, async (page) => {
      await page.goto(new URL(`${basePath}/gentufa?text=ga+mi+klama`, appUrl).href);
      const doiLink = page.locator(".gentufa-diagnostic-card a.diagnostic-text-link", { hasText: /^doi$/ }).first();
      await doiLink.waitFor(WAIT);
      await waitForSettled(page);

      const expectedPath = `${basePath}/vlacku/doi`;
      assert.equal(await doiLink.getAttribute("href"), expectedPath);
      const gentufaTitle = await page.title();

      await doiLink.click();
      await page.waitForFunction(
        (targetPath) => window.location.pathname === targetPath,
        expectedPath,
        { timeout: 10000 },
      );

      const entryCard = page.locator(".dictionary-result-card, .result-card").filter({ hasText: "doi" }).first();
      await entryCard.waitFor(WAIT);
      await waitForSettled(page);
      assert.notEqual(await page.title(), gentufaTitle);
      assert.match(await page.title(), /doi/i);

      await page.goBack();
      await page.waitForFunction(
        (prefix) =>
          window.location.pathname === `${prefix}/gentufa`
          && new URLSearchParams(window.location.search).get("text") === "ga mi klama",
        basePath,
        WAIT,
      );
      await doiLink.waitFor(WAIT);
      await waitForSettled(page);
    });
  });

  await t.test("primary click on a selmaho link opens cukta and scrolls the target into view (control)", async () => {
    await withPage(browser, async (page) => {
      await page.goto(new URL(`${basePath}/gentufa?text=ga+mi+klama`, appUrl).href);
      const coiLink = page.locator(".gentufa-diagnostic-card a.diagnostic-text-link", { hasText: /^COI$/ }).first();
      await coiLink.waitFor(WAIT);
      await waitForSettled(page);

      const expectedHref = `${basePath}/cukta/section/section-index#COI`;
      assert.equal(await coiLink.getAttribute("href"), expectedHref);

      await coiLink.click();
      await page.waitForFunction(
        (prefix) =>
          window.location.pathname === `${prefix}/cukta/section/section-index`
          && window.location.hash === "#COI",
        basePath,
        WAIT,
      );
      await page.waitForFunction(() => {
        const target = document.getElementById("COI");
        if (!target) return false;
        const rect = target.getBoundingClientRect();
        return rect.bottom > 0 && rect.top < window.innerHeight;
      }, null, WAIT);
    });
  });
});
