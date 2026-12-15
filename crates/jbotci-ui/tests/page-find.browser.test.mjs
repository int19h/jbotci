// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
//
// Each case types a query into the page find control of a real route. It
// then compares the counter, the order of the mark indexes and the text of
// each mark with literal expectations. A result that crosses elements has
// one mark per element, all with the same index.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;

// The marks on the page in document order, with their index and text.
async function marks(page) {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll("mark[data-page-find-match-index]"), (mark) => ({
      index: Number(mark.dataset.pageFindMatchIndex),
      text: mark.textContent,
    })),
  );
}

// Type `query` into page find and wait until the counter shows `counter`.
async function find(page, query, counter) {
  const input = page.locator(".page-find-input");
  await input.fill(query);
  await page.waitForFunction(
    (expected) => document.querySelector(".page-find-count")?.textContent === expected,
    counter,
    { timeout: 30000 },
  );
}

// The marks follow the result order: each result has at least one mark,
// and the marks of one result are adjacent.
function assertMarksFollowResults(found, count) {
  const indexes = found.map((mark) => mark.index).filter((index, position, all) => position === 0 || all[position - 1] !== index);
  assert.deepEqual(indexes, Array.from({ length: count }, (_, index) => index));
}

async function expectFind(page, query, count, texts) {
  await find(page, query, count === 0 ? "0/0" : `1/${count}`);
  const found = await marks(page);
  assertMarksFollowResults(found, count);
  if (texts) assert.deepEqual(found.map((mark) => mark.text), texts, query);
  return found;
}

test("page find marks what the page shows", { skip: !baseUrl }, async (t) => {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
  const browser = await drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  try {
    for (const width of [1280, 390]) {
      const context = await browser.newContext({ viewport: { width, height: 900 } });
      const page = await context.newPage();
      const errors = [];
      page.on("pageerror", (error) => errors.push(error.message));
      try {
        await t.test(`${engine}-${width}-gentufa-diagnostics`, async () => {
          await page.goto(new URL("/gentufa?text=zoi", baseUrl).href);
          const toggle = page.locator(".gentufa-diagnostics-toggle");
          await toggle.waitFor({ timeout: 120000 });
          await expectFind(page, "Hide", 1, ["Hide"]);
          await expectFind(page, "morphology.invalid-zoi-delimiter", 1);
          await toggle.click();
          await expectFind(page, "morphology.invalid-zoi-delimiter", 0, []);
          await expectFind(page, "Show", 1, ["Show"]);
          await toggle.click();
          await expectFind(page, "Hide", 1, ["Hide"]);
          await expectFind(page, "morphology.invalid-zoi-delimiter", 1);
        });

        await t.test(`${engine}-${width}-settings`, async () => {
          await page.goto(new URL("/settings", baseUrl).href);
          await page.locator(".page-find-input").waitFor({ timeout: 120000 });
          await expectFind(page, "Definition is valid.", 1, ["Definition is valid."]);
        });

        await t.test(`${engine}-${width}-vlacku-composition`, async () => {
          await page.goto(new URL("/vlacku/spageti%27ykukte", baseUrl).href);
          await page.locator(".dictionary-result-card, .result-card").first().waitFor({ timeout: 120000 });
          await expectFind(page, "spageti", 4);
          const hyphen = await expectFind(page, "'y", 1);
          assert.equal(hyphen.length, 1);
        });

        await t.test(`${engine}-${width}-cukta-index`, async () => {
          await page.goto(new URL("/cukta/index", baseUrl).href);
          await page.locator(".cll-index-entry").first().waitFor({ timeout: 120000 });
          const expected = await page.evaluate(() => {
            const text = document.querySelector(".cll-index-view").textContent.toLowerCase();
            return text.split("zbalermorna").length - 1;
          });
          assert.ok(expected > 0, "the index names zbalermorna");
          await expectFind(page, "zbalermorna", expected);
        });

        assert.deepEqual(errors, []);
      } finally {
        await context.close();
      }
    }
  } finally {
    await browser.close();
  }
});
