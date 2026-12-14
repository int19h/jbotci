import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;

test("Gentufa diagnostics use the displayed request source", { skip: !baseUrl }, async () => {
  const require = createRequire(import.meta.url);
  const { chromium } = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage();
    await page.addInitScript(() => {
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (...args) {
        if (window.holdGentufaRequest && args[0]?.requestJson?.includes('"mi klama"')) {
          window.holdGentufaRequest = false;
          window.resumeGentufaRequest = () => postMessage.apply(this, args);
          return;
        }
        return postMessage.apply(this, args);
      };
    });
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const url = new URL("/gentufa", baseUrl);
    const source = "zoi gy. 😀 .gy.\ntamza";
    url.search = new URLSearchParams({ text: source, dialect: "()" });
    await page.goto(url.href);

    const card = page.locator(".gentufa-diagnostics-list .gentufa-diagnostic-card")
      .filter({ hasText: "morphology.warning.experimental-mz" }).first();
    const message = card.locator(".gentufa-diagnostic-message");
    await message.waitFor({ timeout: 120000 });
    assert.match(await message.textContent(), /^2:3: /);

    const mark = page.locator(".gentufa-text-overlay .has-diagnostic").first();
    assert.equal(await mark.textContent(), "mz");
    assert.equal(await mark.getAttribute("data-selection-start"), String(source.indexOf("mz")));
    await mark.dispatchEvent("mouseover", { clientX: 10, clientY: 10 });
    const tooltip = page.locator(".gentufa-diagnostic-input-tooltip .gentufa-diagnostic-message");
    await tooltip.waitFor();
    assert.match(await tooltip.textContent(), /^2:3: /);
    await mark.dispatchEvent("mouseout");

    await page.getByRole("searchbox", { name: "Find on this page" }).fill("2:3:");
    const hit = message.locator(".page-find-hit").first();
    await hit.waitFor();
    assert.equal(await hit.textContent(), "2:3:");

    await page.locator("#gentufa-text").fill("mi klama");
    await page.locator(".gentufa-text-overlay").waitFor({ state: "detached" });
    assert.match(await message.textContent(), /^2:3: /);
    await page.evaluate(() => { window.holdGentufaRequest = true; });
    await page.getByRole("button", { name: "Parse", exact: true }).click();
    await page.waitForFunction(() => typeof window.resumeGentufaRequest === "function");
    assert.match(await message.textContent(), /^2:3: /);
    assert.equal(await page.locator(".gentufa-text-overlay").count(), 0);
    await page.evaluate(() => window.resumeGentufaRequest());
    await card.waitFor({ state: "detached", timeout: 120000 });
    assert.equal(await page.locator(".gentufa-text-overlay").count(), 0);

    url.search = new URLSearchParams({ text: "zoi gy. 😀\none\nthree", dialect: "()" });
    await page.goto(url.href);
    await page.locator(".gentufa-diagnostic-message").first().waitFor({ timeout: 120000 });
    await page.waitForFunction(() => {
      const description = document.querySelector('meta[name="description"]')?.content;
      return description?.startsWith("error morphology.unterminated-zoi-quote 1:9:\n");
    }, null, { timeout: 120000 });
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});
