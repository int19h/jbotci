// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function openPage(browser, path) {
  const context = await browser.newContext({ viewport: { width: 1200, height: 1000 } });
  await context.addInitScript(() => {
    const counts = { total: 0, gentufa: 0, gimfihi: 0 };
    window.__jbotciOutgoingWorkerMessages = counts;
    const OriginalWorker = window.Worker;
    window.Worker = class extends OriginalWorker {
      constructor(...args) {
        super(...args);
        const post = this.postMessage.bind(this);
        this.postMessage = (message, ...rest) => {
          counts.total += 1;
          const json = message && message.requestJson;
          if (typeof json === "string" && json.includes("GentufaPage")) counts.gentufa += 1;
          if (typeof json === "string" && json.includes("GimfihiPage")) counts.gimfihi += 1;
          return post(message, ...rest);
        };
      }
    };
  });
  const page = await context.newPage();
  const traps = [];
  page.on("pageerror", (error) => traps.push(String(error)));
  page.on("console", (message) => {
    const text = message.text();
    if (/panic|unreachable|trap/i.test(text)) traps.push(text);
  });
  await page.goto(new URL(path, baseUrl).href);
  return { context, page, traps };
}

function assertNoTraps(traps) {
  assert.deepEqual(traps, []);
}

test("settings keeps an unfinished dialect edit and gentufa retries in place", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, "/settings");
  try {
    await page.locator('button[aria-label="Add custom dialect"]').click();
    const definition = page.locator('textarea[aria-label="Dialect definition"]');
    await definition.waitFor();
    let typed = "";
    await definition.fill(typed);
    for (const character of "(+cbm)") {
      typed += character;
      await definition.fill(typed);
      await page.locator('button[aria-label="Delete custom dialect"]').click({ trial: true });
    }
    await page.locator(".settings-dialect-validation.is-ok").waitFor();
    assert.equal(await page.locator(".settings-dialect-validation").innerText(), "Definition is valid.");
    assert.equal(await definition.inputValue(), "(+cbm)");
    await page.reload();
    await page.locator(".settings-dialect-validation.is-ok").waitFor();
    assert.equal(await page.locator('textarea[aria-label="Dialect definition"]').inputValue(), "(+cbm)");
    assert.equal(await page.locator(".settings-dialect-validation").innerText(), "Definition is valid.");
    assertNoTraps(traps);

    await page.goto(new URL("/gentufa?text=mi", baseUrl).href);
    await page.locator("#gentufa-text-output").waitFor({ timeout: 120000 });
    const formula = page.locator('textarea[aria-label="Dialect formula"]');
    await formula.fill("(+)");
    await page.locator("button.btn-parse").click();
    await page.getByText("Expected a feature name after + or -.").waitFor({ timeout: 120000 });
    await formula.fill("(cbm)");
    await page.locator("button.btn-parse").click();
    await page.locator("#gentufa-text-output .bracket-word-link", { hasText: "mi" }).waitFor({ timeout: 120000 });
    await page.locator("button.gentufa-dialect-label").click();
    await page.locator(".gentufa-dialect-picker").waitFor();
    assert.equal(await page.locator("button.gentufa-dialect-label").getAttribute("aria-expanded"), "true");
    const counts = await page.evaluate(() => window.__jbotciOutgoingWorkerMessages);
    assert.ok(counts.gentufa >= 1, JSON.stringify(counts));
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});
